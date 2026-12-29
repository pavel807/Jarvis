//! Push-to-talk: запись с микрофона по кнопке.
//!
//! Ядро умеет непрерывное слушание с wake-словом. Нажатая кнопка — другой
//! сценарий: запись идёт до повторного нажатия, а результат уходит в тот же
//! конвейер, что и голосовая команда.

use crate::backend::{Shared, ask_llm};
use jarvis_core::asr::audiocpp::{StreamingAsr, default_context_ms, streaming_enabled};
use jarvis_core::audio;
use jarvis_core::events::JarvisEvent;
use jarvis_core::paths;
use jarvis_core::stt::Stt;
use jarvis_core::wake::SAMPLE_RATE;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Состояние записи: один захват микрофона за раз.
#[derive(Default)]
pub struct PttState {
    session: Mutex<Option<Session>>,
    revision: Arc<AtomicU64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VoicePolicy {
    focus: bool,
    owner: bool,
    threshold: u32,
}
impl VoicePolicy {
    fn read(settings: &crate::backend::SettingsHandle) -> Self {
        let s = settings.read().unwrap_or_else(|e| e.into_inner());
        Self {
            focus: s.speaker_focus,
            owner: s.speaker_filter,
            threshold: s.speaker_threshold.to_bits(),
        }
    }
    fn accepts(self, current: Self, ticket: u64, revision: u64) -> bool {
        self == current && ticket == revision
    }
}

#[test]
fn stale_recordings_never_inherit_a_new_ticket_or_policy() {
    let p = VoicePolicy {
        focus: false,
        owner: false,
        threshold: 0.6_f32.to_bits(),
    };
    assert!(p.accepts(p, 1, 1));
    assert!(!p.accepts(p, 1, 2));
    assert!(!p.accepts(VoicePolicy { focus: true, ..p }, 1, 1));
    assert!(!p.accepts(VoicePolicy { owner: true, ..p }, 1, 1));
}

struct Session {
    ticket: u64,
    policy: VoicePolicy,
    /// Останов записи: поток захвата видит флаг и отпускает микрофон.
    stop: Arc<AtomicBool>,
    /// Поток захвата: держит cpal-стрим, пока не остановлен.
    worker: std::thread::JoinHandle<()>,
    /// Итог распознавания: его отдаёт поток захвата, когда запись закрыта.
    text_rx: Receiver<Result<String, String>>,
}

/// Начать запись.
///
/// Возвращает `"listening"`, когда микрофон действительно открыт: если
/// доступ закрыт или устройство не открылось — честная ошибка.
pub fn start(state: &PttState, shared: &Shared) -> Result<String, String> {
    if !shared.tts_ready() {
        return Err("Установите Jarvis Voice в настройках".into());
    }
    let events = shared.events();
    let settings = shared.settings();
    let policy = VoicePolicy::read(&settings);
    let focus = if policy.focus || policy.owner {
        Some((
            shared.speaker_queries()?,
            f32::from_bits(policy.threshold),
            policy.owner,
        ))
    } else {
        None
    };
    let mut guard = state.session.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_some() {
        return Err("Запись уже идёт".into());
    }
    if let Some(reason) = mic_blocked() {
        return Err(reason);
    }

    let revision = state.revision.clone();
    let ticket = revision.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    let (tx, rx) = sync_channel::<Vec<f32>>(128);
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = sync_channel::<Result<usize, String>>(1);
    let (text_tx, text_rx) = channel::<Result<String, String>>();

    let mut worker_samples = Vec::new();
    let worker_stop = Arc::clone(&stop);
    let worker_events = events.clone();
    let worker = std::thread::spawn(move || {
        let (stream, native_rate) = match audio::spawn_stream(tx) {
            Ok(pair) => pair,
            Err(e) => {
                let _ = ready_tx.send(Err(format!("Не открыть микрофон: {e:#}")));
                return;
            }
        };
        if worker_stop.load(Ordering::SeqCst) {
            drop(stream);
            return;
        }
        if ready_tx.send(Ok(native_rate)).is_err() {
            drop(stream);
            return;
        }

        // Модель и живая сессия: грузим, пока идёт запись. Звук, пришедший
        // за это время, стоит в очереди канала — ничего не теряется.
        let mut stt = match Stt::load(&paths::models_dir()) {
            Ok(stt) => Some(stt),
            Err(e) => {
                let _ = worker_events.send(JarvisEvent::Error {
                    message: format!(
                        "Модель распознавания не скачана: {e:#}. Скачай её в разделе «Модели»."
                    ),
                });
                None
            }
        };
        let mut resampler = if native_rate != SAMPLE_RATE {
            match jarvis_core::resample::Resampler::new(native_rate, SAMPLE_RATE) {
                Ok(r) => Some(r),
                Err(e) => {
                    if let Err(disconnected) = text_tx.send(Err(format!(
                        "Не удалось преобразовать частоту микрофона: {e}"
                    ))) {
                        eprintln!("Запись уже отменена: {disconnected}");
                    }
                    return;
                }
            }
        } else {
            None
        };
        let mut session: Option<StreamingAsr> = match stt.as_mut() {
            Some(stt) if focus.is_none() && streaming_enabled() => {
                match stt.open_stream(default_context_ms()) {
                    Ok(session) => Some(session),
                    Err(e) => {
                        let _ = worker_events.send(JarvisEvent::Error {
                            message: format!("Живое распознавание не поднялось: {e:#}"),
                        });
                        None
                    }
                }
            }
            _ => None,
        };

        let mut recorded = 0usize;
        let mut level = 0.0f32;
        let mut last_emit = Instant::now();
        loop {
            if worker_stop.load(Ordering::SeqCst) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(chunk) => {
                    if !policy.accepts(
                        VoicePolicy::read(&settings),
                        ticket,
                        revision.load(Ordering::Acquire),
                    ) {
                        return;
                    }
                    if chunk.is_empty() {
                        continue;
                    }
                    recorded = recorded.saturating_add(chunk.len());
                    if recorded > native_rate.saturating_mul(120) {
                        let _ = text_tx.send(Err(
                            "Запись длиннее двух минут. Разделите запрос на части.".into(),
                        ));
                        return;
                    }
                    let offset = worker_samples.len();
                    if let Some(r) = &mut resampler {
                        r.process(&chunk, &mut worker_samples);
                    } else {
                        worker_samples.extend_from_slice(&chunk);
                    }
                    if let Some(live) = session.as_mut()
                        && let Some(pcm) = worker_samples.get(offset..).filter(|s| !s.is_empty())
                    {
                        match live.push(pcm) {
                            Ok(Some(text)) => {
                                if worker_events
                                    .send(JarvisEvent::PartialTranscript { text })
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            Ok(None) => {}
                            Err(_) => session = None, // Retry the entire recording offline.
                        }
                    }
                    let rms = audio::calculate_rms(&chunk);
                    let peak = chunk.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
                    let raw = (rms.max(peak * 0.65) * 6.0).min(1.0);
                    level = if raw > level { raw } else { level * 0.75 };
                    if last_emit.elapsed() >= Duration::from_millis(40) {
                        let _ = worker_events.send(JarvisEvent::AudioLevel {
                            level,
                            source: "mic".into(),
                        });
                        last_emit = Instant::now();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        drop(stream);
        if !policy.accepts(
            VoicePolicy::read(&settings),
            ticket,
            revision.load(Ordering::Acquire),
        ) {
            return;
        }
        let result = (|| -> Result<String, String> {
            if let Some(r) = &mut resampler {
                let offset = worker_samples.len();
                // Pad a complete block so the FIR delay cannot swallow the last phoneme.
                r.process(&[0.0; 2048], &mut worker_samples);
                r.flush(&mut worker_samples);
                if let Some(live) = session.as_mut()
                    && let Some(tail) = worker_samples.get(offset..)
                    && live.push(tail).is_err()
                {
                    session = None;
                }
            }
            if let Some(session) = session.as_mut()
                && let Ok(text) = session.finish()
                && !text.trim().is_empty()
            {
                return Ok(text);
            }
            let stt = stt.as_mut().ok_or("Модель распознавания недоступна")?;
            let pcm = worker_samples;
            if let Some((tx, threshold, owner)) = focus {
                jarvis_core::speaker::check_focus(&tx, &pcm, threshold, owner)?;
            }
            stt.transcribe(&pcm)
                .map_err(|e| format!("Ошибка распознавания: {e}"))
        })();
        if text_tx.send(result).is_err() {
            return;
        }

        let _ = worker_events.send(JarvisEvent::AudioLevel {
            level: 0.0,
            source: "mic".into(),
        });
    });

    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(_native_rate)) => {
            *guard = Some(Session {
                policy,
                ticket,
                stop,
                worker,
                text_rx,
            });
            Ok("listening".into())
        }
        Ok(Err(e)) => {
            let _ = worker.join();
            Err(e)
        }
        Err(_) => {
            // Поток ещё открывает микрофон — он сам отпустит устройство, как
            // только увидит флаг остановки.
            stop.store(true, Ordering::SeqCst);
            Err("Микрофон не открылся за 10 секунд".into())
        }
    }
}

/// Остановить запись, распознать речь и отдать её в конвейер.
pub fn stop(state: &PttState, shared: Arc<Shared>) -> Result<(), String> {
    let session = state
        .session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let Some(session) = session else {
        return Err("Запись не идёт".into());
    };
    session.stop.store(true, Ordering::SeqCst);
    let revision = state.revision.clone();
    let ticket = session.ticket;
    let policy = session.policy;
    let text_rx = session.text_rx;
    let events = shared.events();
    std::thread::spawn(move || {
        let result = text_rx.recv_timeout(Duration::from_secs(60));
        let current = revision.load(Ordering::Acquire);
        if current != ticket || shared.paused() {
            return;
        }
        if !policy.accepts(VoicePolicy::read(&shared.settings()), ticket, current) {
            if let Err(e) = events.send(JarvisEvent::Error {
                message: "Настройки голоса изменились. Повторите запись.".into(),
            }) {
                eprintln!("Не удалось сообщить об отмене записи: {e}");
            }
            return;
        }
        let text = match result {
            Ok(Ok(text)) => text,
            Ok(Err(message)) => {
                let _ = events.send(JarvisEvent::Error { message });
                return;
            }
            Err(_) => {
                let _ = events.send(JarvisEvent::Error {
                    message: "Распознавание не ответило — попробуй ещё раз".into(),
                });
                return;
            }
        };
        if text.trim().is_empty() {
            let _ = events.send(JarvisEvent::Error {
                message: "Не расслышал ни слова — скажи ещё раз".into(),
            });
            return;
        }
        let Some(text) = shared.tts_state().filter_transcript(&text) else {
            return;
        };
        if revision.load(Ordering::Acquire) != ticket
            || shared.paused()
            || !policy.accepts(
                VoicePolicy::read(&shared.settings()),
                ticket,
                revision.load(Ordering::Acquire),
            )
        {
            return;
        }
        if shared.speaking() {
            shared.stop_audio();
            if shared
                .audio()
                .send(jarvis_core::tts::AudioMessage::Stop)
                .is_err()
            {
                return;
            }
        }
        let _ = events.send(JarvisEvent::Transcript { text: text.clone() });
        ask_llm(&shared, text);
    });
    Ok(())
}

/// Игнорировать результат отменённого распознавания.
pub fn invalidate(state: &PttState) {
    state.revision.fetch_add(1, Ordering::SeqCst);
}

pub fn cancel(state: &PttState) {
    invalidate(state);
    let session = state
        .session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(session) = session {
        session.stop.store(true, Ordering::SeqCst);
        drop(session.worker);
    }
}

/// Причина, по которой запись невозможна (`None` — можно записывать).
fn mic_blocked() -> Option<String> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        match jarvis_core::mic_access::status() {
            "authorized" => None,
            "denied" => Some(
                "Доступ к микрофону запрещён: включи Jarvis в Настройках системы → \
                 Конфиденциальность и безопасность → Микрофон."
                    .into(),
            ),
            "pending" => {
                let _ = jarvis_core::mic_access::request();
                Some(
                    "Ждём разрешения на микрофон — подтверди системный запрос и нажми PTT ещё раз."
                        .into(),
                )
            }
            _ => None,
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        None
    }
}

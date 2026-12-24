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
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Состояние записи: один захват микрофона за раз.
#[derive(Default)]
pub struct PttState {
    session: Mutex<Option<Session>>,
    revision: Arc<AtomicU64>,
}

/// Текущая запись.
struct Session {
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
pub fn start(state: &PttState, events: &Sender<JarvisEvent>) -> Result<String, String> {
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
    let samples = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = sync_channel::<Result<usize, String>>(1);
    let (text_tx, text_rx) = channel::<Result<String, String>>();

    let worker_samples = Arc::clone(&samples);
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
        let mut session: Option<StreamingAsr> = match stt.as_mut() {
            Some(stt) if streaming_enabled() => match stt.open_stream(default_context_ms()) {
                Ok(session) => Some(session),
                Err(e) => {
                    let _ = worker_events.send(JarvisEvent::Error {
                        message: format!("Живое распознавание не поднялось: {e:#}"),
                    });
                    None
                }
            },
            _ => None,
        };

        let mut level = 0.0f32;
        let mut last_emit = Instant::now();
        loop {
            if worker_stop.load(Ordering::SeqCst) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(chunk) => {
                    if chunk.is_empty() {
                        continue;
                    }
                    worker_samples
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend_from_slice(&chunk);
                    if let Some(session) = session.as_mut()
                        && let Ok(Some(text)) = session.push(&chunk)
                    {
                        let _ = worker_events.send(JarvisEvent::PartialTranscript { text });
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
        if revision.load(Ordering::SeqCst) != ticket {
            return;
        }
        let text = match session.as_mut() {
            Some(session) => match session.finish() {
                Ok(text) if !text.trim().is_empty() => text,
                _ => offline_text(stt.as_mut(), &worker_samples, native_rate),
            },
            None => offline_text(stt.as_mut(), &worker_samples, native_rate),
        };
        let _ = text_tx.send(Ok(text));

        let _ = worker_events.send(JarvisEvent::AudioLevel {
            level: 0.0,
            source: "mic".into(),
        });
    });

    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(_native_rate)) => {
            *guard = Some(Session {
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

/// Запасной путь: распознать накопленное офлайн.
fn offline_text(
    stt: Option<&mut Stt>,
    samples: &Arc<Mutex<Vec<f32>>>,
    native_rate: usize,
) -> String {
    let Some(stt) = stt else {
        return String::new();
    };
    let samples = samples.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if samples.is_empty() {
        return String::new();
    }
    let pcm = audio::resample_audio(&samples, native_rate, SAMPLE_RATE);
    stt.transcribe(&pcm).unwrap_or_default()
}

/// Остановить запись, распознать речь и отдать её в конвейер.
pub fn stop(state: &PttState, shared: &Arc<Shared>) -> Result<(), String> {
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
    let ticket = revision.load(Ordering::SeqCst);
    let text_rx = session.text_rx;
    let events = shared.events();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let result = text_rx.recv_timeout(Duration::from_secs(60));
        if revision.load(Ordering::SeqCst) != ticket || shared.paused() {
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

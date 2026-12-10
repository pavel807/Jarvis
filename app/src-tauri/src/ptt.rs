//! Push-to-talk: запись с микрофона по кнопке.
//!
//! Ядро умеет только непрерывное слушание с wake-словом. Нажатая кнопка —
//! другой сценарий: запись идёт, пока её держат, а результат уходит в тот
//! же конвейер, что и голосовая команда.

use jarvis_core::asr::audiocpp::{StreamingAsr, default_context_ms, streaming_enabled};
use jarvis_core::audio;
use jarvis_core::events::JarvisEvent;
use jarvis_core::paths;
use jarvis_core::stt::Stt;
use jarvis_core::wake::SAMPLE_RATE;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bridge::Shared;

/// Состояние записи: один захват микрофона за раз.
#[derive(Default)]
pub struct PttState {
    session: Mutex<Option<Session>>,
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
/// Возвращает "listening", когда микрофон действительно открыт: если доступ
/// закрыт или устройство не открылось — честная ошибка, а не тишина.
pub fn start(state: &PttState, events: &Sender<JarvisEvent>) -> Result<String, String> {
    let mut guard = state.session.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_some() {
        return Err("Запись уже идёт".into());
    }
    if let Some(reason) = mic_blocked() {
        return Err(reason);
    }

    let (tx, rx) = sync_channel::<Vec<f32>>(128);
    let samples = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = sync_channel::<Result<usize, String>>(1);
    // Итог распознавания: его отдаёт поток захвата, когда запись закрыта.
    let (text_tx, text_rx) = channel::<Result<String, String>>();

    let worker_samples = Arc::clone(&samples);
    let worker_stop = Arc::clone(&stop);
    let worker_events = events.clone();
    let worker = std::thread::spawn(move || {
        // Поток держит cpal-стрим: пока он жив, микрофон открыт.
        let (stream, native_rate) = match audio::spawn_stream(tx) {
            Ok(pair) => pair,
            Err(e) => {
                let _ = ready_tx.send(Err(format!("Не открыть микрофон: {e:#}")));
                return;
            }
        };
        // Пока открывали микрофон, запись могли отменить — тогда сразу
        // отпускаем устройство.
        if worker_stop.load(Ordering::SeqCst) {
            drop(stream);
            return;
        }
        if ready_tx.send(Ok(native_rate)).is_err() {
            drop(stream);
            return;
        }

        // Модель и живая сессия: грузим, пока идёт запись. Звук, пришедший за
        // это время, стоит в очереди канала — ничего не теряется.
        let mut stt = match Stt::load(&paths::models_dir()) {
            Ok(stt) => Some(stt),
            Err(e) => {
                let _ = worker_events.send(JarvisEvent::Error {
                    message: format!(
                        "Модель распознавания не скачана: {e:#}. Скачай её в Настройках → Модели."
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
                    // Живой поток: текст появляется, пока кнопка нажата.
                    if let Some(session) = session.as_mut()
                        && let Ok(Some(text)) = session.push(&chunk)
                    {
                        let _ = worker_events.send(JarvisEvent::PartialTranscript { text });
                    }
                    // Уровень считаем так же, как движок: RMS с подпоркой по
                    // пику, иначе тихая речь не видна на индикаторе.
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
        // Итог живой фразы: поток закрывается вместе с записью. Если он
        // пуст, фразу узнаём запасным офлайн-путём.
        let text = match session.as_mut() {
            Some(session) => match session.finish() {
                Ok(text) if !text.trim().is_empty() => text,
                _ => offline_text(stt.as_mut(), &worker_samples, native_rate),
            },
            None => offline_text(stt.as_mut(), &worker_samples, native_rate),
        };
        let _ = text_tx.send(Ok(text));

        // Микрофон освобождаем: стрим умирает вместе с потоком.
        drop(stream);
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
            // только увидит флаг остановки. Ждать его здесь нельзя: команда
            // уже возвращается с ошибкой.
            stop.store(true, Ordering::SeqCst);
            Err("Микрофон не открылся за 10 секунд".into())
        }
    }
}

/// Запасной путь: распознать накопленное офлайн-путь.
///
/// Живой поток — основной, но если он не дал текста (модель не поднялась или
/// поток сломался), фразу узнаём целиком, как раньше.
fn offline_text(stt: Option<&mut Stt>, samples: &Arc<Mutex<Vec<f32>>>, native_rate: usize) -> String {
    let Some(stt) = stt else {
        return String::new();
    };
    let samples = samples.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if samples.is_empty() {
        return String::new();
    }
    // Распознавание ждёт 16 кГц: ресемплируем нативный звук.
    let pcm = audio::resample_audio(&samples, native_rate, SAMPLE_RATE);
    stt.transcribe(&pcm).unwrap_or_default()
}

/// Остановить запись, распознать речь и отдать её в конвейер.
///
/// Фраза узнана в потоке захвата — пока кнопка была нажата, поэтому здесь
/// остаётся только забрать готовый текст. Ждём его в фоне: интерфейс не
/// должен висеть.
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
    let _ = session.worker.join();

    let text_rx = session.text_rx;
    let events = shared.events();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        // Итог даёт поток захвата: фраза узнана, пока кнопка была нажата.
        // Ждём его в фоне — интерфейс не должен висеть.
        let text = match text_rx.recv_timeout(Duration::from_secs(60)) {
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
        // Транскрипт уходит в шину: интерфейс покажет реплику, а журнал —
        // запись «Голос».
        let _ = events.send(JarvisEvent::Transcript {
            text: text.clone(),
        });
        crate::bridge::ask_llm(&shared, text);
    });
    Ok(())
}

/// Отменить запись: звук выбрасывается, распознавания не будет.
pub fn cancel(state: &PttState) {
    let session = state
        .session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(session) = session {
        session.stop.store(true, Ordering::SeqCst);
        let _ = session.worker.join();
    }
}

/// Причина, по которой запись невозможна (`None` — можно записывать).
fn mic_blocked() -> Option<String> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        match jarvis_core::mic_access::status() {
            "authorized" => None,
            "denied" => Some(
                "Доступ к микрофону запрещён: включи Jarvis в Настройках системы →                  Конфиденциальность и безопасность → Микрофон."
                    .into(),
            ),
            "pending" => {
                // Покажем системный запрос ещё раз: без ответа он не появится.
                let _ = jarvis_core::mic_access::request();
                Some(
                    "Ждём разрешения на микрофон — подтвердите системный запрос и нажми PTT ещё раз."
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

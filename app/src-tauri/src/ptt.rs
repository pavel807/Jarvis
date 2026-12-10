//! Push-to-talk: запись с микрофона по кнопке.
//!
//! Ядро умеет только непрерывное слушание с wake-словом. Нажатая кнопка —
//! другой сценарий: запись идёт, пока её держат, а результат уходит в тот
//! же конвейер, что и голосовая команда.

use jarvis_core::audio;
use jarvis_core::events::JarvisEvent;
use jarvis_core::paths;
use jarvis_core::stt::Stt;
use jarvis_core::wake::SAMPLE_RATE;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, sync_channel};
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
    /// Накопленный звук в нативной частоте микрофона.
    samples: Arc<Mutex<Vec<f32>>>,
    /// Частота микрофона: в неё приходят чанки, а распознавание ждёт 16 кГц.
    native_rate: usize,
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
        // Микрофон освобождаем: стрим умирает вместе с потоком.
        drop(stream);
        let _ = worker_events.send(JarvisEvent::AudioLevel {
            level: 0.0,
            source: "mic".into(),
        });
    });

    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(native_rate)) => {
            *guard = Some(Session {
                stop,
                worker,
                samples,
                native_rate,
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

/// Остановить запись, распознать речь и отдать её в конвейер.
///
/// Распознавание идёт в фоне: модель грузится секунды, а интерфейс не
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

    let samples = session
        .samples
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let native_rate = session.native_rate;
    if samples.is_empty() {
        return Err("Запись пуста — нечего распознавать".into());
    }

    let events = shared.events();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        // Распознавание ждёт 16 кГц: ресемплируем нативный звук.
        let pcm = audio::resample_audio(&samples, native_rate, SAMPLE_RATE);
        let mut stt = match Stt::load(&paths::models_dir()) {
            Ok(stt) => stt,
            Err(e) => {
                let _ = events.send(JarvisEvent::Error {
                    message: format!(
                        "Модель распознавания не скачана: {e:#}. Скачай её в Настройках → Модели."
                    ),
                });
                return;
            }
        };
        let text = match stt.transcribe(&pcm) {
            Ok(text) => text,
            Err(e) => {
                let _ = events.send(JarvisEvent::Error {
                    message: format!("Распознавание не удалось: {e:#}"),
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

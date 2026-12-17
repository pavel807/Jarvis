//! Потоковое распознавание в отдельном потоке: микрофон отдаёт чанки, они
//! уходят в живую сессию audio.cpp, а промежуточный текст возвращается в
//! движок.
//!
//! Отдельный поток нужен по двум причинам. Разбор чанка занимает время —
//! цикл микрофона не должен ждать его, иначе в канале звука копится хвост и
//! окно wake-детектора слепнет. И модель общая с офлайн-распознавателем:
//! доступ к ней сериализуется мьютексом, а не догадками о том, кто сейчас
//! работает.

use crate::asr::audiocpp::StreamingAsr;
use crate::asr::stt::Stt;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Команды воркеру распознавания.
pub enum StreamCmd {
    /// Новая фраза: сбросить поток и начать заново.
    Start,
    /// Чанк аудио текущей фразы.
    Push(Vec<f32>),
    /// Конец фразы: вернуть итоговый текст.
    Finish,
    /// Фраза отменена: поток сбрасывается, текст не нужен.
    Abort,
}

/// Что воркер сообщает движку.
pub enum StreamOut {
    /// Промежуточный текст текущей фразы.
    Interim(String),
    /// Итоговый текст фразы.
    Final(String),
    /// Поток не работает: движок переходит на офлайн-распознавание.
    Failed(String),
}

/// Поднять воркер потокового распознавания.
///
/// future_context_ms — сколько будущего аудио ждёт модель перед разбором
/// чанка: 160, 320 или 640 мс.
///
/// Канал команд без ограничения: чанк речи терять нельзя — дыра в потоке
/// рвёт фразу на слова.
pub fn spawn_stream_worker(
    stt: Arc<Mutex<Stt>>,
    future_context_ms: u32,
    enabled: bool,
) -> (Sender<StreamCmd>, Receiver<StreamOut>) {
    let (cmd_tx, cmd_rx) = channel::<StreamCmd>();
    let (out_tx, out_rx) = channel::<StreamOut>();

    std::thread::spawn(move || {
        let mut session: Option<StreamingAsr> = None;
        // Сломанный поток больше не поднимаем: иначе каждая фраза тратила бы
        // время на заведомо бесполезную попытку. Выключенный поток считается
        // сломанным сразу: сессия не поднимается вовсе.
        let mut broken = !enabled;
        // Последний отправленный промежуточный текст: повторять его незачем.
        let mut last_interim = String::new();

        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                StreamCmd::Start => {
                    if broken {
                        continue;
                    }
                    last_interim.clear();
                    let outcome = match session.as_mut() {
                        Some(s) => s.start(),
                        None => {
                            let mut guard = stt.lock().unwrap_or_else(|e| e.into_inner());
                            match guard.open_stream(future_context_ms) {
                                Ok(s) => {
                                    session = Some(s);
                                    Ok(())
                                }
                                Err(e) => Err(e),
                            }
                        }
                    };
                    if let Err(e) = outcome {
                        broken = true;
                        session = None;
                        let _ = out_tx.send(StreamOut::Failed(format!("{e:#}")));
                    }
                }
                StreamCmd::Push(samples) => {
                    if broken {
                        continue;
                    }
                    let outcome = match session.as_mut() {
                        Some(s) => {
                            // Модель общая с офлайн-воркером: доступ берём
                            // на время разбора чанка.
                            let _guard = stt.lock().unwrap_or_else(|e| e.into_inner());
                            s.push(&samples)
                        }
                        None => continue,
                    };
                    match outcome {
                        Ok(Some(text)) => {
                            if text != last_interim {
                                last_interim = text.clone();
                                let _ = out_tx.send(StreamOut::Interim(text));
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            broken = true;
                            session = None;
                            let _ = out_tx.send(StreamOut::Failed(format!("{e:#}")));
                        }
                    }
                }
                StreamCmd::Finish => {
                    last_interim.clear();
                    if broken {
                        let _ = out_tx.send(StreamOut::Final(String::new()));
                        continue;
                    }
                    let outcome = match session.as_mut() {
                        Some(s) => {
                            let _guard = stt.lock().unwrap_or_else(|e| e.into_inner());
                            s.finish()
                        }
                        None => Ok(String::new()),
                    };
                    match outcome {
                        Ok(text) => {
                            let _ = out_tx.send(StreamOut::Final(text));
                        }
                        Err(e) => {
                            broken = true;
                            session = None;
                            let _ = out_tx.send(StreamOut::Failed(format!("{e:#}")));
                        }
                    }
                }
                StreamCmd::Abort => {
                    last_interim.clear();
                    if let Some(s) = session.as_mut() {
                        s.abort();
                    }
                }
            }
        }
    });

    (cmd_tx, out_rx)
}

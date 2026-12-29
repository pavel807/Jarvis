//! Wake-детектор в отдельном потоке.
//!
//! Почему так: CTC-детектор считает окно (1,2 с звука) на Metal — это
//! сотни миллисекунд, и Metal-GPU в это время занят. Пока расчёт шёл
//! прямо в цикле микрофона, движок на нём стоял: очередь звука (128
//! чанков по ~20 мс — это секунды) разрасталась, и активационная фраза
//! обрабатывалась с задержкой. Пользователь слышал отклик через
//! три-четыре секунды после фразы, а спектр в интерфейсе отставал:
//! уровень звука тоже шлётся из этого цикла.
//!
//! Теперь детектор живёт в своём потоке. Цикл микрофона только кладёт
//! ему звук и забирает готовый результат: он никогда не ждёт GPU.
//! Задержка на распознавание ограничена самим инференсом.

use std::collections::VecDeque;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::voice::wake::{WakeEngine, WakeHit};

/// Порог самопочинки по ДЛИТЕЛЬНОСТИ очереди (3 с звука): если детектор
/// отстал больше, окно сбрасывается и копится заново. Дропать чанки точечно
/// НЕЛЬЗЯ — окно CTC живёт внутри детектора, дыра от пропущенного куска
/// делает его слепым ровно во время речи.
///
/// Раньше порог был в чанках (24), но размер чанка зависит от устройства и
/// драйвера: WASAPI даёт ~85 мс (24 чанка ≈ 2 с), CoreAudio — миллисекунды,
/// Bluetooth-гарнитура — ~170 мс (24 чанка ≈ 4 с). На чанках одна и та же
/// константа означала «полсекунды» или «4 секунды» на разных машинах.
const AUDIO_HEAL_SAMPLES: usize = 3 * crate::voice::wake::SAMPLE_RATE;

/** Очередь звука для детектора: без потерь. */
struct AudioQueue {
    inner: Mutex<VecDeque<Vec<f32>>>,
    cv: Condvar,
}

impl AudioQueue {
    fn new() -> Self {
        Self {
            inner: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
        }
    }

    /// Кладёт чанк без потерь.
    fn push(&self, chunk: Vec<f32>) {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        q.push_back(chunk);
        self.cv.notify_one();
    }

    /// Забирает ВСЁ накопленное одним забором (батч): воркер догоняет за
    /// один вызов детектора — он сам дробит батч по хопам. Пусто — ждёт
    /// не дольше `timeout`.
    fn pop_batch(&self, timeout: Duration) -> Option<Vec<f32>> {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if q.is_empty() {
            let (guard, _) = self
                .cv
                .wait_timeout(q, timeout)
                .unwrap_or_else(|e| e.into_inner());
            q = guard;
        }
        if q.is_empty() {
            return None;
        }
        let mut joined = Vec::new();
        for chunk in q.drain(..) {
            joined.extend_from_slice(&chunk);
        }
        Some(joined)
    }

    /// Сколько сэмплов ждёт обработки (для самопочинки по длительности).
    fn len_samples(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|c| c.len())
            .sum()
    }

    fn clear(&self) {
        let mut q = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        q.clear();
    }
}

/// Команды детектору: сброс состояния или подмена модели.
enum WakeCtl {
    Reset,
    Replace(Box<WakeEngine>),
    /// Предзаполнить окно детектора историческим аудио (16 кГц mono):
    /// свежий детектор иначе молчит, пока буфер не наполнится потоком.
    Prefill(Vec<f32>),
}

/// Готовый результат детектора.
pub struct WakeReply {
    /// Срабатывание активационной фразы (если было).
    pub hit: Option<WakeHit>,
    /// Audio of the actual detection, not a later microphone ring snapshot.
    pub(crate) activation: Arc<[f32]>,
    /// Счёт последнего окна — для диагностики порога.
    pub score: Option<f32>,
    /// Что услышала модель в последнем окне (дословный декод).
    pub decoded: String,
    /// Порог срабатывания детектора.
    pub threshold: f32,
    /// Фраза-активация (как в настройках).
    pub phrase: String,
    /// Человекочитаемая диагностика последнего окна.
    pub diag: String,
    /// Сколько занял последний расчёт — видно, кто виноват в задержке.
    pub elapsed: Duration,
    /// Сколько правок понадобилось, чтобы вписать фразу в декод.
    ///
    /// 0 — услышано буквально, 1 — одна фонетическая ошибка (ещё «Джарвис»),
    /// 2 и больше — чужое слово, срабатывать не должно.
    pub edits: Option<usize>,
    /// Признано ли совпадение допустимым (звук или одна правка).
    pub admissible: bool,
}

/// Не дать следующему окну затереть уже пойманное срабатывание.
///
/// Детектор считает окна чаще, чем движок забирает ответы, поэтому
/// сработавшее окно могло перезаписаться обычным до того, как движок его
/// увидит. Именно так терялось слово «Джарвис»: детектор возвращал
/// срабатывание со счётом −0.02, а движок так и не получал его.
fn keep_pending_hit(slot: &Option<WakeReply>, reply: &mut WakeReply) {
    if reply.hit.is_some() {
        return;
    }
    if let Some(prev) = slot.as_ref()
        && let Some(h) = prev.hit.as_ref()
    {
        reply.activation = Arc::clone(&prev.activation);
        reply.hit = Some(WakeHit {
            name: h.name.clone(),
            score: h.score,
        });
    }
}

/// Детектор активационной фразы в своём потоке.
pub struct WakeWorker {
    audio: Arc<AudioQueue>,
    reply: Arc<Mutex<Option<WakeReply>>>,
    ctl_tx: SyncSender<WakeCtl>,
}

impl WakeWorker {
    /// Запускает поток детектора с готовым движком.
    pub fn spawn(engine: WakeEngine) -> Self {
        let audio = Arc::new(AudioQueue::new());
        let reply: Arc<Mutex<Option<WakeReply>>> = Arc::new(Mutex::new(None));
        let (ctl_tx, ctl_rx) = sync_channel::<WakeCtl>(4);
        let a = Arc::clone(&audio);
        let r = Arc::clone(&reply);

        std::thread::Builder::new()
            .name("wake-detector".into())
            .spawn(move || {
                let mut det = engine;
                // Дамп входа детектора: включается JARVIS_WAKE_DUMP=1.
                // Файл — сырой PCM s16le 16 кГц mono: конвертируй в wav
                // через `ffmpeg -f s16le -ar 16000 -ac 1 -i <файл> out.wav`.
                let mut dump_writer: Option<std::fs::File> =
                    if std::env::var_os("JARVIS_WAKE_DUMP").is_some() {
                        let path = std::env::temp_dir().join("jarvis_wake_dump.pcm");
                        match std::fs::File::create(&path) {
                            Ok(f) => {
                                println!("🎧 Дамп входа wake-детектора: {}", path.display());
                                Some(f)
                            }
                            Err(e) => {
                                eprintln!("⚠️ Не открыть дамп wake: {e}");
                                None
                            }
                        }
                    } else {
                        None
                    };
                loop {
                    // Команды (сброс, смена модели) — приоритетнее звука.
                    while let Ok(cmd) = ctl_rx.try_recv() {
                        match cmd {
                            WakeCtl::Reset => {
                                det.reset();
                                a.clear();
                            }
                            WakeCtl::Replace(next) => {
                                det = *next;
                                a.clear();
                            }
                            WakeCtl::Prefill(samples) => {
                                det.prefill(&samples);
                            }
                        }
                    }

                    // Самопочинка: если детектор отстал больше чем на
                    // AUDIO_HEAL_SAMPLES (3 с звука), окно всё равно
                    // бесполезно — сбрасываем и начинаем заново, но НЕ
                    // выбрасываем куски точечно: дыры в окне делали детектор
                    // слепым ровно во время речи.
                    if a.len_samples() > AUDIO_HEAL_SAMPLES {
                        eprintln!(
                            "⚠️ Wake-детектор отстал больше чем на {} с звука — сбрасываю очередь",
                            AUDIO_HEAL_SAMPLES / crate::voice::wake::SAMPLE_RATE
                        );
                        det.reset();
                        a.clear();
                    }

                    let Some(chunk) = a.pop_batch(Duration::from_millis(50)) else {
                        continue;
                    };
                    // Дамп входа детектора (JARVIS_WAKE_DUMP=1): ровно то,
                    // что детектор слышит после ресемплинга — им можно
                    // прогнать wake_live_sim и отличить «плохой звук» от
                    // бага пайплайна. Сырой PCM без заголовка: поток не
                    // завершается штатно, wav-заголовок остался бы битым.
                    if let Some(writer) = dump_writer.as_mut() {
                        use std::io::Write as _;
                        let mut bytes = Vec::with_capacity(chunk.len() * 2);
                        for &s in &chunk {
                            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                            bytes.extend_from_slice(&v.to_le_bytes());
                        }
                        let _ = writer.write_all(&bytes);
                        let _ = writer.flush();
                    }
                    let started = Instant::now();
                    let hit = det.process_16k(&chunk);
                    let score = det.last_score();
                    let diag = det.describe();
                    let decoded = det.last_decoded();
                    let threshold = det.threshold();
                    let phrase = det.phrase().to_string();
                    let edits = det.edits();
                    let admissible = det.admissible();
                    let mut slot = r.lock().unwrap_or_else(|e| e.into_inner());
                    let mut reply = WakeReply {
                        activation: if hit.is_some() {
                            Arc::from(det.activation_window())
                        } else {
                            Arc::default()
                        },
                        hit,
                        score,
                        decoded,
                        threshold,
                        phrase,
                        diag,
                        elapsed: started.elapsed(),
                        edits,
                        admissible,
                    };
                    // Срабатывание нельзя затирать следующим окном.
                    keep_pending_hit(&slot, &mut reply);
                    *slot = Some(reply);
                }
            })
            .expect("не создать поток wake-детектора");

        Self {
            audio,
            reply,
            ctl_tx,
        }
    }

    /// Отдать звук детектору. Неблокирующий: цикл микрофона не ждёт GPU.
    pub fn push_audio(&self, chunk: Vec<f32>) {
        self.audio.push(chunk);
    }

    /// Забрать свежий результат (если он есть).
    pub fn take_reply(&self) -> Option<WakeReply> {
        self.reply.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Сбросить состояние детектора (после срабатывания или паузы).
    pub fn reset(&self) {
        let _ = self.ctl_tx.try_send(WakeCtl::Reset);
        self.audio.clear();
    }

    /// Подменить детектор и предзаполнить его окно хвостом pre-roll:
    /// горячая смена настроек не должна оставлять детектор слепым.
    pub fn replace_with_prefill(&self, engine: WakeEngine, samples: Vec<f32>) {
        let _ = self.ctl_tx.try_send(WakeCtl::Replace(Box::new(engine)));
        let _ = self.ctl_tx.try_send(WakeCtl::Prefill(samples));
    }

    /// Подменить модель детектора (новое слово-активация).
    pub fn replace(&self, engine: WakeEngine) {
        let _ = self.ctl_tx.try_send(WakeCtl::Replace(Box::new(engine)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(hit: Option<WakeHit>) -> WakeReply {
        WakeReply {
            activation: if hit.is_some() {
                Arc::from([0.4, 0.2])
            } else {
                Arc::default()
            },
            hit,
            score: Some(-0.02),
            decoded: "жарвис".into(),
            threshold: -0.13,
            phrase: "джарвис".into(),
            diag: String::new(),
            elapsed: std::time::Duration::from_millis(1),
            edits: Some(0),
            admissible: true,
        }
    }

    #[test]
    fn срабатывание_не_затирается_следующим_окном() {
        // Сработавшее окно ждёт, пока движок его заберёт.
        let pending = Some(reply(Some(WakeHit {
            name: "джарвис".into(),
            score: -0.02,
        })));
        let mut next = reply(None);
        keep_pending_hit(&pending, &mut next);
        assert_eq!(&*next.activation, &[0.4, 0.2]);
        assert!(next.hit.is_some(), "срабатывание не должно затереться");
    }

    #[test]
    fn новое_срабатывание_не_перезаписывается_старым() {
        let pending = Some(reply(Some(WakeHit {
            name: "джарвис".into(),
            score: -0.02,
        })));
        let mut fresh = reply(Some(WakeHit {
            name: "джарвис".into(),
            score: -0.05,
        }));
        keep_pending_hit(&pending, &mut fresh);
        assert_eq!(fresh.hit.unwrap().score, -0.05);
    }

    #[test]
    fn без_срабатывания_в_очереди_остаётся_пусто() {
        let mut next = reply(None);
        keep_pending_hit(&None, &mut next);
        assert!(next.hit.is_none());
    }
}

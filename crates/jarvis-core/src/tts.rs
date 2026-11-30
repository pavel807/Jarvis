//! TTS: OmniVoice 0.6B (Q8_0) через готовые бинарники audio.cpp —
//! единственный движок синтеза (клон голоса по voice-ref WAV, 24 кГц).
//! Воспроизведение любых WAV, эмиссия `AudioLevel` для анимации UI-сферы.

use crate::audio::OutputPlayer;
use crate::events::{EventTx, JarvisEvent};
use crate::logging;
use crate::paths;
use anyhow::{Context, Result, bail};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::collections::{HashMap, VecDeque, hash_map::DefaultHasher};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};

/// v11: единственный движок синтеза — OmniVoice через audio.cpp
/// (voice-ref клонирование, 24 кГц); ZONOS3/candle удалён.
/// Кэш v10 не совместим ни по звуку, ни по частоте.
const TTS_ENGINE_VERSION: &str = "jarvis-tts-v11-omnivoice";
const TTS_CACHE_MAX_CHARS: usize = 200;
const TTS_WAIT_TIMEOUT_SECS: u64 = 600;
pub const TTS_CACHE_MAX_BYTES: u64 = 300 * 1024 * 1024;
const LEVEL_WINDOW_MS: u64 = 40;

/// Движок синтеза речи. Сигнатуры не привязаны к конкретному движку:
/// плеер в этом файле работает с любым `Arc<dyn SpeechEngine>`.
pub trait SpeechEngine: Send + Sync {
    /// Частота дискретизации, на которой движок отдаёт сэмплы.
    fn sample_rate(&self) -> u32;

    /// Синтез голосом по умолчанию.
    fn speak(&self, text: &str, speed: f32) -> Result<Vec<f32>>;

    /// Синтез указанным голосом.
    fn speak_with(&self, voice: &str, text: &str, speed: f32) -> Result<Vec<f32>>;

    /// Имя движка (в логи и метки).
    fn engine_name(&self) -> &'static str;

    /// Число шагов диффузии: None — умолчание модели (32 шага). Меньше
    /// шагов — быстрее синтез (и раньше первый звук), но грубее голос.
    /// Движки без такой настройки значение игнорируют.
    fn set_steps(&self, steps: Option<u32>) {
        set_inference_steps(steps.unwrap_or(0));
    }

    /// Прогрев движка (компиляция пайплайнов, первые аллокации): вызывается
    /// сразу после загрузки, чтобы первый боевой ответ не ждал этого.
    fn warm_up(&self) {}

    /// Потоковая озвучка: блоки аудио с флагом последнего. Дефолт —
    /// синтез целиком одним блоком.
    fn speak_streaming(
        &self,
        text: &str,
        speed: f32,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Vec<f32>, bool),
    ) -> Result<()> {
        let _cancel = cancel;
        let audio = self.speak(text, speed)?;
        if !audio.is_empty() {
            emit(audio, true);
        }
        Ok(())
    }
}

static TTS_SPEED: RwLock<f32> = RwLock::new(1.0);

pub fn set_current_speed(speed: f32) {
    *TTS_SPEED.write().unwrap_or_else(|e| e.into_inner()) = speed.clamp(0.5, 1.5);
}

pub fn current_speed() -> f32 {
    *TTS_SPEED.read().unwrap_or_else(|e| e.into_inner())
}

static TTS_VOICE: RwLock<String> = RwLock::new(String::new());

/// Число шагов диффузии OmniVoice: 0 — умолчание модели (32).
///
/// 20 шагов — баланс разборчивости и скорости: синтез заметно чётче, чем
/// на 12 шагах, но всё ещё быстрее полного качества. Меньше 8 — голос
/// начинает «заикаться», больше 32 — медленно и без выигрыша.
static TTS_STEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Задать число шагов диффузии (0 — умолчание модели).
pub fn set_inference_steps(steps: u32) {
    TTS_STEPS.store(steps, Ordering::SeqCst);
}

/// Текущее число шагов диффузии (0 — умолчание модели).
pub fn current_inference_steps() -> u32 {
    TTS_STEPS.load(Ordering::SeqCst)
}

/// Клонировать голос из записи: аудиофайл (wav/mp3) → voice-ref WAV
/// (моно, 24 кГц, ≤30 с) в `voices/`. Запись — 5–30 секунд чистой речи
/// одного диктора; длиннее обрезаем.
pub fn clone_voice_from_file(path: &Path, name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        bail!("Имя голоса — латиница, цифры, «_» и «-»");
    }
    let samples = decode_audio(path)?;
    let secs = samples.len() as f64 / 24_000.0;
    if secs < 3.0 {
        bail!("Запись слишком короткая ({secs:.1} с) — нужно 5–30 секунд речи");
    }
    let trimmed = &samples[..samples.len().min(30 * 24_000)];
    crate::tts_omnivoice::write_voice_ref(name, trimmed)?;

    // OmniVoice клонирует голос только с reference_text — транскриптом
    // референса. Пробуем GigaAM (если скачан); без транскрипта
    // голос останется на полке до появления STT: движок откатится на
    // дефолтный и подскажет в логе.
    match transcribe_reference(trimmed) {
        Ok(transcript) if !transcript.is_empty() => {
            let dir = crate::model_fetch::omnivoice_voices_dir();
            fs::write(dir.join(format!("{name}.txt")), transcript)?;
        }
        Ok(_) => logging::warn(
            "⚠️ GigaAM не вернул транскрипт записи — голос без reference_text              пока не озвучивается (скачай модель распознавания и переклонируй)",
        ),
        Err(e) => logging::warn(format!(
            "⚠️ Транскрипт референса не сделан: {e:#} — голос без reference_text              пока не озвучивается"
        )),
    }
    Ok(())
}

/// Транскрипт референса боевым GigaAM'ом (16 кГц).
fn transcribe_reference(samples: &[f32]) -> Result<String> {
    let mut stt = crate::stt::Stt::load(&crate::paths::models_dir())
        .context("Модель распознавания не скачана")?;
    let mono16 = crate::audio::resample_audio(
        samples,
        crate::tts_omnivoice::SAMPLE_RATE as usize,
        16_000,
    );
    stt.transcribe(&mono16)
        .context("Распознавание референса не удалось")
}

/// Открыть WAV на чтение (нужно и движку omnivoice).
pub fn read_wav_file(
    path: &Path,
) -> Result<WavReader<std::io::BufReader<fs::File>>> {
    WavReader::open(path).with_context(|| format!("Не открыть {:?}", path))
}

/// Декод аудиофайла в моно f32 24 кГц (voice-ref): wav — hound, mp3 —
/// minimp3, ресемпл rubato.
pub fn decode_audio(path: &Path) -> Result<Vec<f32>> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
    {
        Some(ext) if ext == "wav" => decode_wav_any_rate(path),
        Some(ext) if ext == "mp3" => decode_mp3(path),
        Some(ext) => bail!("Формат {ext} не поддерживается — возьми wav или mp3"),
        None => bail!("Неизвестный формат — нужен wav или mp3"),
    }
}

/// WAV любого канального набора и частоты: моно, f32.
fn decode_wav_any_rate(path: &Path) -> Result<Vec<f32>> {
    let mut reader = WavReader::open(path).with_context(|| format!("Не открыть {:?}", path))?;
    let spec = reader.spec();
    let rate = spec.sample_rate;
    let ch = spec.channels as usize;
    let raw: Vec<f32> = if spec.sample_format == SampleFormat::Float {
        reader.samples::<f32>().filter_map(|s| s.ok()).collect()
    } else {
        let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
        reader
            .samples::<i32>()
            .filter_map(|s| s.ok())
            .map(|s| s as f32 / max)
            .collect()
    };
    let mono: Vec<f32> = if ch > 1 {
        raw.chunks(ch)
            .map(|c| c.iter().sum::<f32>() / ch as f32)
            .collect()
    } else {
        raw
    };
    resample_if_needed(mono, rate)
}

/// mp3 через minimp3: первый поток, моно из каналов, f32.
fn decode_mp3(path: &Path) -> Result<Vec<f32>> {
    let file = fs::File::open(path).with_context(|| format!("Не открыть {:?}", path))?;
    let mut decoder = minimp3::Decoder::new(file);
    let mut raw: Vec<i16> = Vec::new();
    let mut rate: u32 = 44100;
    let mut channels = 1usize;
    loop {
        match decoder.next_frame() {
            Ok(frame) => {
                rate = frame.sample_rate.max(1) as u32;
                channels = frame.channels as usize;
                raw.extend_from_slice(&frame.data);
            }
            Err(minimp3::Error::Eof) => break,
            Err(minimp3::Error::SkippedData) => continue,
            Err(e) => return Err(e).context("Ошибка декодирования mp3"),
        }
    }
    let mono: Vec<f32> = if channels > 1 {
        raw.chunks(channels)
            .map(|c| c.iter().map(|&v| v as f32 / 32768.0).sum::<f32>() / channels as f32)
            .collect()
    } else {
        raw.iter().map(|&v| v as f32 / 32768.0).collect()
    };
    resample_if_needed(mono, rate.max(1))
}

fn resample_if_needed(samples: Vec<f32>, rate: u32) -> Result<Vec<f32>> {
    if rate == crate::tts_omnivoice::SAMPLE_RATE {
        return Ok(samples);
    }
    Ok(crate::audio::resample_audio(
        &samples,
        rate as usize,
        crate::tts_omnivoice::SAMPLE_RATE as usize,
    ))
}

/// Голоса: `voices/<имя>.wav` в каталоге модели
/// (голос «jarvis» — основной, первым).
pub fn voices() -> Vec<(String, String)> {
    let dir = crate::model_fetch::omnivoice_voices_dir();
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(base) = name.strip_suffix(".wav") {
                let desc = if base == "jarvis" {
                    "основной мужской"
                } else {
                    "загруженный тобой"
                };
                out.push((base.to_string(), desc.to_string()));
            }
        }
    }
    out.sort_by(|a, b| {
        let ja = a.0 == "jarvis";
        let jb = b.0 == "jarvis";
        jb.cmp(&ja).then(a.0.cmp(&b.0))
    });
    out
}

/// Голос Джарвиса — единственный, и он не переключается.
///
/// Это тембр ассистента, а не настройка: смена голоса в интерфейсе или в
/// settings.toml приводила к тому, что Джарвис начинал говорить чужим
/// голосом (в том числе «загруженным тобой», которого вовсе нет на диске).
/// Любой путь смены голоса сведён к одному значению.
pub const VOICE: &str = "jarvis";

pub fn current_voice() -> String {
    VOICE.to_string()
}

pub fn set_current_voice(_voice: String) {
    *TTS_VOICE.write().unwrap_or_else(|e| e.into_inner()) = VOICE.to_string();
}

pub struct SharedTtsState {
    pub tts: Mutex<Option<Arc<dyn SpeechEngine>>>,
    pub condvar: Condvar,
}

pub type SharedTts = Arc<SharedTtsState>;

impl SharedTtsState {
    pub fn new() -> Self {
        Self {
            tts: Mutex::new(None),
            condvar: Condvar::new(),
        }
    }
}

impl Default for SharedTtsState {
    fn default() -> Self {
        Self::new()
    }
}

/// Загрузить движок синтеза OmniVoice в фоне (единственный движок).
pub fn spawn_tts_loader(shared: &SharedTts, tts_failed: &Arc<AtomicBool>, _voice: &str) {
    let shared = Arc::clone(shared);
    let tts_failed = Arc::clone(tts_failed);
    // Голос всегда «jarvis»: переключать нечего.
    let voice = VOICE.to_string();
    set_current_voice(voice.clone());

    std::thread::spawn(move || {
        logging::info(format!(
            "🧠 Загрузка TTS (OmniVoice/audio.cpp, голос «{voice}») в фоне..."
        ));
        match load_omnivoice_voice(&voice) {
            Ok(engine) => {
                // Прогрев в фоне: первый синтез компилирует пайплайны Metal
                // и делает первые аллокации — пусть это будет сейчас, а не
                // в момент, когда пользователь ждёт первый звук.
                engine.warm_up();
                let mut guard = shared.tts.lock().unwrap_or_else(|e| e.into_inner());
                *guard = Some(engine);
                shared.condvar.notify_all();
                logging::info("✅ TTS готов к озвучке");
            }
            Err(e) => {
                logging::error(format!("❌ Ошибка загрузки TTS: {e:#}"));
                // Единственный движок: без модели и бинарника голос замолчит
                // до скачивания (кнопка «Скачать» или смена голоса
                // перезапустит загрузку).
                tts_failed.store(true, Ordering::SeqCst);
                shared.condvar.notify_all();
            }
        }
    });
}

/// Поднять голос OmniVoice: скачать модель и бинарник, собрать движок.
fn load_omnivoice_voice(voice: &str) -> Result<Arc<dyn SpeechEngine>> {
    Ok(Arc::new(
        crate::tts_omnivoice::OmnivoiceEngine::load(voice)?,
    ))
}

/// Разовый синтез для утилит (wake-эталоны, негативы, диагностика):
/// движок поднимается на один набор фраз и закрывается.
pub fn open_omnivoice_voice(voice: &str) -> Result<Arc<dyn SpeechEngine>> {
    load_omnivoice_voice(voice)
}

pub fn set_voice(shared: &SharedTts, tts_failed: &Arc<AtomicBool>, _voice: &str) {
    spawn_tts_loader(shared, tts_failed, VOICE);
}

pub fn prune_tts_cache() {
    let dir = paths::tts_cache_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };

    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "wav"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();

    let total: u64 = files.iter().map(|(_, size, _)| size).sum();
    if total <= TTS_CACHE_MAX_BYTES {
        return;
    }

    files.sort_by_key(|(t, _, _)| *t);

    let mut removed = 0u64;
    for (_, size, path) in files {
        if total - removed <= TTS_CACHE_MAX_BYTES {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            removed += size;
        }
    }

    if removed > 0 {
        logging::info(format!(
            "🧹 Кэш TTS уменьшен на {:.1} МБ",
            removed as f64 / 1048576.0
        ));
    }
}

fn tts_cache_path(text: &str, voice: &str, speed: f32) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    TTS_ENGINE_VERSION.hash(&mut hasher);
    // Движок в ключе: кэш zonos v10 не совместим ни по звуку, ни по частоте.
    "omnivoice".hash(&mut hasher);
    voice.hash(&mut hasher);
    ((speed * 100.0).round() as i64).hash(&mut hasher);
    text.trim().hash(&mut hasher);
    paths::tts_cache_dir().join(format!("{:016x}.wav", hasher.finish()))
}

fn write_wav_i16(path: &Path, spec: WavSpec, samples: &[f32]) -> Result<()> {
    let mut writer =
        WavWriter::create(path, spec).with_context(|| format!("Не удалось создать {:?}", path))?;
    for &s in samples {
        writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

fn read_wav_mono(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut reader =
        WavReader::open(path).with_context(|| format!("Не удалось открыть {:?}", path))?;
    let spec = reader.spec();

    let raw: Vec<f32> = match spec.sample_format {
        SampleFormat::Int => reader
            .samples::<i16>()
            .filter_map(|s| s.ok())
            .map(|s| s as f32 / 32768.0)
            .collect(),
        SampleFormat::Float => reader.samples::<f32>().filter_map(|s| s.ok()).collect(),
    };

    let mono = if spec.channels > 1 {
        crate::audio::downmix_f32(&raw, spec.channels as usize)
    } else {
        raw
    };

    Ok((mono, spec.sample_rate))
}

fn peak_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let win = 2400usize;
    samples
        .chunks(win)
        .map(crate::audio::calculate_rms)
        .fold(0.0f32, f32::max)
}

fn wait_for_tts(
    shared_tts: &SharedTts,
    tts_failed: &AtomicBool,
    timeout: Duration,
) -> Option<Arc<dyn SpeechEngine>> {
    let mut guard = shared_tts.tts.lock().unwrap_or_else(|e| e.into_inner());
    let start = Instant::now();

    while guard.is_none() {
        if tts_failed.load(Ordering::SeqCst) {
            logging::error("❌ Загрузка TTS завершилась ошибкой.");
            return None;
        }

        let elapsed = start.elapsed();
        if elapsed >= timeout {
            logging::error(format!("❌ Не дождался готовности TTS за {timeout:?}."));
            return None;
        }

        let remaining = timeout - elapsed;
        match shared_tts.condvar.wait_timeout(guard, remaining) {
            Ok((g, _)) => guard = g,
            Err(e) => guard = e.into_inner().0,
        }
    }

    guard.clone()
}

/// Сообщения аудио-конвейера. Определение живёт в `llm`, чтобы разговорный
/// конвейер (ask/ask_web) компилировался и там, где голосового стека нет
/// (iOS): канал существует, озвучку делает интерфейс, реплики не теряются.
pub use crate::llm::AudioMessage;

fn play_via(output: &Option<OutputPlayer>, path: &str, stop_flag: &AtomicBool) -> Result<()> {
    match output {
        Some(player) => player.play_wav(path, stop_flag),
        None => bail!("Выходной аудиопоток недоступен"),
    }
}

/// Прогрессивный эмиттер уровня TTS: блоки аудио приходят по мере
/// генерации, уровень считается по мере «воспроизведения» — с тем же
/// окном и затуханием, что у классического эмиттера.
struct LevelPacer {
    tx: Sender<Option<Vec<f32>>>,
}

impl LevelPacer {
    fn new(events: EventTx, device_rate: usize, stop_flag: Arc<AtomicBool>) -> Self {
        let (tx, rx) = channel::<Option<Vec<f32>>>();
        std::thread::spawn(move || {
            let window = ((device_rate as u64 * LEVEL_WINDOW_MS / 1000).max(1)) as usize;
            let mut pending: VecDeque<f32> = VecDeque::new();
            let mut held = 0.0f32;
            let mut peak_ema = 1e-4f32;
            let start = Instant::now();
            let mut consumed = 0usize;
            let mut closed = false;
            while !closed {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                match rx.recv_timeout(Duration::from_millis(15)) {
                    Ok(Some(block)) => {
                        let peak = block.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
                        peak_ema = peak_ema * 0.8 + peak * 0.2;
                        pending.extend(block);
                    }
                    Ok(None) => closed = true,
                    Err(_) => break,
                }
                let mut play_window = |slice: &[f32]| {
                    let rms = crate::audio::calculate_rms(slice);
                    let peak_abs = slice.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
                    let gain = (0.35 / peak_ema).clamp(0.5, 8.0);
                    let raw = ((rms * gain).max(peak_abs * gain * 0.75)).min(1.0);
                    held = if raw > held { raw } else { held * 0.72 };
                    let _ = events.send(JarvisEvent::AudioLevel {
                        level: held,
                        source: "tts".into(),
                    });
                };
                if pending.len() >= window {
                    let slice: Vec<f32> = pending.drain(..window).collect();
                    play_window(&slice);
                    consumed += window;
                    let target = Duration::from_millis(
                        (consumed as u64 * 1000 / device_rate.max(1) as u64)
                            .max(LEVEL_WINDOW_MS as u64),
                    );
                    let elapsed = start.elapsed();
                    if target > elapsed {
                        std::thread::sleep(target - elapsed);
                    }
                } else if closed && !pending.is_empty() {
                    let slice: Vec<f32> = pending.drain(..).collect();
                    play_window(&slice);
                }
            }
            let _ = events.send(JarvisEvent::AudioLevel {
                level: 0.0,
                source: "tts".into(),
            });
        });
        Self { tx }
    }

    fn push(&self, block: &[f32]) {
        let _ = self.tx.send(Some(block.to_vec()));
    }

    fn finish(&self) {
        let _ = self.tx.send(None);
    }
}

fn spawn_playback_level_emitter(
    events: EventTx,
    samples: Vec<f32>,
    sample_rate: usize,
    stop_flag: Arc<AtomicBool>,
) {
    if samples.is_empty() || sample_rate == 0 {
        return;
    }

    let peak = peak_rms(&samples).max(1e-4);
    let gain = (0.35 / peak).clamp(0.5, 8.0);

    std::thread::spawn(move || {
        let window = (sample_rate as u64 * LEVEL_WINDOW_MS / 1000).max(1) as usize;
        let total = samples.len();
        let start = Instant::now();
        let mut pos = 0usize;
        let mut held = 0.0f32;
        const DECAY: f32 = 0.72;

        while pos < total {
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }

            let end = (pos + window).min(total);
            let slice = &samples[pos..end];

            let rms = crate::audio::calculate_rms(slice);
            let peak_abs = slice.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
            let raw = ((rms * gain).max(peak_abs * gain * 0.75)).min(1.0);

            held = if raw > held { raw } else { held * DECAY };

            let _ = events.send(JarvisEvent::AudioLevel {
                level: held,
                source: "tts".into(),
            });

            pos = end;

            let target = Duration::from_millis(
                (pos as u64 * 1000 / sample_rate as u64).max(LEVEL_WINDOW_MS),
            );
            let elapsed = start.elapsed();
            if target > elapsed {
                std::thread::sleep(target - elapsed);
            }
        }

        let _ = events.send(JarvisEvent::AudioLevel {
            level: 0.0,
            source: "tts".into(),
        });
    });
}

fn play_wav_with_level(
    events: &EventTx,
    output: &Option<OutputPlayer>,
    path: &str,
    stop_flag: &Arc<AtomicBool>,
) {
    let Ok((mono, src_rate)) = read_wav_mono(Path::new(path)) else {
        if let Err(e) = play_via(output, path, stop_flag) {
            logging::warn(format!("⚠️ Ошибка воспроизведения файла ({path}): {e}"));
        }
        return;
    };

    let Some(player) = output else {
        return;
    };

    let device_rate = player.device_sample_rate();
    let out = if src_rate as usize != device_rate {
        crate::audio::resample_audio(&mono, src_rate as usize, device_rate)
    } else {
        mono
    };

    spawn_playback_level_emitter(
        events.clone(),
        out.clone(),
        device_rate,
        Arc::clone(stop_flag),
    );
    player.enqueue(&out);
    player.wait_drain(stop_flag);
}

/// Доигрывает готовые сэмплы: фейд в конце, ресемплинг под устройство,
/// эмиттер уровня, хвостовая пауза по последнему знаку. Общий финал
/// озвучки ответа и превью голоса — чтобы пауза и затухание звучали
/// одинаково в обоих путях.
#[allow(clippy::too_many_arguments)]
fn enqueue_playback(
    events: &EventTx,
    player: &OutputPlayer,
    stop_flag: &Arc<AtomicBool>,
    device_rate: usize,
    mut samples: Vec<f32>,
    speed: f32,
    text: &str,
    sample_rate: u32,
    drain: bool,
) {
    let fade_len = (device_rate as f32 * 0.015) as usize;
    let n = samples.len();
    if n > fade_len && fade_len > 0 {
        for i in 0..fade_len {
            let k = 1.0 - (i as f32 / fade_len as f32);
            samples[n - 1 - i] *= k;
        }
    }

    let src_rate = (sample_rate as f32 * speed).round() as usize;
    let out = if src_rate != device_rate {
        crate::audio::resample_audio(&samples, src_rate, device_rate)
    } else {
        samples
    };

    spawn_playback_level_emitter(
        events.clone(),
        out.clone(),
        device_rate,
        Arc::clone(stop_flag),
    );
    player.enqueue(&out);

    let pause_ms = if text.ends_with(['.', '!', '?']) {
        140
    } else if text.ends_with([',', ';', ':']) {
        80
    } else {
        40
    };
    let tail_samples = (device_rate as f32 * pause_ms as f32 / 1000.0) as usize;
    player.enqueue(&vec![0.0f32; tail_samples]);

    // Небольшой запас тишины в конце куска: плеер проигрывает его перед
    // синтезом следующего, так что 180 мс превращались в заметную паузу.
    let grace = (device_rate as f32 * 0.080) as usize;
    player.enqueue(&vec![0.0f32; grace]);
    if drain {
        player.wait_drain(stop_flag);
    }
}

/// Режет текст на куски ≤ max симв. для синтеза по частям: длинная
/// AR-генерация деградирует (300+ кадров — каша во второй половине).
/// Границы — предложения, затем запятые/тире, затем слова; короткие
/// соседи склеиваются, чтобы не плодить микропаузы.
pub fn split_speech(text: &str, max: usize) -> Vec<String> {
    let text = text.trim();
    if text.chars().count() <= max {
        return vec![text.to_string()];
    }

    // Предложения с пунктуацией на месте.
    let mut sentences: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut prev_break = false;
    for c in text.chars() {
        current.push(c);
        let is_end = matches!(c, '.' | '!' | '?' | '…');
        if is_end && !prev_break {
            sentences.push(current.trim().to_string());
            current.clear();
        }
        prev_break = is_end;
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_string());
    }

    let mut pieces: Vec<String> = Vec::new();
    let mut current = String::new();
    for sentence in sentences {
        let s = sentence.trim();
        if s.is_empty() {
            continue;
        }
        // Длинное предложение — режем по запятым/тире, затем по словам.
        if s.chars().count() > max {
            // Накопленное до него выкладываем СНАЧАЛА: иначе длинное
            // предложение, разбитое на части, уезжало бы в конец ответа
            // и фразы звучали в неверном порядке («Привет» — в конце).
            if !current.trim().is_empty() {
                pieces.push(current.trim().to_string());
                current.clear();
            }
            let mut part = String::new();
            for word in s.split_inclusive(|c| matches!(c, ',' | ';' | ':' | ' ')) {
                if part.chars().count() + word.trim_end().chars().count() > max && !part.is_empty()
                {
                    pieces.push(part.trim().to_string());
                    part.clear();
                }
                part.push_str(word);
            }
            if !part.trim().is_empty() {
                pieces.push(part.trim().to_string());
            }
            continue;
        }
        // Короткое — клеим к текущему куску, если влезает.
        if current.chars().count() + s.chars().count() + 1 > max && !current.is_empty() {
            pieces.push(current.trim().to_string());
            current.clear();
        }
        if current.is_empty() {
            current.push_str(s);
        } else {
            current.push(' ');
            current.push_str(s);
        }
    }
    if !current.trim().is_empty() {
        pieces.push(current.trim().to_string());
    }
    pieces.retain(|p| !p.is_empty());
    if pieces.is_empty() {
        vec![text.to_string()]
    } else {
        pieces
    }
}

/// Первый кусок делаем коротким: первый звук должен появиться как можно
/// раньше.
///
/// Остальные куски не трогаем — они догоняют по мере готовности, а вот
/// первая фраза стоила нескольких секунд тишины: пока она синтезируется,
/// пользователь ждёт молча.
pub fn first_piece_short(pieces: Vec<String>, first_max: usize) -> Vec<String> {
    if pieces.len() < 2 {
        return pieces;
    }
    let mut head = split_speech(&pieces[0], first_max);
    if head.is_empty() {
        return pieces;
    }
    let mut out = Vec::with_capacity(pieces.len() + head.len());
    out.append(&mut head);
    out.extend(pieces.into_iter().skip(1));
    out
}

/// Синтез и воспроизведение одного куска текста. `drain` — дождаться конца
/// проигрывания (последний кусок фразы); для промежуточных кусков false:
/// следующий синтезируется, пока звучит текущий.
#[allow(clippy::too_many_arguments)]
fn synthesize_chunk(
    events: &EventTx,
    output: &Option<OutputPlayer>,
    tts_shared: &SharedTts,
    tts_failed: &AtomicBool,
    stop_audio_flag: &Arc<AtomicBool>,
    text: &str,
    voice: &str,
    speed: f32,
    drain: bool,
    is_last: bool,
) {
    let can_cache = text.chars().count() <= TTS_CACHE_MAX_CHARS;
    let cache_path = tts_cache_path(text, voice, speed);

    if can_cache && cache_path.exists() {
        let cache_path_str = cache_path.to_string_lossy().to_string();
        play_wav_with_level(events, output, &cache_path_str, stop_audio_flag);
        if let Some(player) = output {
            let device_rate = player.device_sample_rate();
            // Запас тишины — только на последнем куске фразы.
            if is_last {
                let grace = (device_rate as f32 * 0.080) as usize;
                player.enqueue(&vec![0.0f32; grace]);
            }
            if drain {
                player.wait_drain(stop_audio_flag);
            }
        }
        return;
    }

    let Some(engine) = wait_for_tts(
        tts_shared,
        tts_failed,
        Duration::from_secs(TTS_WAIT_TIMEOUT_SECS),
    ) else {
        logging::warn(format!("⚠️ TTS не готов. Фраза не озвучена: \"{text}\""));
        return;
    };

    if stop_audio_flag.load(Ordering::SeqCst) {
        return;
    }

    let Some(player) = output else {
        logging::warn("⚠️ Выходной аудиопоток недоступен, фраза пропущена");
        return;
    };
    let device_rate = player.device_sample_rate();

    let streaming = std::env::var("JARVIS_TTS_STREAM")
        .map(|v| v != "0")
        .unwrap_or(true);
    if streaming {
        // Потоковая озвучка — по умолчанию: блоки аудио воспроизводятся по
        // мере генерации, речь начинается через ~0.6 с вместо всей фразы.
        // Первый блок прогоняется через ASR до начала звука — при мусоре
        // попытка пересинтезируется до воспроизведения. Классический путь
        // целиком: JARVIS_TTS_STREAM=0.
        let mut accepted: Vec<f32> = Vec::new();
        let pacer = LevelPacer::new(events.clone(), device_rate, Arc::clone(stop_audio_flag));
        // Ресемплер держит состояние между блоками: без этого каждый блок
        // ресемплился с нуля, и на стыках фразы слышны щелчки, а темп
        // «уплывал» (фильтр начинался заново с нулевой фазой).
        let stream_resampler = std::cell::RefCell::new(
            crate::resample::Resampler::new(engine.sample_rate() as usize, device_rate)
                .ok(),
        );
        let result = engine.speak_streaming(text, speed, stop_audio_flag, &mut |block, last| {
            if can_cache {
                accepted.extend_from_slice(&block);
            }
            let src_rate = (engine.sample_rate() as f32 * speed).round() as usize;
            let out = if src_rate != device_rate {
                let mut r = stream_resampler.borrow_mut();
                let mut buf = Vec::with_capacity(block.len() * device_rate / src_rate + 64);
                match r.as_mut() {
                    Some(res) => res.process(&block, &mut buf),
                    None => buf = crate::audio::resample_audio(&block, src_rate, device_rate),
                }
                buf
            } else {
                block
            };
            pacer.push(&out);
            player.enqueue(&out);
            if last {
                let pause_ms = if text.ends_with(['.', '!', '?']) {
                    140
                } else if text.ends_with([',', ';', ':']) {
                    80
                } else {
                    40
                };
                let tail = (device_rate as f32 * pause_ms as f32 / 1000.0) as usize;
                player.enqueue(&vec![0.0f32; tail]);
                // Запас тишины — только на последнем куске фразы: в
                // середине он звучал как запинка.
                if is_last {
                    let grace = (device_rate as f32 * 0.080) as usize;
                    player.enqueue(&vec![0.0f32; grace]);
                }
            }
        });
        pacer.finish();
        match result {
            Ok(()) => {
                if can_cache && !accepted.is_empty() {
                    if let Err(e) = fs::create_dir_all(paths::tts_cache_dir()) {
                        logging::warn(format!("⚠️ Не удалось создать папку кэша речи: {e}"));
                    }
                    let spec = WavSpec {
                        channels: 1,
                        sample_rate: (engine.sample_rate() as f32 * speed).round() as u32,
                        bits_per_sample: 16,
                        sample_format: SampleFormat::Int,
                    };
                    if let Err(e) = write_wav_i16(&cache_path, spec, &accepted) {
                        logging::warn(format!("⚠️ Не удалось сохранить кэш речи: {e}"));
                    }
                }
            }
            Err(e) => {
                logging::warn(format!("⚠️ Ошибка синтеза речи: {e:#}"));
                if can_cache {
                    let _ = fs::remove_file(&cache_path);
                }
            }
        }
        if drain {
            player.wait_drain(stop_audio_flag);
        }
        if stop_audio_flag.load(Ordering::SeqCst) && can_cache {
            let _ = fs::remove_file(&cache_path);
        }
        return;
    }

    match engine.speak(text, speed) {
        Ok(samples) if !samples.is_empty() => {
            if can_cache {
                if let Err(e) = fs::create_dir_all(paths::tts_cache_dir()) {
                    logging::warn(format!("⚠️ Не удалось создать папку кэша речи: {e}"));
                }
                let spec = WavSpec {
                    channels: 1,
                    sample_rate: (engine.sample_rate() as f32 * speed).round() as u32,
                    bits_per_sample: 16,
                    sample_format: SampleFormat::Int,
                };
                if let Err(e) = write_wav_i16(&cache_path, spec, &samples) {
                    logging::warn(format!("⚠️ Не удалось сохранить кэш речи: {e}"));
                }
            }

            enqueue_playback(
                events,
                player,
                stop_audio_flag,
                device_rate,
                samples,
                speed,
                text,
                engine.sample_rate(),
                drain,
            );
        }
        Ok(_) => logging::warn("⚠️ Движок вернул пустое аудио"),
        Err(e) => {
            logging::warn(format!("⚠️ Ошибка синтеза речи: {e:#}"));
            if can_cache {
                let _ = fs::remove_file(&cache_path);
            }
        }
    }
}

pub fn spawn_audio_player(
    events: EventTx,
    tts_shared: SharedTts,
    tts_failed: Arc<AtomicBool>,
    is_speaking: Arc<AtomicBool>,
    stop_audio_flag: Arc<AtomicBool>,
) -> Sender<AudioMessage> {
    let (tx, rx) = channel::<AudioMessage>();

    std::thread::spawn(move || {
        let output = match OutputPlayer::new() {
            Ok(o) => Some(o),
            Err(e) => {
                logging::error(format!("❌ Не удалось открыть выходной аудиопоток: {e}"));
                None
            }
        };

        'player: while let Ok(msg) = rx.recv() {
            match msg {
                AudioMessage::Stop => {
                    stop_audio_flag.store(true, Ordering::SeqCst);
                    while rx.try_recv().is_ok() {}
                    if let Some(o) = &output {
                        o.clear();
                    }
                    stop_audio_flag.store(false, Ordering::SeqCst);
                    is_speaking.store(false, Ordering::SeqCst);
                    let _ = events.send(JarvisEvent::AudioLevel {
                        level: 0.0,
                        source: "tts".into(),
                    });
                }

                AudioMessage::PlayWav(path) => {
                    if stop_audio_flag.load(Ordering::SeqCst) {
                        continue;
                    }
                    is_speaking.store(true, Ordering::SeqCst);
                    play_wav_with_level(&events, &output, &path, &stop_audio_flag);
                    is_speaking.store(false, Ordering::SeqCst);
                }

                AudioMessage::SynthesizeAndPlay(first) => {
                    if stop_audio_flag.load(Ordering::SeqCst) {
                        continue;
                    }
                    if first.trim().is_empty() {
                        continue;
                    }

                    let mut raws: Vec<String> = vec![first.trim().to_string()];
                    let mut deferred_wav: Option<String> = None;
                    while raws.iter().map(|t| t.chars().count()).sum::<usize>() < 350 {
                        match rx.try_recv() {
                            Ok(AudioMessage::SynthesizeAndPlay(more)) => {
                                if !more.trim().is_empty() {
                                    raws.push(more.trim().to_string());
                                }
                            }
                            Ok(AudioMessage::PlayWav(path)) => {
                                deferred_wav = Some(path);
                                break;
                            }
                            // Превью во время набора ответа теряется: ответ
                            // важнее, а вернуть сообщение в очередь неоткуда.
                            Ok(AudioMessage::PreviewVoice { .. }) => break,
                            Ok(AudioMessage::Stop) => {
                                stop_audio_flag.store(true, Ordering::SeqCst);
                                while rx.try_recv().is_ok() {}
                                if let Some(o) = &output {
                                    o.clear();
                                }
                                stop_audio_flag.store(false, Ordering::SeqCst);
                                is_speaking.store(false, Ordering::SeqCst);
                                let _ = events.send(JarvisEvent::AudioLevel {
                                    level: 0.0,
                                    source: "tts".into(),
                                });
                                continue 'player;
                            }
                            Err(_) => break,
                        }
                    }

                    let raw_text = raws
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            let needs_dot =
                                i + 1 < raws.len() && !s.ends_with(['.', '!', '?', ',', ';', ':']);
                            if needs_dot {
                                format!("{s}.")
                            } else {
                                s.clone()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ");

                    // Никакой произносительной нормализации: OmniVoice сам
                    // читает числа, даты, «45-й», латиницу и смешанный текст.
                    // Нормализатор снимает только Markdown-разметку, чтобы
                    // звёздочки и решётки не попадали в синтез.
                    let text = crate::tts_normalizer::normalize(&raw_text);

                    if text.is_empty() {
                        continue;
                    }

                    // Длинный текст режем на куски ≤180 симв: AR-генерация
                    // на 300+ кадрах деградирует — вторая половина превращается
                    // в кашу (ASR-сходство 0.4), ретраи бьются впустую, звук
                    // через 14 с. Короткий промпт = качественная генерация и
                    // быстрый первый звук; ретрай стоит только битому куску.
                    let chunks = split_speech(&text, 180);
                    let voice = current_voice();
                    let speed = current_speed();
                    let last = chunks.len().saturating_sub(1);
                    is_speaking.store(true, Ordering::SeqCst);
                    for (i, chunk) in chunks.iter().enumerate() {
                        if stop_audio_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        synthesize_chunk(
                            &events,
                            &output,
                            &tts_shared,
                            tts_failed.as_ref(),
                            &stop_audio_flag,
                            chunk,
                            &voice,
                            speed,
                            i == last,
                            i == last,
                        );
                    }
                    is_speaking.store(false, Ordering::SeqCst);

                    if let Some(p) = deferred_wav {
                        play_wav_with_level(&events, &output, &p, &stop_audio_flag);
                    }
                }

                AudioMessage::PreviewVoice { text, voice } => {
                    if stop_audio_flag.load(Ordering::SeqCst) {
                        continue;
                    }

                    let text = crate::tts_normalizer::normalize(text.trim());
                    if text.is_empty() {
                        continue;
                    }

                    let Some(engine) = wait_for_tts(
                        &tts_shared,
                        tts_failed.as_ref(),
                        Duration::from_secs(TTS_WAIT_TIMEOUT_SECS),
                    ) else {
                        logging::warn(format!("⚠️ TTS не готов. Превью не озвучено: \"{text}\""));
                        continue;
                    };
                    let Some(player) = &output else {
                        continue;
                    };

                    let device_rate = player.device_sample_rate();
                    let speed = current_speed();
                    is_speaking.store(true, Ordering::SeqCst);
                    match engine.speak_with(&voice, &text, speed) {
                        Ok(samples) if !samples.is_empty() => {
                            enqueue_playback(
                                &events,
                                player,
                                &stop_audio_flag,
                                device_rate,
                                samples,
                                speed,
                                &text,
                                engine.sample_rate(),
                                true,
                            );
                        }
                        Ok(_) => logging::warn("⚠️ Превью голоса вернуло пустое аудио"),
                        Err(e) => logging::warn(format!("⚠️ Ошибка превью голоса: {e:#}")),
                    }
                    is_speaking.store(false, Ordering::SeqCst);
                }
            }
        }
    });

    tx
}

pub fn wav_duration_secs(path: &Path) -> Option<f64> {
    let reader = WavReader::open(path).ok()?;
    let spec = reader.spec();
    Some(reader.duration() as f64 / spec.sample_rate as f64)
}

pub fn list_wav_samples(dir: &Path) -> Vec<(PathBuf, f64)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for e in entries.filter_map(|e| e.ok()) {
        let p = e.path();
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav"))
            && let Some(d) = wav_duration_secs(&p)
        {
            out.push((p, d));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn label_of_sample(file_name: &str) -> String {
    if let Some(start) = file_name.find('[')
        && let Some(end) = file_name[start..].find(']')
    {
        return file_name[start + 1..start + end].to_string();
    }
    "none".to_string()
}

pub type LabelBuffers = HashMap<String, Vec<u8>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_parsing() {
        assert_eq!(label_of_sample("[jarvis]_001.wav"), "jarvis");
        assert_eq!(label_of_sample("noise_002.wav"), "none");
        assert_eq!(label_of_sample("[none]_bg.wav"), "none");
    }

    #[test]
    fn peak_rms_finds_loudest_window() {
        let mut samples = vec![0.0f32; 4800];
        for s in samples.iter_mut().skip(2400) {
            *s = 0.5;
        }
        let p = peak_rms(&samples);
        assert!(p > 0.4 && p < 0.6, "peak_rms = {p}");
    }
}
#[cfg(test)]
mod split_tests {
    use super::*;

    #[test]
    fn short_text_is_one_piece() {
        let pieces = split_speech("Привет, сэр. Все системы в норме.", 180);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0], "Привет, сэр. Все системы в норме.");
    }

    #[test]
    fn long_text_split_by_sentences() {
        let text = "Сэр, все системы работают в штатном режиме. Курс установлен, скорость максимальная. Обнаружено входящее сообщение от полковника, содержащее семнадцать документов и три приложения. Рекомендую ознакомиться в ближайшее время. Также напомню, что в половине восьмого у вас встреча.";
        let pieces = split_speech(text, 180);
        assert!(pieces.len() >= 2, "{pieces:?}");
        for p in &pieces {
            assert!(
                p.chars().count() <= 180,
                "{} — {} симв",
                p,
                p.chars().count()
            );
            assert!(!p.starts_with(' '), "{p:?}");
        }
        // Все слова на месте: конкатенация совпадает с исходником по словам.
        let joined: Vec<&str> = pieces.iter().flat_map(|p| p.split_whitespace()).collect();
        let original: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(joined, original);
    }

    #[test]
    fn порядок_фраз_не_ломается() {
        // Короткое предложение перед длинным: накопленное выкладывается
        // ДО частей длинного, иначе «Привет» уезжало в конец ответа.
        let text = "Привет. Это очень длинное предложение, которое заведомо не помещается в ограничение и поэтому режется на части по словам и запятым, чтобы порядок фраз в ответе оставался правильным.";
        let pieces = split_speech(text, 90);
        let joined: Vec<&str> = pieces.iter().flat_map(|p| p.split_whitespace()).collect();
        let original: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(joined, original, "куски: {pieces:?}");
        assert!(pieces[0].starts_with("Привет."), "первый кусок: {:?}", pieces[0]);
    }

    #[test]
    fn very_long_sentence_cut_by_words() {
        let text = "Слово ".repeat(60).trim_end().to_string();
        let pieces = split_speech(&text, 100);
        assert!(pieces.len() >= 3, "{pieces:?}");
        for p in &pieces {
            assert!(p.chars().count() <= 100, "{}", p);
        }
        // Ни одно слово не разорвано.
        let joined: Vec<&str> = pieces.iter().flat_map(|p| p.split_whitespace()).collect();
        assert_eq!(joined.len(), 60);
    }
}

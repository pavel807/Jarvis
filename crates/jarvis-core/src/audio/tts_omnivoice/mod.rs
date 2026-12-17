//! TTS-движок OmniVoice 0.6B: библиотека audio.cpp, линкованная в процесс.
//!
//! Никакого внешнего CLI: prebuilt-библиотека (`libaudiocpp`) прилинкована
//! на этапе сборки (см. build.rs) и едет рядом с бинарником. Модель —
//! один GGUF с зашитым пакетным спеком (или каталог пакета k2-fsa),
//! скачивается тем же флоу, что остальные веса (`model_fetch`).
//!
//! Голос — voice-ref WAV (моно, 5–30 с): `voices/<имя>.wav` плюс
//! `voices/<имя>.txt` с транскриптом — OmniVoice требует текст референса
//! при клонировании. Дефолтный голос «jarvis» создаётся один раз voice
//! design'ом (`instruct`), транскрипт известен заранее.

#[cfg(audiocpp_linked)]
pub mod ffi;

use crate::audio::tts_engine::SpeechEngine;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Частота дискретизации OmniVoice: 24 кГц моно.
pub const SAMPLE_RATE: u32 = 24_000;

/// Описание дефолтного голоса «jarvis» для voice design. Словарь жестко
/// ограничен моделью (src/models/omnivoice/prompt_builder.cpp): пол,
/// возрастная группа и класс высоты тона — по одному элементу из набора.
pub const DEFAULT_VOICE_INSTRUCT: &str = "male, middle-aged, moderate pitch";

/// Текст, которым создаётся voice-ref дефолтного голоса; он же —
/// его транскрипт (reference_text при клонировании).
pub const DEFAULT_VOICE_SEED_TEXT: &str =
    "Привет. Это голосовой ассистент Джарвис. Я слушаю вас и готов помочь.";

#[cfg(audiocpp_linked)]
mod engine {
    use super::*;
    use crate::voice::model_fetch;
    use std::sync::Mutex;

    pub struct OmnivoiceEngine {
        /// Модель + сессия TTS. Доступ из одного потока за раз (трейт
        /// вызывается плеером и утилитами wake — отдельными экземплярами).
        core: Mutex<ffi::AudioCppModel>,
        voices_dir: PathBuf,
        default_voice: String,
        /// Voice-ref в памяти: файл читать на каждый выпуск не нужно —
        /// WAV голоса весит ~400 КБ, а синтез идёт по фразам и десятки
        /// раз за ответ.
        ref_cache: Mutex<std::collections::HashMap<PathBuf, std::sync::Arc<Vec<f32>>>>,
    }

    impl OmnivoiceEngine {
        /// Поднять движок: модель должна быть на месте (скачать —
        /// `model_fetch::ensure_omnivoice`), библиотека линкована сборкой.
        pub fn load(voice: &str) -> Result<Self> {
            Self::load_local(voice)
        }

        /// Поднять движок, предварительно скачав модель, если её нет.
        ///
        /// Явный путь «скачать и поднять»: приложение стартует без
        /// скачивания (что качать — решает пользователь), а утилиты и CLI,
        /// где модели нужны заведомо, могут позвать этот вариант.
        pub fn load_or_download(voice: &str) -> Result<Self> {
            model_fetch::ensure_omnivoice().context("Не удалось скачать модель OmniVoice")?;
            Self::load_local(voice)
        }

        /// Поднять движок из уже скачанной модели: файла нет — понятная
        /// ошибка с указанием, где его взять.
        fn load_local(voice: &str) -> Result<Self> {
            // Логи библиотеки (Metal-компиляция ядер) — в нашу консоль.
            crate::asr::audiocpp_log::install();
            let model_path = model_fetch::omnivoice_model_path().context(
                "Модель OmniVoice не скачана: открой Настройки → Модели и нажми «Скачать»",
            )?;
            let voices_dir = model_fetch::omnivoice_voices_dir();
            std::fs::create_dir_all(&voices_dir)
                .with_context(|| format!("не создать {}", voices_dir.display()))?;

            let core = ffi::AudioCppModel::load(
                &model_path.to_string_lossy(),
                &audio_backend_name(),
                worker_threads(),
            )
            .context("Не поднять audio.cpp (OmniVoice)")?;

            let engine = Self {
                core: Mutex::new(core),
                voices_dir,
                default_voice: voice.to_string(),
                ref_cache: Mutex::new(std::collections::HashMap::new()),
            };
            // Дефолтный голос нужен сразу: без voice-ref OmniVoice говорит
            // случайным голосом. Создаётся один раз и живёт на диске.
            engine
                .ensure_voice_ref(&engine.default_voice)
                .context("Не создать voice-ref дефолтного голоса")?;
            Ok(engine)
        }

        /// Voice-ref голоса в памяти (кэш по пути файла).
        fn voice_ref_samples(&self, path: &Path) -> Result<std::sync::Arc<Vec<f32>>> {
            let mut cache = self.ref_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(samples) = cache.get(path) {
                return Ok(std::sync::Arc::clone(samples));
            }
            let samples = std::sync::Arc::new(read_voice_ref(path)?);
            cache.insert(path.to_path_buf(), std::sync::Arc::clone(&samples));
            Ok(samples)
        }

        /// Прогрев движка: короткая фраза синтезируется сразу после
        /// загрузки, чтобы первый боевой ответ не платил за компиляцию
        /// пайплайнов Metal и первые аллокации.
        pub fn warm_up_engine(&self) {
            let (ref_path, transcript) = match self.ensure_voice_ref(&self.default_voice) {
                Ok(v) => v,
                Err(e) => {
                    crate::net::logging::warn(format!("⚠️ Прогрев голоса не удался: {e:#}"));
                    return;
                }
            };
            let Ok(samples) = self.voice_ref_samples(&ref_path) else {
                return;
            };
            let core = self.core.lock().unwrap_or_else(|e| e.into_inner());
            let _ = core.synthesize(&ffi::SynthRequest {
                text: "Готов.",
                voice: Some((&samples, SAMPLE_RATE as i32)),
                reference_text: transcript.as_deref(),
                steps: steps_opt(),
                ..Default::default()
            });
        }

        /// Voice-ref голоса: путь к WAV + транскрипт (reference_text).
        ///
        /// Если голоса нет — откатываемся на дефолтный (и создаём его при
        /// первом обращении). Голос без транскрипта клонированию не поддаётся
        /// — OmniVoice требует reference_text — поэтому и к нему откат.
        fn voice_ref(&self, voice: &str) -> (PathBuf, Option<String>) {
            let safe = voice
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            let wav = if safe {
                Some(self.voices_dir.join(format!("{voice}.wav")))
            } else {
                None
            };
            if let Some(p) = &wav
                && p.exists()
            {
                let transcript =
                    std::fs::read_to_string(self.voices_dir.join(format!("{voice}.txt")))
                        .ok()
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty());
                if transcript.is_some() {
                    return (p.clone(), transcript);
                }
                // Голос есть, транскрипта нет: клонирование упадёт —
                // честно откатываемся на дефолтный с логом.
                crate::net::logging::warn(format!(
                    "⚠️ Голос «{voice}» без транскрипта — использую голос «{}»",
                    self.default_voice
                ));
            }
            let fallback = self.voices_dir.join(format!("{}.wav", self.default_voice));
            let transcript = std::fs::read_to_string(
                self.voices_dir.join(format!("{}.txt", self.default_voice)),
            )
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
            (fallback, transcript)
        }

        /// Голоса нет на диске — создаём voice design'ом по instruct.
        fn design_voice(&self, voice: &str) -> Result<()> {
            let out = self.voices_dir.join(format!("{voice}.wav"));
            let core = self.core.lock().unwrap_or_else(|e| e.into_inner());
            let samples = core
                .synthesize(&ffi::SynthRequest {
                    text: DEFAULT_VOICE_SEED_TEXT,
                    instruct: Some(DEFAULT_VOICE_INSTRUCT),
                    ..Default::default()
                })
                .context("voice design не удался")?;
            drop(core);
            write_voice_wav(&out, &samples)?;
            std::fs::write(
                self.voices_dir.join(format!("{voice}.txt")),
                DEFAULT_VOICE_SEED_TEXT,
            )
            .with_context(|| format!("не записать транскрипт голоса «{voice}»"))?;
            Ok(())
        }

        /// Voice-ref голоса с гарантией существования (дефолтный создаётся).
        fn ensure_voice_ref(&self, voice: &str) -> Result<(PathBuf, Option<String>)> {
            let (path, transcript) = self.voice_ref(voice);
            if transcript.is_some() {
                return Ok((path, transcript));
            }
            if voice == self.default_voice {
                // Дефолтный голос без транскрипта (старый файл или битый) —
                // пересоздаём: дизайн даёт и аудио, и точный текст.
                self.design_voice(voice)?;
                return Ok((path, Some(DEFAULT_VOICE_SEED_TEXT.to_string())));
            }
            Ok((path, transcript))
        }
    }

    impl SpeechEngine for OmnivoiceEngine {
        fn sample_rate(&self) -> u32 {
            SAMPLE_RATE
        }

        fn engine_name(&self) -> &'static str {
            "omnivoice"
        }

        fn speak(&self, text: &str, speed: f32) -> Result<Vec<f32>> {
            let (ref_path, transcript) = self.ensure_voice_ref(&self.default_voice)?;
            let ref_samples = self.voice_ref_samples(&ref_path)?;
            let core = self.core.lock().unwrap_or_else(|e| e.into_inner());
            core.synthesize(&ffi::SynthRequest {
                text,
                voice: Some((&ref_samples, SAMPLE_RATE as i32)),
                reference_text: transcript.as_deref(),
                steps: steps_opt(),
                speed: speed_opt(speed),
                ..Default::default()
            })
        }

        fn speak_with(&self, voice: &str, text: &str, speed: f32) -> Result<Vec<f32>> {
            let (ref_path, transcript) = self.ensure_voice_ref(voice)?;
            let ref_samples = self.voice_ref_samples(&ref_path)?;
            let core = self.core.lock().unwrap_or_else(|e| e.into_inner());
            core.synthesize(&ffi::SynthRequest {
                text,
                voice: Some((&ref_samples, SAMPLE_RATE as i32)),
                reference_text: transcript.as_deref(),
                steps: steps_opt(),
                speed: speed_opt(speed),
                ..Default::default()
            })
        }

        fn set_steps(&self, steps: Option<u32>) {
            crate::audio::tts_state::set_inference_steps(steps.unwrap_or(0));
        }

        fn warm_up(&self) {
            self.warm_up_engine();
        }

        /// Потоковая озвучка: audio.cpp сам режет текст на куски и отдаёт
        /// их по мере генерации, а мы сразу отправляем каждый кусок в плеер.
        ///
        /// Сессия всегда создана в режиме `streaming`; здесь задаём размер
        /// куска (4 с аудио), чтобы речь начиналась, не дожидаясь всей
        /// фразы. Первый кусок звучит через ~1–2 с, остальные доигрывают,
        /// пока предыдущие уже в колонках.
        fn speak_streaming(
            &self,
            text: &str,
            speed: f32,
            cancel: &AtomicBool,
            emit: &mut dyn FnMut(Vec<f32>, bool),
        ) -> Result<()> {
            if cancel.load(Ordering::SeqCst) {
                return Ok(());
            }
            let (ref_path, transcript) = self.ensure_voice_ref(&self.default_voice)?;
            let ref_samples = self.voice_ref_samples(&ref_path)?;
            let core = self.core.lock().unwrap_or_else(|e| e.into_inner());
            core.synthesize_streaming(
                &ffi::SynthRequest {
                    text,
                    voice: Some((&ref_samples, SAMPLE_RATE as i32)),
                    reference_text: transcript.as_deref(),
                    steps: steps_opt(),
                    speed: speed_opt(speed),
                    chunk_seconds: Some(4.0),
                    ..Default::default()
                },
                cancel,
                emit,
            )
        }
    }
}

#[cfg(audiocpp_linked)]
pub use engine::OmnivoiceEngine;

#[cfg(not(audiocpp_linked))]
mod stub {
    use super::*;

    /// Заглушка: сборка без библиотеки audio.cpp (нет готового ассета для
    /// платформы и не задан AUDIOCPP_LIB_DIR). Синтез недоступен, движок
    /// честно сообщает об этом, остальное приложение работает.
    pub struct OmnivoiceEngine;

    impl OmnivoiceEngine {
        pub fn load(_voice: &str) -> Result<Self> {
            bail!(
                "Библиотека audio.cpp не влинкована в эту сборку. \
                 Задай AUDIOCPP_LIB_DIR при сборке (см. tools/audiocpp/build_audiocpp.sh)"
            )
        }
    }

    impl SpeechEngine for OmnivoiceEngine {
        fn sample_rate(&self) -> u32 {
            SAMPLE_RATE
        }

        fn engine_name(&self) -> &'static str {
            "omnivoice"
        }

        fn speak(&self, _text: &str, _speed: f32) -> Result<Vec<f32>> {
            bail!("Библиотека audio.cpp не влинкована — синтез недоступен")
        }

        fn speak_with(&self, _voice: &str, _text: &str, _speed: f32) -> Result<Vec<f32>> {
            bail!("Библиотека audio.cpp не влинкована — синтез недоступен")
        }
    }
}

#[cfg(not(audiocpp_linked))]
pub use stub::OmnivoiceEngine;

/// Шаги диффузии из глобальной настройки (None — умолчание модели).
fn steps_opt() -> Option<u32> {
    match crate::audio::tts_state::current_inference_steps() {
        0 => None,
        n => Some(n),
    }
}

/// Скорость речи для audio.cpp: при 1.0 опцию не передаём (модель сама
/// оценивает длительность по тексту), иначе — множитель.
fn speed_opt(speed: f32) -> Option<f32> {
    if (speed - 1.0).abs() < 0.01 {
        None
    } else {
        Some(speed)
    }
}

/// Имя бэкенда для audio.cpp: имя сборки библиотеки совпадает с платформой
/// (macOS — Metal, Windows/Linux — CPU-сборка).
#[cfg(audiocpp_linked)]
fn audio_backend_name() -> String {
    match std::env::consts::OS {
        "macos" => "metal".into(),
        _ => "cpu".into(),
    }
}

/// Потоки генерации: половина ядер — модель 0.6B не масштабируется
/// линейно, а потоков много не оставляем системе.
#[cfg(audiocpp_linked)]
fn worker_threads() -> i32 {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (cores.max(2) / 2).max(1) as i32
}

/// Прочитать voice-ref WAV: моно f32 на родной частоте файла
/// (частоту передаём в set_voice_audio — библиотека сама решит).
#[cfg(audiocpp_linked)]
fn read_voice_ref(path: &Path) -> Result<Vec<f32>> {
    let mut reader = crate::audio::tts_state::read_wav_file(path)
        .with_context(|| format!("Не открыть voice-ref {}", path.display()))?;
    let spec = reader.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(|s| s.ok()).collect(),
        hound::SampleFormat::Int => reader
            .samples::<i32>()
            .filter_map(|s| s.ok())
            .map(|s| s as f32 / 32768.0)
            .collect(),
    };
    if raw.is_empty() {
        bail!("Voice-ref {} пуст", path.display());
    }
    Ok(if spec.channels > 1 {
        raw.chunks(spec.channels as usize)
            .map(|c| c.iter().sum::<f32>() / spec.channels as f32)
            .collect()
    } else {
        raw
    })
}

/// Записать voice-ref WAV (моно i16 на 24 кГц).
fn write_voice_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .with_context(|| format!("не создать {}", path.display()))?;
    for s in samples {
        writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

/// Записать voice-ref WAV извне (клонирование голоса из записи).
pub fn write_voice_ref(name: &str, samples: &[f32]) -> Result<PathBuf> {
    let dir = crate::voice::model_fetch::omnivoice_voices_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{name}.wav"));
    write_voice_wav(&path, samples)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn имя_голоса_валидация() {
        let ok = "jarvis_2"
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        let bad = "../etc/passwd"
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        assert!(ok);
        assert!(!bad);
    }

    #[test]
    fn константы_движка() {
        assert_eq!(SAMPLE_RATE, 24_000);
        assert_eq!(DEFAULT_VOICE_INSTRUCT, "male, middle-aged, moderate pitch");
        assert!(DEFAULT_VOICE_SEED_TEXT.contains("Джарвис"));
    }
}

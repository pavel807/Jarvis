//! FFI-привязки к C API audio.cpp (`include/audiocpp.h`, ABI 0.x).
//!
//! Поверхность — ровно то, что нужно TTS-движку: реестр → модель → сессия →
//! запрос → результат → аудио. Всё остальное (стриминг, стили, артефакты,
//! интроспекция опций) остаётся за кадром.
//!
//! Договорённости ABI (из доков): каждый вызов возвращает `audiocpp_status`;
//! детали последней ошибки на этом потоке — `audiocpp_last_error()`; хендлы
//! держат родителей живыми, поэтому порядок освобождения свободный;returned
//! указатели заимствованы до освобождения владельца.

use anyhow::{Result, bail};
use std::os::raw::{c_float, c_int};

// Объявления C API и помощники — в общем модуле crate::audiocpp_ffi
// (его использует и ASR GigaAM-v4).
use crate::audiocpp_ffi::*;

/// Запрос на синтез: текст, голос и параметры генерации.
///
/// `voice` — voice-ref (сэмплы + частота) для клонирования, `instruct` —
/// voice design без референса, `reference_text` — транскрипт референса
/// (OmniVoice требует его при клонировании). `steps` — шаги диффузии
/// (по умолчанию у модели 32; меньше — быстрее и грубее), `speed` —
/// множитель скорости речи.
#[derive(Default)]
pub struct SynthRequest<'a> {
    pub text: &'a str,
    pub voice: Option<(&'a [f32], i32)>,
    pub reference_text: Option<&'a str>,
    pub instruct: Option<&'a str>,
    pub seed: Option<u32>,
    pub steps: Option<u32>,
    pub speed: Option<f32>,
}

/// Загруженная модель OmniVoice: реестр + модель + готовая сессия TTS.
///
/// Хендлы не потокобезопасны по отдельности; движок держит их за `Mutex`
/// и вызывает из потока плеера. Отдельные хендлы могут жить параллельно —
/// wake-утилиты создают собственные экземпляры движка.
pub struct AudioCppModel {
    registry: *mut Registry,
    model: *mut Model,
    session: *mut Session,
}

// Хендлы C-библиотеки не хранят Rust-данных; доступ сериализуем снаружи.
unsafe impl Send for AudioCppModel {}
unsafe impl Sync for AudioCppModel {}

impl AudioCppModel {
    /// Загрузить модель и поднять offline-сессию TTS.
    ///
    /// `model_path` — файл GGUF с зашитым спеком или каталог пакета
    /// (config.json + веса). `backend` — имя бэкенда ("cpu"/"metal"/…),
    /// `threads` — рабочие потоки генерации.
    pub fn load(model_path: &str, backend: &str, threads: c_int) -> Result<Self> {
        // Мажорная часть ABI должна совпасть: минорные обновления
        // совместимы, мажорные ломают раскладку вызовов.
        const EXPECTED_MAJOR: u32 = 0;
        let abi = unsafe { audiocpp_abi_version() };
        if (abi >> 16) != EXPECTED_MAJOR {
            bail!(
                "audio.cpp ABI {}.{}.{} несовместим с ожидаемым мажором {EXPECTED_MAJOR}",
                abi >> 16,
                (abi >> 8) & 0xff,
                abi & 0xff
            );
        }
        let path = CStrPtr::new(model_path);
        let family = CStrPtr::new("omnivoice");
        let config = ModelConfig {
            family_hint: family.as_ptr(),
            config_id: std::ptr::null(),
            weight_id: std::ptr::null(),
            model_spec_override: std::ptr::null(),
        };
        let backend_c = CStrPtr::new(backend);
        let backend_cfg = BackendConfig {
            backend: backend_c.as_ptr(),
            device: 0,
            threads,
        };
        let task = CStrPtr::new("tts");
        let mode = CStrPtr::new("offline");

        unsafe {
            let mut registry: *mut Registry = std::ptr::null_mut();
            check(
                audiocpp_registry_create(std::ptr::null(), &mut registry),
                "audiocpp_registry_create",
            )?;
            let mut model: *mut Model = std::ptr::null_mut();
            if let Err(e) = check(
                audiocpp_model_load(
                    registry,
                    path.as_ptr(),
                    &config,
                    std::ptr::null(),
                    &mut model,
                ),
                "audiocpp_model_load",
            ) {
                audiocpp_registry_free(registry);
                return Err(e.context("не загрузить модель OmniVoice"));
            }
            let mut session: *mut Session = std::ptr::null_mut();
            if let Err(e) = check(
                audiocpp_session_create(
                    model,
                    task.as_ptr(),
                    mode.as_ptr(),
                    &backend_cfg,
                    std::ptr::null(),
                    &mut session,
                ),
                "audiocpp_session_create",
            ) {
                audiocpp_model_free(model);
                audiocpp_registry_free(registry);
                return Err(e.context("не поднять сессию TTS"));
            }
            Ok(Self {
                registry,
                model,
                session,
            })
        }
    }

    /// Синтез по запросу → f32 (моно, частота модели 24 кГц).
    ///
    /// Запрос вынесен в структуру, потому что у синтеза появились параметры
    /// скорости/шагов диффузии: набор позиционных аргументов стал
    /// непрозрачным (шесть опций подряд — легко перепутать местами).
    pub fn synthesize(&self, req: &SynthRequest) -> Result<Vec<f32>> {
        unsafe {
            let request = audiocpp_request_create();
            if request.is_null() {
                bail!("audiocpp_request_create вернул null");
            }
            let guard = RequestGuard(request);
            let text_c = CStrPtr::new(req.text);
            check(
                audiocpp_request_set_text(guard.0, text_c.as_ptr(), std::ptr::null()),
                "audiocpp_request_set_text",
            )?;
            if let Some((samples, rate)) = req.voice {
                check(
                    audiocpp_request_set_voice_audio(
                        guard.0,
                        samples.as_ptr(),
                        samples.len(),
                        rate,
                        1,
                    ),
                    "audiocpp_request_set_voice_audio",
                )?;
                if let Some(rt) = req.reference_text {
                    let rt_c = CStrPtr::new(rt);
                    check(
                        audiocpp_request_set_option(
                            guard.0,
                            CStrPtr::new("reference_text").as_ptr(),
                            rt_c.as_ptr(),
                        ),
                        "audiocpp_request_set_option(reference_text)",
                    )?;
                }
            }
            if let Some(instruct) = req.instruct {
                let i_c = CStrPtr::new(instruct);
                check(
                    audiocpp_request_set_option(
                        guard.0,
                        CStrPtr::new("instruct").as_ptr(),
                        i_c.as_ptr(),
                    ),
                    "audiocpp_request_set_option(instruct)",
                )?;
            }
            if let Some(seed) = req.seed {
                let s_c = CStrPtr::new(&seed.to_string());
                check(
                    audiocpp_request_set_option(
                        guard.0,
                        CStrPtr::new("seed").as_ptr(),
                        s_c.as_ptr(),
                    ),
                    "audiocpp_request_set_option(seed)",
                )?;
            }
            if let Some(steps) = req.steps {
                let s_c = CStrPtr::new(&steps.to_string());
                check(
                    audiocpp_request_set_option(
                        guard.0,
                        CStrPtr::new("num_inference_steps").as_ptr(),
                        s_c.as_ptr(),
                    ),
                    "audiocpp_request_set_option(num_inference_steps)",
                )?;
            }
            if let Some(speed) = req.speed {
                let s_c = CStrPtr::new(&speed.to_string());
                check(
                    audiocpp_request_set_option(
                        guard.0,
                        CStrPtr::new("speed").as_ptr(),
                        s_c.as_ptr(),
                    ),
                    "audiocpp_request_set_option(speed)",
                )?;
            }

            let mut result: *mut AbiResult = std::ptr::null_mut();
            check(
                audiocpp_session_run(self.session, guard.0, &mut result),
                "audiocpp_session_run",
            )?;
            let result_guard = ResultGuard(result);

            let mut samples: *const c_float = std::ptr::null();
            let mut frames: usize = 0;
            let mut rate: c_int = 0;
            let mut channels: c_int = 0;
            check(
                audiocpp_result_audio(
                    result_guard.0,
                    &mut samples,
                    &mut frames,
                    &mut rate,
                    &mut channels,
                ),
                "audiocpp_result_audio",
            )?;
            if samples.is_null() || frames == 0 {
                bail!("Движок вернул пустое аудио");
            }
            let mono = if channels > 1 {
                let chunk = channels as usize;
                (0..frames)
                    .map(|f| {
                        let start = f * chunk;
                        let end = start + chunk;
                        let slice =
                            std::slice::from_raw_parts(samples.add(start), chunk.min(end - start));
                        slice.iter().sum::<f32>() / chunk as f32
                    })
                    .collect::<Vec<f32>>()
            } else {
                std::slice::from_raw_parts(samples, frames).to_vec()
            };
            Ok(mono)
        }
    }
}

struct RequestGuard(*mut Request);
impl Drop for RequestGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { audiocpp_request_free(self.0) };
        }
    }
}

struct ResultGuard(*mut AbiResult);
impl Drop for ResultGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { audiocpp_result_free(self.0) };
        }
    }
}

impl Drop for AudioCppModel {
    fn drop(&mut self) {
        unsafe {
            if !self.session.is_null() {
                audiocpp_session_free(self.session);
            }
            if !self.model.is_null() {
                audiocpp_model_free(self.model);
            }
            if !self.registry.is_null() {
                audiocpp_registry_free(self.registry);
            }
        }
    }
}

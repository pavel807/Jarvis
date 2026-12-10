//! GigaAM-v4 через audio.cpp: офлайн-сессия ASR, обе головы в одном GGUF.
//!
//! Схема audio.cpp: реестр → модель → сессия → запрос → результат.
//! У GigaAM-v4 две RNN-T-головы (raw — дословный текст, e2e — с
//! пунктуацией), они выбираются опцией сессии gigaam_asr.head, поэтому
//! поднимаются ДВЕ сессии на одну модель.

use std::path::Path;

/// Частота, на которой ждёт вход модель (препроцессор GigaAM: 16 кГц).
pub const SAMPLE_RATE: i32 = 16_000;

/// Допустимые контексты стриминга GigaAM-v4, мс.
///
/// Столько будущего аудио модель ждёт перед разбором чанка: 160 мс —
/// текст отстаёт меньше, но точность ниже; 640 мс — как в апстриме.
/// Значения задаёт сам чекпойнт (блок streaming.contexts в конфиге).
pub const FUTURE_CONTEXTS_MS: &[u32] = &[160, 320, 640];

/// Голова GigaAM-v4: какую из двух RNN-T-голов читать.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Head {
    /// Дословный нижний регистр без пунктуации — только для диагностики
    /// и сравнения голов.
    Raw,
    /// Форматированный текст с пунктуацией и регистром — рабочая голова,
    /// используется везде.
    E2e,
}

impl Head {
    /// Имя головы для опции сессии gigaam_asr.head.
    pub fn name(self) -> &'static str {
        match self {
            Head::Raw => "raw",
            Head::E2e => "e2e",
        }
    }
}

#[cfg(audiocpp_linked)]
mod imp {
    use super::{Head, SAMPLE_RATE};
    use crate::audiocpp_ffi::{
        AbiResult, BackendConfig, CStrPtr, Model, ModelConfig, Options, Registry, Request, Session,
        check, check_abi,
    };
    use anyhow::{Context, Result, bail};
    use std::ffi::CStr;
    use std::os::raw::c_float;
    use std::path::Path;

    /// Загруженная модель GigaAM-v4 с двумя сессиями (raw/e2e).
    ///
    /// Хендлы C-библиотеки не хранят Rust-данных; доступ сериализуем
    /// снаружи (в движке это Mutex<Stt>).
    pub struct GigaAmAsr {
        registry: *mut Registry,
        model: *mut Model,
        raw: *mut Session,
        e2e: *mut Session,
        /// Бэкенд и потоки — нужны, чтобы поднять сессию стриминга позже:
        /// у неё свой future_context_ms, поэтому в load она не создаётся.
        backend: String,
        threads: i32,
    }

    // Хендлы C-библиотеки безопасны для перемещения между потоками.
    // SAFETY: Send — структура хранит только хендлы C-библиотеки, Rust-данных
    // в ней нет: перемещение между потоками допустимо.
    unsafe impl Send for GigaAmAsr {}
    // SAFETY: Sync — доступ к хендлам сериализуется владельцем (в движке это
    // Mutex<Stt>): одновременных вызовов audio.cpp по одним и тем же сессиям
    // не бывает.
    unsafe impl Sync for GigaAmAsr {}

    impl GigaAmAsr {
        /// Поднять модель: gguf — файл пакета GigaAM-v4 (одна модель с
        /// обеими головами), backend — "cpu"/"metal", threads — потоки.
        pub fn load(gguf: &Path, backend: &str, threads: i32) -> Result<Self> {
            check_abi().context("audio.cpp: несовместимый ABI")?;
            // Логи библиотеки (Metal-компиляция ядер) — в нашу консоль.
            crate::audiocpp_log::install();
            let path = CStrPtr::new(&gguf.to_string_lossy());
            let family = CStrPtr::new("gigaam_asr");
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
            let task = CStrPtr::new("asr");
            let mode = CStrPtr::new("offline");

            // SAFETY: вызовы — audio.cpp с нулевыми out-указателями; при ошибке хендлы
            // освобождаются вручную, и указатели после free не используются.
            unsafe {
                let mut registry: *mut Registry = std::ptr::null_mut();
                check(
                    crate::audiocpp_ffi::audiocpp_registry_create(std::ptr::null(), &mut registry),
                    "audiocpp_registry_create",
                )?;
                let mut model: *mut Model = std::ptr::null_mut();
                if let Err(e) = check(
                    crate::audiocpp_ffi::audiocpp_model_load(
                        registry,
                        path.as_ptr(),
                        &config,
                        std::ptr::null(),
                        &mut model,
                    ),
                    "audiocpp_model_load",
                ) {
                    crate::audiocpp_ffi::audiocpp_registry_free(registry);
                    return Err(e.context("не загрузить модель GigaAM-v4 (audio.cpp)"));
                }
                let mut raw: *mut Session = std::ptr::null_mut();
                let mut e2e: *mut Session = std::ptr::null_mut();
                for (head, slot) in [(Head::Raw, &mut raw), (Head::E2e, &mut e2e)] {
                    let options = OptionsGuard::new();
                    if let Err(e) = options.set("gigaam_asr.head", head.name()) {
                        crate::audiocpp_ffi::audiocpp_model_free(model);
                        crate::audiocpp_ffi::audiocpp_registry_free(registry);
                        return Err(e.context("не задать опцию сессии gigaam_asr.head"));
                    }
                    let mut session: *mut Session = std::ptr::null_mut();
                    let res = check(
                        crate::audiocpp_ffi::audiocpp_session_create(
                            model,
                            task.as_ptr(),
                            mode.as_ptr(),
                            &backend_cfg,
                            options.0 as *const std::os::raw::c_void,
                            &mut session,
                        ),
                        "audiocpp_session_create",
                    );
                    if let Err(e) = res {
                        crate::audiocpp_ffi::audiocpp_model_free(model);
                        crate::audiocpp_ffi::audiocpp_registry_free(registry);
                        return Err(e.context("не поднять сессию ASR GigaAM-v4"));
                    }
                    *slot = session;
                }
                Ok(Self {
                    registry,
                    model,
                    raw,
                    e2e,
                    backend: backend.to_string(),
                    threads,
                })
            }
        }

        /// Распознать буфер 16 кГц mono указанной головой.
        pub fn transcribe(&self, samples: &[f32], head: Head) -> Result<String> {
            let session = match head {
                Head::Raw => self.raw,
                Head::E2e => self.e2e,
            };
            if samples.is_empty() {
                return Ok(String::new());
            }
            // SAFETY: хендл запроса создан библиотекой и живёт до audiocpp_request_free;
            // аудио передаётся срезом Rust — указатель валиден на время вызова.
            unsafe {
                let request = crate::audiocpp_ffi::audiocpp_request_create();
                if request.is_null() {
                    bail!("audiocpp_request_create вернул null");
                }
                let guard = RequestGuard(request);
                check(
                    crate::audiocpp_ffi::audiocpp_request_set_audio(
                        guard.0,
                        samples.as_ptr() as *const c_float,
                        samples.len(),
                        SAMPLE_RATE,
                        1,
                    ),
                    "audiocpp_request_set_audio",
                )?;
                let mut result: *mut AbiResult = std::ptr::null_mut();
                check(
                    crate::audiocpp_ffi::audiocpp_session_run(session, guard.0, &mut result),
                    "audiocpp_session_run",
                )?;
                let result_guard = ResultGuard(result);
                let mut text: *const std::os::raw::c_char = std::ptr::null();
                let mut language: *const std::os::raw::c_char = std::ptr::null();
                check(
                    crate::audiocpp_ffi::audiocpp_result_text(
                        result_guard.0,
                        &mut text,
                        &mut language,
                    ),
                    "audiocpp_result_text",
                )?;
                if text.is_null() {
                    return Ok(String::new());
                }
                Ok(CStr::from_ptr(text).to_string_lossy().into_owned())
            }
        }

        /// Распознать буфер потоково: аудио подаётся чанками, модель
        /// декодирует чанк, как только его аудио дошло.
        ///
        /// Отличие от офлайна: текст появляется по ходу речи, а не в конце.
        /// За счёт этого фраза не ждёт, пока договорит, а конец реплики
        /// стоит того, что контекст урезан до future_context_ms плюс
        /// история внимания.
        ///
        /// `future_context_ms` — сколько будущего аудио ждёт модель перед
        /// разбором чанка: 160, 320 или 640 мс (как в апстриме). Меньше —
        /// отклик быстрее, точность ниже.
        pub fn transcribe_streaming(
            &self,
            samples: &[f32],
            future_context_ms: u32,
        ) -> Result<String> {
            if samples.is_empty() {
                return Ok(String::new());
            }
            if !super::FUTURE_CONTEXTS_MS.contains(&future_context_ms) {
                bail!(
                    "неизвестный контекст стриминга {future_context_ms} мс: доступно {:?}",
                    super::FUTURE_CONTEXTS_MS
                );
            }

            let backend_c = CStrPtr::new(&self.backend);
            let backend_cfg = BackendConfig {
                backend: backend_c.as_ptr(),
                device: 0,
                threads: self.threads,
            };
            let task = CStrPtr::new("asr");
            let mode = CStrPtr::new("streaming");

            // Сессия стриминга — отдельная от офлайн-голов: у неё свой
            // future_context_ms, и поднимается она под конкретный запрос.
            // Создаём здесь, а не в load: старый spec модели без стриминга
            // не должен ломать обычное распознавание.
            let session = unsafe {
                let options = OptionsGuard::new();
                options.set(
                    "gigaam_asr.future_context_ms",
                    &future_context_ms.to_string(),
                )?;
                let mut session: *mut Session = std::ptr::null_mut();
                check(
                    crate::audiocpp_ffi::audiocpp_session_create(
                        self.model,
                        task.as_ptr(),
                        mode.as_ptr(),
                        &backend_cfg,
                        options.0 as *const std::os::raw::c_void,
                        &mut session,
                    ),
                    "audiocpp_session_create (streaming)",
                )?;
                session
            };
            let session_guard = SessionGuard(session);

            // Политика потока: библиотека сама скажет, чанки какой длины
            // она хочет. Для GigaAM — 20 мс; размер пакета на результат не
            // влияет, но соблюдать просьбу дешевле.
            let mut preferred: i64 = 0;
            unsafe {
                let _ = crate::audiocpp_ffi::audiocpp_stream_policy(
                    session_guard.0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut preferred,
                    std::ptr::null_mut(),
                );
            }
            let chunk = if preferred > 0 {
                preferred as usize
            } else {
                (SAMPLE_RATE as usize / 50).max(1)
            };

            // Запрос: пустой аудио — только опции. Метки слов не нужны,
            // но текст приходит из финального события.
            let request = unsafe { crate::audiocpp_ffi::audiocpp_request_create() };
            if request.is_null() {
                bail!("audiocpp_request_create вернул null");
            }
            let request_guard = RequestGuard(request);
            unsafe {
                check(
                    crate::audiocpp_ffi::audiocpp_stream_start(session_guard.0, request_guard.0),
                    "audiocpp_stream_start",
                )?;
            }

            // Подаём аудио чанками. start_sample — смещение в сэмплах от
            // начала потока: по нему библиотека считает временные метки.
            let mut text = String::new();
            let mut offset = 0usize;
            let mut start_sample = 0i64;
            while offset < samples.len() {
                let end = (offset + chunk).min(samples.len());
                let slice = &samples[offset..end];
                let mut event: *mut crate::audiocpp_ffi::Event = std::ptr::null_mut();
                unsafe {
                    check(
                        crate::audiocpp_ffi::audiocpp_stream_push(
                            session_guard.0,
                            slice.as_ptr(),
                            slice.len(),
                            SAMPLE_RATE,
                            1,
                            start_sample,
                            &mut event,
                        ),
                        "audiocpp_stream_push",
                    )?;
                }
                start_sample += slice.len() as i64;
                offset = end;
                if !event.is_null() {
                    let event_guard = EventGuard(event);
                    if let Some(part) = event_text(event_guard.0) {
                        text.push_str(&part);
                    }
                }
            }

            // Финальный результат надёжнее собранных частичных: последнее
            // слово фразы приходит именно с ним.
            let mut result: *mut AbiResult = std::ptr::null_mut();
            unsafe {
                check(
                    crate::audiocpp_ffi::audiocpp_stream_finish(session_guard.0, &mut result),
                    "audiocpp_stream_finish",
                )?;
            }
            let result_guard = ResultGuard(result);
            let final_text = unsafe { result_text(result_guard.0) }.unwrap_or_default();
            if !final_text.trim().is_empty() {
                text = final_text;
            }
            Ok(text.trim().to_string())
        }
    }

    /// Текст события потока: событие читается через те же accessors, что и
    /// результат. None — у события нет текста (например, voice activity).
    fn event_text(event: *const crate::audiocpp_ffi::Event) -> Option<String> {
        // SAFETY: событие живёт до audiocpp_event_free; результат заимствован
        // у события и тоже живёт до его освобождения.
        unsafe {
            let result = crate::audiocpp_ffi::audiocpp_event_as_result(event);
            if result.is_null() {
                return None;
            }
            result_text(result)
        }
    }

    /// Текст результата: пустая строка — текста нет.
    unsafe fn result_text(result: *const AbiResult) -> Option<String> {
        // SAFETY: результат — валидный указатель, переживающий вызов.
        unsafe {
            let mut text: *const std::os::raw::c_char = std::ptr::null();
            let mut language: *const std::os::raw::c_char = std::ptr::null();
            if crate::audiocpp_ffi::audiocpp_result_text(result, &mut text, &mut language)
                == crate::audiocpp_ffi::AUDIOCPP_OK
                && !text.is_null()
            {
                Some(CStr::from_ptr(text).to_string_lossy().into_owned())
            } else {
                None
            }
        }
    }

    impl Drop for GigaAmAsr {
        fn drop(&mut self) {
            // SAFETY: освобождаются хендлы, созданные библиотекой, каждый ровно один
            // раз и в обратном порядке (сессии → модель → реестр).
            unsafe {
                if !self.raw.is_null() {
                    crate::audiocpp_ffi::audiocpp_session_free(self.raw);
                }
                if !self.e2e.is_null() {
                    crate::audiocpp_ffi::audiocpp_session_free(self.e2e);
                }
                if !self.model.is_null() {
                    crate::audiocpp_ffi::audiocpp_model_free(self.model);
                }
                if !self.registry.is_null() {
                    crate::audiocpp_ffi::audiocpp_registry_free(self.registry);
                }
            }
        }
    }

    /// Опции сессии (--session-option): map строк в строки.
    struct OptionsGuard(*mut Options);

    impl OptionsGuard {
        fn new() -> Self {
            // SAFETY: options создаёт библиотека; указатель валиден до free.
            Self(unsafe { crate::audiocpp_ffi::audiocpp_options_create() })
        }

        fn set(&self, key: &str, value: &str) -> Result<()> {
            let k = CStrPtr::new(key);
            let v = CStrPtr::new(value);
            check(
                // SAFETY: ключ и значение — C-строки, живут до конца вызова.
                unsafe {
                    crate::audiocpp_ffi::audiocpp_options_set(self.0, k.as_ptr(), v.as_ptr())
                },
                "audiocpp_options_set",
            )
        }
    }

    impl Drop for OptionsGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: освобождение хендла, созданного библиотекой.
                unsafe { crate::audiocpp_ffi::audiocpp_options_free(self.0) };
            }
        }
    }

    /// Сессия стриминга — освобождается сама: ошибка в любом шаге не должна
    /// оставлять хендл в памяти.
    struct SessionGuard(*mut Session);

    impl Drop for SessionGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: освобождение хендла, созданного библиотекой.
                unsafe { crate::audiocpp_ffi::audiocpp_session_free(self.0) };
            }
        }
    }

    /// Событие потока: освобождается после чтения текста.
    struct EventGuard(*mut crate::audiocpp_ffi::Event);

    impl Drop for EventGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: освобождение хендла, созданного библиотекой.
                unsafe { crate::audiocpp_ffi::audiocpp_event_free(self.0) };
            }
        }
    }

    struct RequestGuard(*mut Request);
    impl Drop for RequestGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: освобождение хендла, созданного библиотекой.
                unsafe { crate::audiocpp_ffi::audiocpp_request_free(self.0) };
            }
        }
    }

    struct ResultGuard(*mut AbiResult);
    impl Drop for ResultGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: освобождение хендла, созданного библиотекой.
                unsafe { crate::audiocpp_ffi::audiocpp_result_free(self.0) };
            }
        }
    }
}

#[cfg(not(audiocpp_linked))]
mod imp {
    use super::Head;
    use anyhow::{Result, bail};
    use std::path::Path;

    /// Библиотека audio.cpp не слинкована — сборка без ASR.
    pub struct GigaAmAsr;

    impl GigaAmAsr {
        pub fn load(_gguf: &Path, _backend: &str, _threads: i32) -> Result<Self> {
            bail!("audio.cpp не слинкована: сборка без поддержки ASR (AUDIOCPP_SKIP_LINK)")
        }

        pub fn transcribe(&self, _samples: &[f32], _head: Head) -> Result<String> {
            bail!("audio.cpp не слинкована: сборка без поддержки ASR")
        }

        pub fn transcribe_streaming(
            &self,
            _samples: &[f32],
            _future_context_ms: u32,
        ) -> Result<String> {
            bail!("audio.cpp не слинкована: сборка без поддержки ASR")
        }
    }
}

pub use imp::GigaAmAsr;

/// Имя файла пакета GigaAM-v4 в каталоге моделей: энкодер F16, головы F32
/// (так же названы готовые пакеты на HuggingFace).
pub const GGUF_NAME: &str = "gigaam-v4-rnnt-f16.gguf";

/// Путь к пакету GigaAM-v4 в каталоге моделей.
pub fn gguf_path(models_dir: &Path) -> std::path::PathBuf {
    models_dir.join("gigaam").join(GGUF_NAME)
}

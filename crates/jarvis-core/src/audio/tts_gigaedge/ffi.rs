//! GigaEdge TTS: push-streaming via audio.cpp 0.9.9.
use anyhow::{Result, bail};
use std::os::raw::{c_float, c_int};
use std::sync::atomic::{AtomicBool, Ordering};

// Объявления C API и помощники — в общем модуле crate::asr::audiocpp_ffi
// (его использует и ASR GigaAM-v4).
use crate::asr::audiocpp_ffi::*;

pub struct SynthRequest<'a> {
    pub text: &'a str,
    pub speed: f32,
}

/// Загруженная модель GigaEdge: реестр + модель + streaming-сессия TTS.
///
/// Одна сессия обслуживает и обычный синтез (`synthesize`), и потоковый
/// (`synthesize_streaming`): в streaming-режиме первый путь просто дожидается
/// финального результата, не собирая чанки в плеер. Хендлы не потокобезопасны
/// по отдельности; движок держит их за `Mutex` и вызывает из потока плеера.
pub struct AudioCppModel {
    registry: *mut Registry,
    model: *mut Model,
    session: *mut Session,
}

// Хендлы C-библиотеки не хранят Rust-данных; доступ сериализуем снаружи.
// SAFETY: Send — структура хранит только хендлы C-библиотеки, Rust-данных
// в ней нет: перемещение между потоками допустимо.
unsafe impl Send for AudioCppModel {}

impl AudioCppModel {
    /// Загрузить модель и поднять streaming-сессию TTS.
    ///
    /// `model_path` — файл GGUF с зашитым спеком или каталог пакета
    /// (config.json + веса). `backend` — имя бэкенда ("cpu"/"metal"/…),
    /// `threads` — рабочие потоки генерации.
    pub fn load(model_path: &str, backend: &str, threads: c_int) -> Result<Self> {
        // Мажорная часть ABI должна совпасть: минорные обновления
        // совместимы, мажорные ломают раскладку вызовов.
        const EXPECTED_MAJOR: u32 = 0;
        // SAFETY: функция не принимает указателей и не имеет побочных эффектов.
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
        let family = CStrPtr::new("gigaedge_tts");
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
        // Всегда streaming: GigaEdge умеет отдавать чанки, а offline-сессия
        // заставляла бы держать вторую копию модели ради обычного синтеза.
        let mode = CStrPtr::new("streaming");

        // SAFETY: вызовы — audio.cpp с нулевыми out-указателями; при ошибке хендлы
        // освобождаются вручную, и указатели после free не используются.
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
                return Err(e.context("не загрузить модель GigaEdge"));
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
                return Err(e.context("не поднять streaming-сессию TTS"));
            }
            Ok(Self {
                registry,
                model,
                session,
            })
        }
    }

    /// Собрать запрос из параметров синтеза.
    fn build_request(&self, req: &SynthRequest) -> Result<RequestGuard> {
        if self.session.is_null() {
            bail!("GigaEdge session unavailable");
        }
        // SAFETY: хендл запроса создан библиотекой и живёт до free; строки и аудио
        // — из Rust, валидны на время вызова.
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
            let speed = req.speed.to_string();
            for (name, value) in [("voice_id", "voice_2"), ("speed", speed.as_str())] {
                check(
                    audiocpp_request_set_option(
                        guard.0,
                        CStrPtr::new(name).as_ptr(),
                        CStrPtr::new(value).as_ptr(),
                    ),
                    name,
                )?;
            }
            Ok(guard)
        }
    }

    /// Прочитать всё аудио из результата: сначала основной выход, затем
    /// именованные (у GigaEdge чанки приходят как `chunk_N`).
    ///
    /// # Safety
    ///
    /// `result` должен быть живым указателем на результат audio.cpp: все
    /// указатели на аудио копируются до выхода из функции.
    unsafe fn result_audio(result: *const AbiResult) -> Vec<f32> {
        let mut out = Vec::new();
        // SAFETY: результат передан вызывающим и живёт до конца функции; указатели
        // на аудио заимствованы у него и копируются сразу.
        unsafe {
            let mut samples: *const c_float = std::ptr::null();
            let mut frames: usize = 0;
            let mut rate: c_int = 0;
            let mut channels: c_int = 0;
            if audiocpp_result_audio(result, &mut samples, &mut frames, &mut rate, &mut channels)
                == AUDIOCPP_OK
                && frames > 0
            {
                return copy_mono_audio(samples, frames, channels);
            }
            let count = audiocpp_result_named_audio_count(result);
            for index in 0..count {
                let mut id: *const std::os::raw::c_char = std::ptr::null();
                let mut samples: *const c_float = std::ptr::null();
                let mut frames: usize = 0;
                let mut rate: c_int = 0;
                let mut channels: c_int = 0;
                if audiocpp_result_named_audio(
                    result,
                    index,
                    &mut id,
                    &mut samples,
                    &mut frames,
                    &mut rate,
                    &mut channels,
                ) == AUDIOCPP_OK
                {
                    out.extend(copy_mono_audio(samples, frames, channels));
                }
            }
        }
        out
    }

    /// Синтез по запросу → f32 (моно, частота модели 24 кГц).
    ///
    /// Streaming-сессия всё равно отдаёт финальное аудио через
    /// `audiocpp_stream_finish`: для обычного синтеза чанки не нужны, поэтому
    /// просто дожидаемся результата.
    pub fn synthesize(&self, req: &SynthRequest) -> Result<Vec<f32>> {
        let request = self.build_request(req)?;
        // SAFETY: сессия и запрос живут до конца вызова; результат освобождается
        // guard'ом.
        unsafe {
            check(
                audiocpp_stream_start(self.session, request.0),
                "audiocpp_stream_start",
            )?;
            let mut result: *mut AbiResult = std::ptr::null_mut();
            if let Err(e) = check(
                audiocpp_stream_finish(self.session, &mut result),
                "audiocpp_stream_finish",
            ) {
                check(audiocpp_stream_reset(self.session), "audiocpp_stream_reset")?;
                return Err(e);
            }
            let result_guard = ResultGuard(result);
            let audio = Self::result_audio(result_guard.0);
            if audio.is_empty() {
                bail!("Движок вернул пустое аудио");
            }
            Ok(audio)
        }
    }

    pub fn synthesize_streaming(
        &mut self,
        req: &SynthRequest,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Vec<f32>, bool),
    ) -> Result<()> {
        let request = self.build_request(req)?;
        let mut sink = Sink {
            cancel,
            emit,
            failed: false,
            delivered: false,
        };
        let mut result = std::ptr::null_mut();
        // SAFETY: audio.cpp invokes the sink synchronously. Exclusive session access
        // lasts until the callback is detached, including on start/finish errors.
        unsafe {
            check(
                audiocpp_stream_set_event_callback(
                    self.session,
                    Some(on_window),
                    std::ptr::from_mut(&mut sink).cast(),
                ),
                "register GigaEdge sink",
            )?;
            let run = check(
                audiocpp_stream_start(self.session, request.0),
                "start GigaEdge",
            )
            .and_then(|()| {
                check(
                    audiocpp_stream_finish(self.session, &mut result),
                    "finish GigaEdge",
                )
            });
            let _result = ResultGuard(result);
            if let Err(e) = check(
                audiocpp_stream_set_event_callback(self.session, None, std::ptr::null_mut()),
                "detach GigaEdge sink",
            ) {
                audiocpp_session_free(self.session);
                self.session = std::ptr::null_mut();
                return Err(e);
            }
            if run.is_err() || cancel.load(Ordering::Acquire) || sink.failed {
                check(audiocpp_stream_reset(self.session), "reset GigaEdge")?;
            }
            run?;
        }
        if sink.failed {
            bail!("GigaEdge audio callback failed");
        }
        if !cancel.load(Ordering::Acquire) {
            if !sink.delivered {
                bail!("GigaEdge produced no streaming audio");
            }
            emit(Vec::new(), true);
        }
        Ok(())
    }
}

struct Sink<'a> {
    cancel: &'a AtomicBool,
    emit: &'a mut dyn FnMut(Vec<f32>, bool),
    failed: bool,
    delivered: bool,
}

extern "C" fn on_window(event: *const Event, data: *mut std::ffi::c_void) {
    if event.is_null() || data.is_null() {
        return;
    }
    // SAFETY: borrowed only for this synchronous call; no callback survives the session guard.
    let sink = unsafe { &mut *data.cast::<Sink<'_>>() };
    if sink.failed || sink.cancel.load(Ordering::Acquire) {
        return;
    }
    sink.failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: event owns this view; copy PCM before returning to C++.
        let result = unsafe { audiocpp_event_as_result(event) };
        if !result.is_null() {
            let audio = unsafe { AudioCppModel::result_audio(result) };
            if !audio.is_empty() && !sink.cancel.load(Ordering::Acquire) {
                sink.delivered = true;
                (sink.emit)(audio, false);
            }
        }
    }))
    .is_err();
}

struct RequestGuard(*mut Request);
impl Drop for RequestGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: освобождение хендла, созданного библиотекой.
            unsafe { audiocpp_request_free(self.0) };
        }
    }
}

struct ResultGuard(*mut AbiResult);
impl Drop for ResultGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: освобождение хендла, созданного библиотекой.
            unsafe { audiocpp_result_free(self.0) };
        }
    }
}

impl Drop for AudioCppModel {
    fn drop(&mut self) {
        // SAFETY: освобождаются хендлы, созданные библиотекой, каждый ровно один
        // раз и в обратном порядке (сессия → модель → реестр).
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

//! FFI-привязки к C API audio.cpp (`include/audiocpp.h`, ABI 0.x).
//!
//! Поверхность — ровно то, что нужно TTS-движку: реестр → модель →
//! streaming-сессия → запрос → события/результат → аудио. OmniVoice в
//! audio.cpp 0.9.7 умеет отдавать речь чанками через pull-стриминг, поэтому
//! сессия всегда создаётся в режиме `streaming`: и обычный синтез, и
//! потоковая озвучка идут одним путём — без второй копии модели в памяти.
//!
//! Договорённости ABI (из доков): каждый вызов возвращает `audiocpp_status`;
//! детали последней ошибки на этом потоке — `audiocpp_last_error()`; хендлы
//! держат родителей живыми, поэтому порядок освобождения свободный;
//! возвращённые указатели заимствованы до освобождения владельца.

use anyhow::{Result, bail};
use std::os::raw::{c_float, c_int};
use std::sync::atomic::{AtomicBool, Ordering};

// Объявления C API и помощники — в общем модуле crate::asr::audiocpp_ffi
// (его использует и ASR GigaAM-v4).
use crate::asr::audiocpp_ffi::*;

/// Частота, на которой OmniVoice отдаёт аудио.
use super::SAMPLE_RATE;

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
    /// Размер чанка потоковой генерации в секундах аудио.
    ///
    /// `None` — умолчание модели (один кусок до 30 с). Для живой озвучки
    /// ставим несколько секунд: тогда `next_stream_event` отдаёт речь
    /// кусками, и звук начинается, не дожидаясь всей фразы.
    pub chunk_seconds: Option<f32>,
}

/// Загруженная модель OmniVoice: реестр + модель + streaming-сессия TTS.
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
// SAFETY: Sync — доступ сериализуется владельцем (мьютекс сессии TTS в
// движке): одновременных вызовов audio.cpp по одной сессии не бывает.
unsafe impl Sync for AudioCppModel {}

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
        // Всегда streaming: OmniVoice умеет отдавать чанки, а offline-сессия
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
            if let Some(chunk) = req.chunk_seconds {
                // Порог включаем минимальный: любой текст длиннее секунды
                // режется на куски, а размер куска задаёт duration. Иначе
                // OmniVoice до 30 с аудио синтезирует одним блоком, и
                // потоковость не даёт выигрыша.
                let chunk_s = chunk.to_string();
                for (key, value) in [
                    ("audio_chunk_threshold_sec", "1"),
                    ("audio_chunk_duration_sec", chunk_s.as_str()),
                ] {
                    let value_c = CStrPtr::new(value);
                    check(
                        audiocpp_request_set_option(
                            guard.0,
                            CStrPtr::new(key).as_ptr(),
                            value_c.as_ptr(),
                        ),
                        "audiocpp_request_set_option(chunking)",
                    )?;
                }
            }
            Ok(guard)
        }
    }

    /// Прочитать всё аудио из результата: сначала основной выход, затем
    /// именованные (у OmniVoice чанки приходят как `chunk_N`).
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
            {
                out.extend(copy_mono_audio(samples, frames, channels));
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
                let _ = audiocpp_stream_reset(self.session);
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

    /// Потоковый синтез: каждый готовый чанк сразу уходит в `emit`.
    ///
    /// Чанки приходят в порядке текста; между ними добавляем короткую паузу и
    /// фейды, чтобы стык не щёлкал (audio.cpp кроссфейдит только финальный
    /// результат, а в потоке отдаёт сырые куски). `last=true` — пустой блок:
    /// плееру это нужно как маркер конца фразы.
    pub fn synthesize_streaming(
        &self,
        req: &SynthRequest,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Vec<f32>, bool),
    ) -> Result<()> {
        let request = self.build_request(req)?;
        // SAFETY: сессия и запрос живут до конца вызова; события освобождаются
        // через audiocpp_event_free.
        unsafe {
            check(
                audiocpp_stream_start(self.session, request.0),
                "audiocpp_stream_start",
            )?;

            let mut emitted_any = false;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    let _ = audiocpp_stream_reset(self.session);
                    return Ok(());
                }
                let mut event: *mut Event = std::ptr::null_mut();
                check(
                    audiocpp_stream_next_event(self.session, &mut event),
                    "audiocpp_stream_next_event",
                )?;
                if event.is_null() {
                    break;
                }
                let view = audiocpp_event_as_result(event);
                let audio = if view.is_null() {
                    Vec::new()
                } else {
                    Self::result_audio(view)
                };
                audiocpp_event_free(event);

                if cancel.load(Ordering::SeqCst) {
                    let _ = audiocpp_stream_reset(self.session);
                    return Ok(());
                }
                if audio.is_empty() {
                    continue;
                }
                emitted_any = true;
                emit(polish_chunk(audio), false);
            }

            // finish() добивает очередь (её уже нет) и финализирует результат:
            // нужен, чтобы освободить состояние сессии.
            let mut result: *mut AbiResult = std::ptr::null_mut();
            if let Err(e) = check(
                audiocpp_stream_finish(self.session, &mut result),
                "audiocpp_stream_finish",
            ) {
                let _ = audiocpp_stream_reset(self.session);
                return Err(e);
            }
            let result_guard = ResultGuard(result);
            if !emitted_any {
                let audio = Self::result_audio(result_guard.0);
                if !audio.is_empty() {
                    emitted_any = true;
                    emit(polish_chunk(audio), false);
                }
            }
            if emitted_any {
                emit(Vec::new(), true);
            }
            Ok(())
        }
    }
}

/// Пауза между чанками и фейды по краям: в финальном результате audio.cpp
/// сам делает кроссфейд, а поток отдаёт сырые куски.
const CHUNK_FADE_SECS: f32 = 0.006;
const CHUNK_GAP_SECS: f32 = 0.06;

fn polish_chunk(mut audio: Vec<f32>) -> Vec<f32> {
    let rate = SAMPLE_RATE as f32;
    let fade = ((rate * CHUNK_FADE_SECS) as usize).min(audio.len() / 2);
    if fade > 0 {
        let last = audio.len() - 1;
        for i in 0..fade {
            let w = i as f32 / fade as f32;
            audio[i] *= w;
            audio[last - i] *= w;
        }
    }
    let gap = (rate * CHUNK_GAP_SECS) as usize;
    audio.extend(std::iter::repeat_n(0.0f32, gap));
    audio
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

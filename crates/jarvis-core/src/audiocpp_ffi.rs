//! FFI-привязки к C API audio.cpp (`include/audiocpp.h`, ABI 0.x).
//!
//! Единая точка объявлений для всего, что в проекте зовёт audio.cpp:
//! OmniVoice (TTS) и GigaAM-v4 (ASR). Договорённости ABI (из доков): каждый
//! вызов возвращает `audiocpp_status`; детали последней ошибки на этом
//! потоке — `audiocpp_last_error()`; хендлы держат родителей живыми,
//! поэтому порядок освобождения свободный; возвращённые указатели заимствованы
//! до освобождения владельца.

use anyhow::{Result, bail};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_int, c_void};

// -- Типы ABI ---------------------------------------------------------------

pub type Status = c_int;
pub type Size = usize;

pub const AUDIOCPP_OK: Status = 0;
pub const AUDIOCPP_ERR_NOT_AVAILABLE: Status = 7;

#[repr(C)]
pub struct Registry {
    _private: [u8; 0],
}
#[repr(C)]
pub struct Model {
    _private: [u8; 0],
}
#[repr(C)]
pub struct Session {
    _private: [u8; 0],
}
#[repr(C)]
pub struct Request {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AbiResult {
    _private: [u8; 0],
}
#[repr(C)]
pub struct Options {
    _private: [u8; 0],
}
#[repr(C)]
pub struct Event {
    _private: [u8; 0],
}

/// `audiocpp_model_config`: family_hint, config_id, weight_id,
/// model_spec_override — все поля могут быть NULL.
#[repr(C)]
pub struct ModelConfig {
    pub family_hint: *const c_char,
    pub config_id: *const c_char,
    pub weight_id: *const c_char,
    pub model_spec_override: *const c_char,
}

/// `audiocpp_backend_config`: имя бэкенда, устройство, потоки.
#[repr(C)]
pub struct BackendConfig {
    pub backend: *const c_char,
    pub device: c_int,
    pub threads: c_int,
}

// -- Внешние функции --------------------------------------------------------

/// Уровни логов audio.cpp: NONE=0, DEBUG=1, INFO=2, WARN=3, ERROR=4.
pub type LogLevel = c_int;

/// Колбэк логов audio.cpp: движок и GGML отдают сюда свои сообщения.
pub type LogCallback = extern "C" fn(level: LogLevel, text: *const c_char, user_data: *mut c_void);

/// Колбэк событий push-стрима (например, потоковый TTS).
///
/// Событие живёт только внутри вызова: копировать нужно то, что хочешь
/// оставить, — освобождать его нельзя.
pub type StreamEventCallback = extern "C" fn(event: *const Event, user_data: *mut c_void);

// FFI-объявления audio.cpp.
//
// Контракт ABI: указатели, переданные в C, живут дольше вызова; строки —
// валидные C-строки без нулей внутри; функции, возвращающие указатель,
// отдают либо null, либо память, которой владеет библиотека.
unsafe extern "C" {
    pub fn audiocpp_abi_version() -> u32;

    /// Версия сборки самой библиотеки (напр. "0.9.7"). Статическая строка.
    pub fn audiocpp_build_version() -> *const c_char;

    /// Направить логи библиотеки в колбэк вместо stderr.
    pub fn audiocpp_log_set(log_callback: Option<LogCallback>, user_data: *mut c_void);

    pub fn audiocpp_registry_create(
        config_path: *const c_char,
        out_registry: *mut *mut Registry,
    ) -> Status;
    pub fn audiocpp_registry_free(registry: *mut Registry);

    pub fn audiocpp_model_load(
        registry: *mut Registry,
        model_path: *const c_char,
        config: *const ModelConfig,
        options: *const c_void, // audiocpp_options, не используем
        out_model: *mut *mut Model,
    ) -> Status;
    pub fn audiocpp_model_free(model: *mut Model);

    pub fn audiocpp_session_create(
        model: *mut Model,
        task: *const c_char,
        mode: *const c_char,
        backend_config: *const BackendConfig,
        options: *const c_void, // audiocpp_options (--session-option)
        out_session: *mut *mut Session,
    ) -> Status;
    pub fn audiocpp_session_free(session: *mut Session);

    pub fn audiocpp_request_create() -> *mut Request;
    pub fn audiocpp_request_free(request: *mut Request);
    pub fn audiocpp_request_set_text(
        request: *mut Request,
        text: *const c_char,
        language: *const c_char,
    ) -> Status;
    pub fn audiocpp_request_set_audio(
        request: *mut Request,
        samples: *const c_float,
        frames: usize,
        sample_rate: c_int,
        channels: c_int,
    ) -> Status;
    pub fn audiocpp_request_set_voice_audio(
        request: *mut Request,
        samples: *const c_float,
        frames: usize,
        sample_rate: c_int,
        channels: c_int,
    ) -> Status;
    pub fn audiocpp_request_set_option(
        request: *mut Request,
        key: *const c_char,
        value: *const c_char,
    ) -> Status;

    pub fn audiocpp_session_run(
        session: *mut Session,
        request: *const Request,
        out_result: *mut *mut AbiResult,
    ) -> Status;

    pub fn audiocpp_result_free(result: *mut AbiResult);
    pub fn audiocpp_result_audio(
        result: *const AbiResult,
        out_samples: *mut *const c_float,
        out_frames: *mut usize,
        out_sample_rate: *mut c_int,
        out_channels: *mut c_int,
    ) -> Status;
    pub fn audiocpp_result_text(
        result: *const AbiResult,
        out_text: *mut *const c_char,
        out_language: *mut *const c_char,
    ) -> Status;

    /// Именованные аудиовыходы (у OmniVoice-стриминга — chunk_N).
    pub fn audiocpp_result_named_audio_count(result: *const AbiResult) -> usize;
    pub fn audiocpp_result_named_audio(
        result: *const AbiResult,
        index: usize,
        out_id: *mut *const c_char,
        out_samples: *mut *const c_float,
        out_frames: *mut usize,
        out_sample_rate: *mut c_int,
        out_channels: *mut c_int,
    ) -> Status;

    // -- Стриминг (pull-модель, без колбэков через FFI) --------------------
    pub fn audiocpp_stream_start(session: *mut Session, request: *const Request) -> Status;
    pub fn audiocpp_stream_next_event(
        session: *mut Session,
        out_event: *mut *mut Event,
    ) -> Status;
    pub fn audiocpp_stream_finish(
        session: *mut Session,
        out_result: *mut *mut AbiResult,
    ) -> Status;
    pub fn audiocpp_stream_reset(session: *mut Session) -> Status;
    pub fn audiocpp_event_free(event: *mut Event);
    pub fn audiocpp_event_as_result(event: *const Event) -> *const AbiResult;

    /// Признак финального события: текст по нему уже не изменится.
    pub fn audiocpp_event_is_final(event: *const Event) -> c_int;

    /// Подать один чанк аудио в стриминг-сессию (push-модель).
    ///
    /// Сессия должна быть создана с mode "streaming". Библиотека сама
    /// держит хвост STFT, поэтому чанки можно подавать подряд, без
    /// перекрытия. out_event может быть null — тогда события забирают
    /// через [audiocpp_stream_next_event].
    pub fn audiocpp_stream_push(
        session: *mut Session,
        samples: *const c_float,
        frames: usize,
        sample_rate: c_int,
        channels: c_int,
        start_sample: i64,
        out_event: *mut *mut Event,
    ) -> Status;

    /// Политика потока: какой вход ждёт семейство и какой размер чанка
    /// оно просит подавать.
    ///
    /// Для GigaAM-v4 это аудио чанками по 20 мс. Все out-параметры
    /// необязательны.
    pub fn audiocpp_stream_policy(
        session: *const Session,
        out_input: *mut c_int,
        out_output: *mut c_int,
        out_preferred_chunk_samples: *mut i64,
        out_preferred_chunk_seconds: *mut f64,
    ) -> Status;

    /// Колбэк событий для push-сессий (например, потоковый TTS).
    ///
    /// Событие действует только внутри вызова: копируй нужное и не
    /// освобождай его. NULL — снять ранее назначенный колбэк.
    pub fn audiocpp_stream_set_event_callback(
        session: *mut Session,
        callback: Option<StreamEventCallback>,
        user_data: *mut c_void,
    ) -> Status;

    /// Фактический бэкенд и устройство сессии (ABI 0.6).
    ///
    /// Для сессии с backend "best" возвращает разрешённый: "metal",
    /// "cuda", "cpu". Строки заимствованы до освобождения сессии.
    pub fn audiocpp_session_backend(
        session: *const Session,
        out_backend: *mut *const c_char,
        out_device: *mut c_int,
        out_device_name: *mut *const c_char,
        out_device_description: *mut *const c_char,
    ) -> Status;

    /// Слова результата с временными метками (нужно return_timestamps).
    pub fn audiocpp_result_word_count(result: *const AbiResult) -> usize;
    pub fn audiocpp_result_word(
        result: *const AbiResult,
        index: usize,
        out_word: *mut *const c_char,
        out_start_sample: *mut i64,
        out_end_sample: *mut i64,
        out_confidence: *mut f32,
    ) -> Status;

    pub fn audiocpp_options_create() -> *mut Options;
    pub fn audiocpp_options_set(
        options: *mut Options,
        key: *const c_char,
        value: *const c_char,
    ) -> Status;
    pub fn audiocpp_options_free(options: *mut Options);

    pub fn audiocpp_last_error() -> *const c_char;
}

// -- Безопасные обёртки -----------------------------------------------------

/// Ошибка с текстом из `audiocpp_last_error()`.
pub fn last_error(context: &str) -> anyhow::Error {
    // SAFETY: audiocpp_last_error возвращает либо null («ошибки нет»), либо
    // указатель на C-строку, живущую до следующего вызова библиотеки.
    // null — это пустая деталь, а не падение.
    let detail = unsafe {
        let ptr = audiocpp_last_error();
        if ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    };
    anyhow::anyhow!("{context}: {detail}")
}

/// Проверить статус вызова: 0 — успех, иначе ошибка с деталями.
pub fn check(status: Status, context: &str) -> Result<()> {
    if status == AUDIOCPP_OK {
        Ok(())
    } else {
        Err(last_error(context))
    }
}

/// Скопировать аудио из результата/события в моно f32.
///
/// `samples` заимствован у владельца (результат/событие): копируем сразу,
/// пока хендл жив. Многоканальное аудио сводим в моно.
pub unsafe fn copy_mono_audio(
    samples: *const c_float,
    frames: usize,
    channels: c_int,
) -> Vec<f32> {
    if samples.is_null() || frames == 0 {
        return Vec::new();
    }
    let ch = channels.max(1) as usize;
    if ch == 1 {
        // SAFETY: вызывающий гарантирует, что по указателю доступны ровно
        // frames валидных f32; указатель непустой, длина положительна.
        return unsafe { std::slice::from_raw_parts(samples, frames) }.to_vec();
    }
    // Каналов больше одного: в буфере frames * ch значений. Умножение
    // проверяем, чтобы огромный frames не переполнил usize.
    let Some(total) = frames.checked_mul(ch) else {
        return Vec::new();
    };
    // SAFETY: вызывающий гарантирует, что по указателю доступны ровно
    // total валидных f32; переполнение исключено выше.
    let interleaved = unsafe { std::slice::from_raw_parts(samples, total) };
    interleaved
        .chunks_exact(ch)
        .map(|frame| frame.iter().sum::<f32>() / ch as f32)
        .collect()
}

/// Владеет C-строкой: держит буфер живым до конца вызова.
pub struct CStrPtr(CString);

impl CStrPtr {
    pub fn new(s: &str) -> Self {
        Self(CString::new(s.replace('\0', "")).unwrap_or_else(|_| CString::new("").unwrap()))
    }

    pub fn as_ptr(&self) -> *const c_char {
        self.0.as_ptr()
    }
}

/// Основной ABI audio.cpp должен совпасть: минорные обновления совместимы,
/// мажорные ломают раскладку вызовов.
pub fn check_abi() -> Result<()> {
    const EXPECTED_MAJOR: u32 = 0;
    // SAFETY: функция не принимает указателей и не имеет побочных эффектов —
    // вызвать её безопасно всегда.
    let abi = unsafe { audiocpp_abi_version() };
    if (abi >> 16) != EXPECTED_MAJOR {
        bail!(
            "audio.cpp ABI {}.{}.{} несовместим с ожидаемым мажором {EXPECTED_MAJOR}",
            abi >> 16,
            (abi >> 8) & 0xff,
            abi & 0xff
        );
    }
    Ok(())
}

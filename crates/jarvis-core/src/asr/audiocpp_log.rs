//! Тихие логи audio.cpp: Metal-бэкенд GGML при первом запуске компилирует
//! ядра и печатает об этом в stderr — в логе Джарвиса это шум, а не событие.
//!
//! Библиотека умеет отдавать свои логи в колбэк (`audiocpp_log_set`):
//! ошибки и предупреждения оставляем в консоли, информационный шум — молча.

/// Уровни логов audio.cpp (совпадают с `audiocpp_log_level` в audiocpp.h).
#[cfg(audiocpp_linked)]
const LEVEL_ERROR: std::os::raw::c_int = 4;

/// Колбэк логов: ошибки и предупреждения — в нашу консоль, остальное — молча.
#[cfg(audiocpp_linked)]
extern "C" fn on_log(
    level: std::os::raw::c_int,
    text: *const std::os::raw::c_char,
    _user_data: *mut std::os::raw::c_void,
) {
    if level < LEVEL_ERROR || text.is_null() {
        return;
    }
    // SAFETY: выше проверено, что указатель не null; библиотека передаёт
    // C-строку, живущую только на время вызова колбэка.
    let message = unsafe { std::ffi::CStr::from_ptr(text) };
    eprintln!("[audio.cpp] {}", message.to_string_lossy());
}

/// Направить логи audio.cpp из stderr в наш вывод: Metal-компиляция ядер
/// больше не сыпет мусором в консоль, а ошибки остаются видны.
#[cfg(audiocpp_linked)]
pub fn install() {
    // SAFETY: колбэк — обычная extern "C" fn без Rust-типов на границе,
    // user_data — null, и колбэк его не читает.
    unsafe {
        crate::asr::audiocpp_ffi::audiocpp_log_set(Some(on_log), std::ptr::null_mut());
    }
}

/// Без линковки с audio.cpp логировать нечего.
#[cfg(not(audiocpp_linked))]
pub fn install() {}

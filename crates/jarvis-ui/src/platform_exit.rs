//! Only this OS boundary may terminate without unwinding audio.cpp.
pub fn exit() -> ! {
    #[cfg(unix)]
    {
        // SAFETY: `_exit` из libc — стандартная точка входа без указателей.
        unsafe extern "C" {
            fn _exit(code: i32) -> !;
        }
        // SAFETY: завершение процесса без раскрутки стека, деструкторы не
        // выполняются — так и задумано.
        unsafe { _exit(0) }
    }
    #[cfg(not(unix))]
    {
        std::process::exit(0)
    }
}

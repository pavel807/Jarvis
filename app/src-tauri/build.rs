//! Сборка оболочки: rpath к библиотеке audio.cpp.
//!
//! Ссылка cargo:rustc-link-arg из build-скрипта библиотеки не доходит до
//! бинарника другого пакета, поэтому rpath задаётся здесь. Без него
//! загрузчик не находит libaudiocpp: «Library not loaded:
//! @rpath/libaudiocpp».

fn main() {
    tauri_build::build();

    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("apple") {
        // Бинарник и библиотека рядом (dev-сборка и распакованный пакет).
        println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");
        // Упакованное приложение: библиотека лежит в Contents/Resources.
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Resources");
    } else if target.contains("linux") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }
    println!("cargo:rerun-if-env-changed=TARGET");
}

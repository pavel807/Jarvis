//! Root binary linking: rpath to the audio.cpp library (next to the binary).
//!
//! `cargo:rustc-link-arg` from a LIBRARY's build script does not propagate
//! to final binaries of other packages, so the rpath is duplicated here:
//! libaudiocpp.dylib/.so must be found next to jarvis / jarvis-cli.

fn main() {
    println!("cargo:rustc-check-cfg=cfg(audiocpp_linked)");
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("apple") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");
        // Упакованное приложение: библиотека лежит в Contents/Resources,
        // а не рядом с бинарником (Contents/MacOS). Без этого rpath
        // загрузчик её не найдёт: "Library not loaded: @rpath/libaudiocpp".
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Resources");
    } else if target.contains("linux") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }
    println!("cargo:rerun-if-env-changed=TARGET");
}

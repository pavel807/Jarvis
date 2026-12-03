//! Проверка совместимости с библиотекой audio.cpp: она грузится и отдаёт
//! тот ABI, на котором написан наш FFI-слой.
//!
//! Модели не нужны — хватает самой библиотеки, поэтому тест быстрый и
//! идёт в CI на каждой платформе: если сборка audio.cpp несовместима с
//! FFI, падает здесь, а не у пользователя в рантайме.

use jarvis_core::audiocpp_version;

#[test]
fn audio_cpp_library_loads_and_matches_abi() {
    let Some((abi, build)) = audiocpp_version() else {
        eprintln!("библиотека audio.cpp не подключена — проверка пропущена");
        return;
    };
    let major = abi >> 16;
    let minor = (abi >> 8) & 0xff;
    let patch = abi & 0xff;
    println!("audio.cpp: ABI {major}.{minor}.{patch}, сборка {build:?}");
    assert_eq!(
        major, 0,
        "несовместимый мажор ABI audio.cpp: {major} (ждали 0)"
    );
    assert!(
        !build.is_empty(),
        "библиотека не отдала версию сборки — это не audio.cpp"
    );
}

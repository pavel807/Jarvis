# Changelog

Все заметные изменения проекта. Формат — [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/),
версии — [SemVer](https://semver.org/lang/ru/).

## [7.0.0] — 2026-11-29

Крупный релиз: интерфейс переписан с Tauri + React на нативный GPUI,
распознавание речи переведено на e2e-голову, добавлена упаковка
cargo-packager и новые иконки.

### Изменено

- **Интерфейс на GPUI Kit 0.11.** Нативное окно на Rust: собственный
  заголовок, сцены, панели «Чат», «Задачи», «Модели», «Настройки»,
  анимации и 3D-реактор. Node.js и bun больше не нужны.
- **ASR: e2e-голова везде.** GigaAM-v4 RNN-T через audio.cpp теперь
  декодирует e2e-головой во всех сценариях: команды, чат, wake-детектор,
  диктовка в мобильном режиме и транскрипт референса для клонирования
  голоса. Текст приходит с пунктуацией и регистром; командный разбор и
  wake-матчинг нормализуют его сами.
- **Настройка `asr_decoder` удалена** — выбора raw/e2e больше нет.
  Raw-голова доступна только в диагностическом примере `stt_smoke`.
- **Модель ASR** — GigaAM-v4 RNN-T (Zapformer + RNN-T, ~560 МБ) вместо
  FastConformer; wake-детектор использует ту же модель.
- **Сборка** — единый workspace `jarvis`, `jarvis-core`, `jarvis-cli`,
  `spark`; релизный профиль с LTO.

### Добавлено

- **cargo-packager**: `.app` и `.dmg` на macOS, `.deb` и AppImage на
  Linux, NSIS-инсталлятор на Windows. Конфигурация —
  `[package.metadata.packager]`, хуки — `scripts/package_prepare.sh` и
  `scripts/make_payload.sh`.
- **Новые иконки** для macOS (`.icns`), Windows (`.ico`) и Linux
  (PNG 32/128/256/1024), а также квадратный вариант для iOS. Исходник —
  `resources/icons/icon.svg`, пересборка — `scripts/make_icons.sh`.
- **Payload-архив** для первого запуска packaged-сборки: ассеты, звуки,
  иконки и конфиг команд распаковываются в системную папку данных.
- **Поиск ресурсов в bundle**: приложение находит `assets` и `payload`
  рядом с бинарником, в `Contents/Resources` и в `usr/lib` deb-пакета.
- **`settings.example.toml`** — пример настроек без секретов.
- **`CHANGELOG.md` и новый `README.md`** с описанием возможностей и
  сборки.

### Исправлено

- Кроссплатформенная распаковка payload: используется `tar` из `PATH`,
  а не жёсткий `/usr/bin/tar` (Windows).
- Ресурсы больше не теряются в packaged-сборке macOS: добавлены пути
  `Contents/Resources` и `../lib/<app>`.

### Удалено

- Tauri-приложение (`app/`), React-фронтенд и bun-сборка.
- Настройка и код выбора raw-головы ASR.
- Устаревшие скрипты сборки FastConformer.

[7.0.0]: https://github.com/pavel807/Jarvis/releases/tag/v7.0.0

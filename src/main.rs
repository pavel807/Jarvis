//! Входная точка Джарвиса на GPUI Kit 0.11 — замена Tauri-рантайма.
//!
//! Порядок запуска повторяет Tauri `setup` (см. старый `app/src-tauri/src/lib.rs`):
//! 1. окружение (JARVIS_HOME, рабочая директория агента, дефолтные команды);
//! 2. канал событий движка + журнал ядра в UI-шину;
//! 3. общий [`logic::Shared`] (аудио-плеер, LLM, TTS, флаги);
//! 4. внутри GPUI-приложения: тема, действия, движок, окно, насос событий.
//!
//! Кастомизация окна: [`ui`] рисует собственный заголовок, навигацию и
//! страницы на палитре из `palette.rs`; [`logic`] соединяет jarvis-core с GPUI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use jarvis::core3d;
use jarvis::logic;
use jarvis::logic::Logic;
use jarvis::shader3d;
use jarvis::theme;
use jarvis::ui;

use gpui_kit::AppContext as _;
use gpui_kit::{
    App, AssetSource, Bounds, KeyBinding, SharedString, Size, WindowBounds, WindowOptions, point,
    px, size,
};
use jarvis_core::events::JarvisEvent;
use jarvis_core::llm::SharedLlmState;
use jarvis_core::settings::Settings;
use jarvis_core::tts::{self, SharedTtsState};
use jarvis_core::{init_tuning, paths, warm_startup};
use std::borrow::Cow;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

// ===========================================================================
// Общее состояние: единый Arc<Shared> для GPUI-сущностей и действий
// ===========================================================================

// ===========================================================================
// Ассеты: встроенный каталог gpui-kit + файлы приложения рядом с ним
// ===========================================================================

/// Источник ассетов: сначала встроенный каталог gpui-kit (шрифты, иконки
/// его компонентов), затем наши файлы с диска — модели реактора.
/// rust-embed не нужен — Cargo.toml приложения остаётся как есть.
struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        // Полный каталог Lucide: он нужен внутренним компонентам gpui-kit
        // (у них свои иконки). Иконки панели рисует WGSL-пекарня, в
        // SVG-каталог мы больше не ходим. Отсутствие пути — это «не
        // найдено», а не ошибка.
        if let Ok(Some(icon)) = gpui_kit::assets::AllAssets.load(path) {
            return Ok(Some(icon));
        }
        // Наши файлы (модель реактора) лежат на диске рядом с приложением.
        for root in jarvis::asset_roots() {
            let file = root.join(path);
            if let Ok(bytes) = std::fs::read(&file) {
                return Ok(Some(Cow::Owned(bytes)));
            }
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut out = gpui_kit::assets::Assets.list(path)?;
        for root in jarvis::asset_roots() {
            if let Ok(entries) = std::fs::read_dir(root.join(path)) {
                for entry in entries.flatten() {
                    let file_name = match entry.file_name().into_string() {
                        Ok(name) => name,
                        Err(_) => continue,
                    };
                    out.push(SharedString::from(format!("{path}/{file_name}")));
                }
            }
        }
        Ok(out)
    }
}

// ===========================================================================
// Действия и клавиши
// ===========================================================================

/// Действия объявлены вместе с интерфейсом (см. модуль ui): здесь только
/// раскладка клавиш. Обработчики живут на самом экране, у корневого элемента.
fn register_actions(cx: &mut App) {
    use jarvis::ui::{
        CancelDownload, PauseListening, Quit, StopSpeech, ToggleChat, ToggleModels, ToggleSettings,
        ToggleTasks,
    };

    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("cmd-p", PauseListening, None),
        KeyBinding::new("ctrl-p", PauseListening, None),
        KeyBinding::new("cmd-escape", StopSpeech, None),
        KeyBinding::new("ctrl-escape", StopSpeech, None),
        KeyBinding::new("cmd-t", ToggleChat, None),
        KeyBinding::new("ctrl-t", ToggleChat, None),
        KeyBinding::new("cmd-k", ToggleTasks, None),
        KeyBinding::new("ctrl-k", ToggleTasks, None),
        KeyBinding::new("cmd-m", ToggleModels, None),
        KeyBinding::new("ctrl-m", ToggleModels, None),
        KeyBinding::new("cmd-comma", ToggleSettings, None),
        KeyBinding::new("ctrl-comma", ToggleSettings, None),
        KeyBinding::new("cmd-backslash", CancelDownload, None),
        KeyBinding::new("ctrl-backslash", CancelDownload, None),
    ]);
}

// ===========================================================================
// Crash-лог
// ===========================================================================

/// Поставить обработчик паники, который пишет причину в файл.
///
/// На Windows собранное приложение работает как GUI-подсистема
/// (`windows_subsystem = "windows"`), а профиль release включает
/// `panic = "abort"`. Вместе это значит: любая паника убивает процесс без
/// единого слова — ни окна, ни консоли, ни кода возврата. Пользователь видит
/// «ничего не открылось» и не знает, что случилось.
///
/// Файл лога рядом с данными приложения (`%APPDATA%\\Jarvis\\crash.log`
/// на Windows) переживает падение: текст пишется до `abort`.
fn install_crash_log() {
    let path = paths::app_data_dir().join("crash.log");
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write as _;
        let mut text = String::new();
        text.push_str(&format!(
            "--- Джарвис упал: {}\\n",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ));
        text.push_str(&format!("{info}\\n"));
        // Каталог данных может ещё не существовать — создаём.
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let _ = file.write_all(text.as_bytes());
        }
        // В консоль тоже дублируем: на macOS/Linux это единственный след.
        eprintln!("{text}");
    }));
}

// ===========================================================================
// Bootstrap окружения — порт Tauri `run()`
// ===========================================================================

/// Рабочая директория агента — домашний каталог пользователя. Без этого
/// относительные пути файловых инструментов смотрели в каталог запуска
/// приложения. На Windows HOME не задан — берём USERPROFILE.
fn set_agent_cwd() {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .or_else(|| paths::app_data_dir().into_os_string().into());
    if let Some(home) = home {
        jarvis_core::tools::set_cwd(&home.to_string_lossy());
    }
}

// ===========================================================================
// Запуск
// ===========================================================================

fn main() {
    init_tuning();
    // Crash-лог: на Windows паника иначе невидима (panic=abort + GUI-подсистема).
    install_crash_log();
    // Логи audio.cpp (в том числе Metal-бэкенд) — в нашу консоль, а не в stderr.
    jarvis_core::audiocpp_log::install();
    // Корень данных выбираем до прогрева и чтения конфигов: запуск из
    // репозитория, портативной папки и системной установки работает одинаково.
    paths::bootstrap_home();
    warm_startup();
    logic::provision_default_commands();
    set_agent_cwd();

    // 1. Канал событий создаём ПЕРВЫМ: он нужен и плееру (AudioLevel),
    //    и движку, и насосу GPUI (замена моста bridge.emit).
    let (events_tx, events_rx) = std::sync::mpsc::channel::<JarvisEvent>();

    // Журнал ядра: в GUI — всегда; в терминале — только dev-сборки
    // (prod показывает пользователю только интерфейс).
    let log_tx = events_tx.clone();
    jarvis_core::logging::set_sink(Box::new(move |level, message| {
        let message = message.to_string();
        // Warn в GUI идёт как запись журнала: у шины нет отдельного уровня,
        // а текст предупреждения и так самодостаточен.
        let _ = log_tx.send(match level {
            jarvis_core::logging::Level::Error => JarvisEvent::Error { message },
            jarvis_core::logging::Level::Info | jarvis_core::logging::Level::Warn => {
                JarvisEvent::Log { message }
            }
        });
    }));

    // 2. Состояния, которые плеер и движок делят между собой.
    let shared_tts = Arc::new(SharedTtsState::new());
    let tts_failed = Arc::new(AtomicBool::new(false));
    let is_speaking = Arc::new(AtomicBool::new(false));
    let stop_audio_flag = Arc::new(AtomicBool::new(false));
    let shared_llm = Arc::new(SharedLlmState::new());

    let settings = Arc::new(RwLock::new(
        Settings::load(&paths::settings_file()).unwrap_or_else(|e| {
            eprintln!("⚠️ {e:#}; использую настройки по умолчанию");
            Settings::default()
        }),
    ));
    settings.read().unwrap_or_else(|e| e.into_inner()).apply();

    // 3. Плеер: клон events_tx нужен для AudioLevel при воспроизведении.
    //    Возвращает Sender очереди AudioMessage — через него движок и UI
    //    отправляют фразы.
    let audio_tx = tts::spawn_audio_player(
        events_tx.clone(),
        Arc::clone(&shared_tts),
        Arc::clone(&tts_failed),
        Arc::clone(&is_speaking),
        Arc::clone(&stop_audio_flag),
    );

    // 4. Общее состояние приложения (порт Tauri `Shared::with_parts`).
    let shared = logic::Shared::new(
        audio_tx.clone(),
        shared_tts,
        tts_failed,
        is_speaking,
        stop_audio_flag,
        shared_llm,
        settings,
        events_tx,
        events_rx,
    );
    jarvis::set_shared_state(Arc::clone(&shared));
    tts::prune_tts_cache();

    // 5. Приложение GPUI: тема, действия, движок, окно, насос событий.
    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            crate::theme::apply(cx);
            // WGSL-фон поднимаем сразу: поток сам создаст GPU-контекст, а
            // интерфейс подхватит кадры, как только они появятся.
            shader3d::start();
            register_actions(cx);

            // Движок: полный голосовой конвейер (микрофон, wake-слово,
            // локальные модели). События пойдут в канал из пункта 1.
            // JARVIS_NO_ENGINE=1 — только интерфейс, без нагрузки на CPU.
            #[cfg(not(target_os = "ios"))]
            if std::env::var_os("JARVIS_NO_ENGINE").is_none() {
                logic::spawn_engine(&shared);
            }

            // Логика движка живёт отдельной сущностью: её крутит насос
            // внутри интерфейса, а окно только читает снимок состояния.
            let logic = cx.new(|_| Logic::new(Arc::clone(&shared)));

            // Tray-иконка: постоянная точка входа в приложение из строки
            // меню. Команды из меню приходят в интерфейс через канал.
            let (tray_tx, tray_rx) = std::sync::mpsc::channel::<jarvis::tray::TrayCommand>();
            if let Err(e) = jarvis::tray::start(tray_tx) {
                eprintln!("⚠️ Tray-иконка недоступна: {e:#}");
            }

            // Окно: свой заголовок (TitleBar рисует кнопки и зону
            // перетаскивания сам) + реакторный интерфейс.
            let options = window_options(cx);
            let (handle, view) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| ui::JarvisView::new(logic.clone(), window, cx, tray_rx))
            })
            .expect("Не удалось открыть окно Джарвиса");

            // Ручка окна нужна трею: по ней он показывает и сворачивает
            // приложение, а пользователю — вернуть окно из строки меню.
            view.update(cx, |view, cx| {
                view.window_handle = Some(handle);
                cx.notify();
            });

            // 3D-модель реактора: разбираем assets/models/reactor.glb и
            // запекаем кадры оборота в фоновом потоке — интерфейс не ждёт.
            core3d::start(cx);

            // JARVIS_QUIT_AFTER_SECS=N — выйти через N секунд. Нужен для
            // безголовых проверок (сборка, автотест выхода): без него
            // единственный способ закрыть приложение — трей или Cmd+Q.
            if let Some(secs) = std::env::var("JARVIS_QUIT_AFTER_SECS")
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
            {
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(secs))
                        .await;
                    jarvis::quit_now();
                })
                .detach();
            }
        });

    // Выход без аварии: Metal-ресурсы моделей не успевают освободиться
    // до конца процесса — ggml на этом падает. Завершаем процесс напрямую
    // (см. jarvis::quit_now).
    jarvis::quit_now();
}

/// Параметры окна: клиентские декорации от TitleBar, портретный
/// «паспортный» формат 480×690 (≈0.7 — как у документа) по центру
/// экрана, минимум 360×560. Широкий макет остаётся для развёрнутого окна.
fn window_options(cx: &App) -> WindowOptions {
    let width = px(480.);
    let height = px(690.);

    // Центрируем панель на основном дисплее.
    let origin = cx
        .displays()
        .first()
        .map(|display| {
            let bounds = display.bounds();
            point(
                px(bounds.origin.x.as_f32() + (bounds.size.width.as_f32() - width.as_f32()) / 2.0),
                px(bounds.origin.y.as_f32()
                    + (bounds.size.height.as_f32() - height.as_f32()) / 2.0),
            )
        })
        .unwrap_or(point(px(80.), px(60.)));

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            origin,
            size(width, height),
        ))),
        window_min_size: Some(Size {
            width: px(360.),
            height: px(560.),
        }),
        ..gpui_kit::component::TitleBar::window_options()
    }
}

//! Tauri-оболочка J.A.R.V.I.S.
//!
//! Здесь живёт только окно, трей, глобальный хоткей и IPC-команды. Движок и
//! его события подключены отдельным модулем `bridge`, чтобы архитектурные
//! изменения ядра не задевали интерфейс.

mod activity;
mod bridge;
mod ptt;

use activity::ActivityEntry;
use bridge::{
    ModelCardDto, SettingsDto, Shared, StatusDto, TaskDto, TelegramChatDto, TimerDto,
};
use jarvis_core::events::JarvisEvent;
use jarvis_core::llm::SharedLlmState;
use jarvis_core::settings::Settings;
use jarvis_core::tts::{self, SharedTtsState};
use ptt::PttState;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, RwLock};
use tauri::{
    AppHandle, Emitter, Manager, WindowEvent,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

static QUITTING: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct WindowKeeper {
    normal_size: Mutex<Option<(f64, f64)>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    platform: String,
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn emit_to_ui(app: &AppHandle, event: &str) {
    let _ = app.emit(event, ());
}

/// Рабочая директория агента — домашний каталог пользователя. Без этого
/// относительные пути файловых инструментов смотрели в каталог запуска
/// приложения.
fn set_agent_cwd() {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .or_else(|| jarvis_core::paths::app_data_dir().into_os_string().into());
    if let Some(home) = home {
        jarvis_core::tools::set_cwd(&home.to_string_lossy());
    }
}

#[tauri::command]
fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS.to_string(),
    }
}

#[tauri::command]
fn status(state: tauri::State<'_, Arc<Shared>>) -> StatusDto {
    bridge::read_status(state.inner())
}

#[tauri::command]
fn get_settings(state: tauri::State<'_, Arc<Shared>>) -> SettingsDto {
    let handle = state.inner().settings();
    let settings = handle.read().unwrap_or_else(|e| e.into_inner());
    settings.to_ui()
}

/// Сохранить настройки.
///
/// Проверка облачной модели ходит к провайдеру — это сеть, поэтому команда
/// уходит в фоновый поток и не блокирует окно.
#[tauri::command]
async fn save_settings(
    state: tauri::State<'_, Arc<Shared>>,
    settings: SettingsDto,
) -> Result<SettingsDto, String> {
    let shared = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || bridge::save_settings(&shared, settings))
        .await
        .map_err(|e| format!("Не сохранил настройки: {e}"))?
}

/// Список моделей облака по ещё не сохранённым настройкам формы.
///
/// Сеть — не на главном потоке: провайдер может отвечать секундами, а окно
/// в это время должно оставаться живым.
#[tauri::command]
async fn cloud_models(
    preset: String,
    base_url: String,
    key: String,
    scope: String,
    folder_id: String,
) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        bridge::list_cloud_models(&preset, &base_url, &key, &scope, &folder_id)
    })
    .await
    .map_err(|e| format!("Не получил список моделей: {e}"))?
}

/// Подписка на поток событий ядра по RAW IPC (канал Tauri).
///
/// Сложные компоненты — реактор на WebGPU, лента активности, поток ответа —
/// берут события отсюда, а не из глобальной шины: свой канал на компонент,
/// без рассылки всем слушателям и без конкуренции с редкими событиями.
#[tauri::command]
fn subscribe_events(
    state: tauri::State<'_, Arc<Shared>>,
    channel: bridge::EventChannel,
) {
    state.inner().subscribe_channel(channel);
}

#[tauri::command]
fn set_paused(state: tauri::State<'_, Arc<Shared>>, paused: bool) {
    state.inner().set_paused(paused);
}

#[tauri::command]
fn stop_speech(state: tauri::State<'_, Arc<Shared>>) {
    state.inner().stop_speech();
}

#[tauri::command]
fn send_chat(app: AppHandle, state: tauri::State<'_, Arc<Shared>>, text: String) {
    bridge::send_chat(&app, state.inner(), &text);
}

#[tauri::command]
fn ptt_start(
    state: tauri::State<'_, PttState>,
    shared: tauri::State<'_, Arc<Shared>>,
) -> Result<String, String> {
    ptt::start(state.inner(), &shared.events())
}

#[tauri::command]
fn ptt_stop(
    state: tauri::State<'_, PttState>,
    shared: tauri::State<'_, Arc<Shared>>,
) -> Result<(), String> {
    ptt::stop(state.inner(), shared.inner())
}

#[tauri::command]
fn ptt_cancel(state: tauri::State<'_, PttState>) {
    ptt::cancel(state.inner());
}

#[tauri::command]
fn resolve_choice(
    state: tauri::State<'_, Arc<Shared>>,
    choice_id: u64,
    index: Option<u64>,
) -> Result<(), String> {
    bridge::resolve_choice(state.inner(), choice_id, index)
}

#[tauri::command]
fn telegram_chats() -> Vec<TelegramChatDto> {
    // Список чатов читается с диска — быстро, но не в кадре отрисовки.
    bridge::telegram_chats()
}

#[tauri::command]
async fn models_status() -> Result<Vec<ModelCardDto>, String> {
    // Обход каталогов с весами — тяжёлая операция: не на главном потоке.
    tauri::async_runtime::spawn_blocking(bridge::models_status)
        .await
        .map_err(|e| format!("Не собрал список моделей: {e}"))
}

#[tauri::command]
fn model_download(state: tauri::State<'_, Arc<Shared>>, name: String) -> Result<(), String> {
    bridge::download_model(state.inner(), &name)
}

#[tauri::command]
fn model_remove(name: String) -> Result<(), String> {
    bridge::remove_model(&name)
}

#[tauri::command]
fn tasks_list() -> Vec<TaskDto> {
    jarvis_core::tasks::load()
        .into_iter()
        .map(|task| TaskDto {
            id: task.id,
            text: task.text,
            done: task.done,
        })
        .collect()
}

#[tauri::command]
fn task_add(text: String) -> Result<TaskDto, String> {
    let task =
        jarvis_core::tasks::add(&text).map_err(|e| format!("Не добавил задачу: {e:#}"))?;
    Ok(TaskDto {
        id: task.id,
        text: task.text,
        done: task.done,
    })
}

#[tauri::command]
fn task_set_done(id: usize, done: bool) -> Result<(), String> {
    jarvis_core::tasks::set_done(id, done)
        .map(|_| ())
        .ok_or_else(|| "Задача не найдена".to_string())
}

#[tauri::command]
fn task_remove(id: usize) -> Result<(), String> {
    jarvis_core::tasks::remove(id)
        .map(|_| ())
        .ok_or_else(|| "Задача не найдена".to_string())
}

#[tauri::command]
fn timers_list(state: tauri::State<'_, Arc<Shared>>) -> Vec<TimerDto> {
    bridge::timers_list(state.inner())
}

#[tauri::command]
fn timer_start(
    state: tauri::State<'_, Arc<Shared>>,
    label: String,
    seconds: u64,
) -> Result<(), String> {
    bridge::timer_start(state.inner(), &label, seconds)
}

#[tauri::command]
fn timer_cancel(state: tauri::State<'_, Arc<Shared>>, id: u64) -> Result<(), String> {
    bridge::timer_cancel(state.inner(), id)
}

#[tauri::command]
fn activity_load() -> Vec<ActivityEntry> {
    activity::load()
}

#[tauri::command]
fn activity_clear() {
    activity::clear();
}

#[tauri::command]
fn open_models_dir(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let dir = jarvis_core::paths::models_dir();
    if !dir.exists() {
        let _ = std::fs::create_dir_all(&dir);
    }
    app.opener()
        .open_path(dir.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| format!("Не открыл каталог моделей: {e}"))
}

#[tauri::command]
fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Открывать можно только ссылки http(s)".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("Не открыл ссылку: {e}"))
}

#[tauri::command]
fn set_mini_mode(
    app: AppHandle,
    state: tauri::State<'_, WindowKeeper>,
    mini: bool,
) -> Result<(), String> {
    let Some(window) = app.get_webview_window("main") else {
        return Err("окно не найдено".into());
    };
    if mini {
        let size = window.outer_size().map_err(|e| e.to_string())?;
        *state.normal_size.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((size.width as f64, size.height as f64));
        window
            .set_min_size(Some(tauri::Size::Logical(tauri::LogicalSize {
                width: 220.0,
                height: 220.0,
            })))
            .map_err(|e| e.to_string())?;
        window
            .set_size(tauri::Size::Logical(tauri::LogicalSize {
                width: 240.0,
                height: 240.0,
            }))
            .map_err(|e| e.to_string())?;
        window.set_resizable(false).map_err(|e| e.to_string())?;
    } else {
        let normal = state
            .normal_size
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        window
            .set_min_size(Some(tauri::Size::Logical(tauri::LogicalSize {
                width: 420.0,
                height: 680.0,
            })))
            .map_err(|e| e.to_string())?;
        window.set_resizable(true).map_err(|e| e.to_string())?;
        if let Some((w, h)) = normal {
            window
                .set_size(tauri::Size::Logical(tauri::LogicalSize {
                    width: w,
                    height: h,
                }))
                .map_err(|e| e.to_string())?;
        }
        window.center().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn quit_app(state: tauri::State<'_, Arc<Shared>>) {
    QUITTING.store(true, Ordering::SeqCst);
    // Движок останавливается вместе с процессом, но флаг честно гасим:
    // иначе статус до закрытия окна показывал бы «работает».
    state.set_engine_running(false);
    quit_now();
}

/// Выход без аварии.
///
/// При завершении AppKit освобождает Metal-ресурсы audio.cpp, а ggml на этом
/// падает с GGML_ASSERT: процесс умирает с backtrace и macOS показывает
/// «приложение завершилось аварийно». Модели живут в потоках движка и TTS и
/// не успевают освободиться к моменту выхода. Поэтому выходим через _exit:
/// без рантаймовых деструкторов, буферы освободит ОС.
fn quit_now() -> ! {
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    // SAFETY: _exit из libc — стандартная точка входа, сигнатура без
    // указателей.
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    // SAFETY: выход из процесса без раскрутки стека: деструкторы не
    // выполняются, буферы освобождает ОС (так и задумано).
    unsafe { _exit(0) }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Окружение и прогрев — до окна: пути, настройки и база приложений нужны
    // движку с самого старта.
    jarvis_core::init_tuning();
    jarvis_core::paths::bootstrap_home();
    jarvis_core::warm_startup();
    jarvis_core::commands::provision_default_config();
    set_agent_cwd();

    // Канал событий создаём первым: он нужен и плееру озвучки, и движку, и
    // насосу, который перекладывает события в вебвью.
    let (events_tx, events_rx) = channel::<JarvisEvent>();

    // Ресурсы приложения (конфиг команд, звуки, ассеты) едут в бандле и
    // распаковываются в каталог данных при первом запуске. Без них
    // голосовые команды не знают своих триггеров, а рингтоны молчат.
    let resource_dir = jarvis_core::provision::resource_dir();
    jarvis_core::provision::provision_data(&events_tx, resource_dir.as_deref());

    // Журнал ядра — в шину событий: сообщения видны в интерфейсе, а не
    // теряются в stderr.
    let log_tx = events_tx.clone();
    jarvis_core::logging::set_sink(Box::new(move |level, message| {
        let message = message.to_string();
        let _ = log_tx.send(match level {
            jarvis_core::logging::Level::Error => JarvisEvent::Error { message },
            jarvis_core::logging::Level::Info | jarvis_core::logging::Level::Warn => {
                JarvisEvent::Log { message }
            }
        });
    }));

    // Состояния, которые плеер и движок делят между собой.
    let shared_tts = Arc::new(SharedTtsState::new());
    let tts_failed = Arc::new(AtomicBool::new(false));
    let is_speaking = Arc::new(AtomicBool::new(false));
    let stop_audio_flag = Arc::new(AtomicBool::new(false));
    let shared_llm = Arc::new(SharedLlmState::new());

    let settings = Arc::new(RwLock::new(
        Settings::load(&jarvis_core::paths::settings_file()).unwrap_or_else(|e| {
            eprintln!("⚠️ {e:#}; использую настройки по умолчанию");
            Settings::default()
        }),
    ));
    settings.read().unwrap_or_else(|e| e.into_inner()).apply();

    // Плеер озвучки: через его канал движок и интерфейс отправляют фразы.
    let audio_tx = tts::spawn_audio_player(
        events_tx.clone(),
        Arc::clone(&shared_tts),
        Arc::clone(&tts_failed),
        Arc::clone(&is_speaking),
        Arc::clone(&stop_audio_flag),
    );
    tts::prune_tts_cache();

    let shared = Shared::new(
        audio_tx,
        shared_tts,
        tts_failed,
        is_speaking,
        stop_audio_flag,
        shared_llm,
        settings,
        events_tx,
        events_rx,
    );

    let engine_shared = Arc::clone(&shared);
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        show_main(app);
                        emit_to_ui(app, "hotkey");
                    }
                })
                .build(),
        )
        .manage(WindowKeeper::default())
        .manage(PttState::default())
        .manage(Arc::clone(&shared))
        .invoke_handler(tauri::generate_handler![
            app_info,
            status,
            get_settings,
            save_settings,
            subscribe_events,
            cloud_models,
            set_paused,
            stop_speech,
            send_chat,
            ptt_start,
            ptt_stop,
            ptt_cancel,
            resolve_choice,
            telegram_chats,
            models_status,
            model_download,
            model_remove,
            tasks_list,
            task_add,
            task_set_done,
            task_remove,
            timers_list,
            timer_start,
            timer_cancel,
            activity_load,
            activity_clear,
            open_models_dir,
            open_external,
            set_mini_mode,
            quit_app
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            // Насос: единственный путь из ядра в вебвью.
            bridge::spawn_pump(handle.clone(), Arc::clone(&engine_shared));

            // Движок: полный голосовой конвейер (микрофон, wake-слово,
            // локальные модели). JARVIS_NO_ENGINE=1 — только интерфейс, без
            // нагрузки на CPU.
            if std::env::var_os("JARVIS_NO_ENGINE").is_none() {
                bridge::spawn_engine(&engine_shared);
            }

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
            }

            let show = MenuItem::with_id(app, "show", "Показать J.A.R.V.I.S", true, None::<&str>)?;
            let mini = MenuItem::with_id(app, "mini", "Мини-режим", true, None::<&str>)?;
            let pause = MenuItem::with_id(app, "pause", "Пауза / Продолжить", true, None::<&str>)?;
            let settings = MenuItem::with_id(app, "settings", "Настройки", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Выйти", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &mini, &pause, &settings, &quit])?;

            TrayIconBuilder::with_id("jarvis-tray")
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_main(app),
                    "mini" => {
                        show_main(app);
                        emit_to_ui(app, "tray-mini");
                    }
                    "pause" => emit_to_ui(app, "tray-pause"),
                    "settings" => {
                        show_main(app);
                        emit_to_ui(app, "tray-settings");
                    }
                    "quit" => {
                        QUITTING.store(true, Ordering::SeqCst);
                        quit_now();
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            if let Err(error) = handle.global_shortcut().register("Alt+Space") {
                eprintln!("⚠️ Глобальный хоткей Alt+Space не зарегистрирован: {error}");
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && !QUITTING.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("ошибка запуска Tauri")
        .run(|_app, event| {
            // Выход по Cmd+Q на macOS идёт через NSApplication terminate:
            // освобождение Metal-ресурсов ggml падает с GGML_ASSERT.
            // Перехватываем запрос на выход и завершаем процесс напрямую.
            if let tauri::RunEvent::ExitRequested { .. } = event {
                quit_now();
            }
        });
}

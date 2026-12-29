//! Мост между GPUI-интерфейсом и `jarvis-core`.
//!
//! Здесь живёт всё, что нельзя держать в экранах: общее состояние движка,
//! запуск голосового конвейера, насос событий в канал интерфейса и
//! действия, которые экраны вызывают по нажатию.

use crate::activity::{self, ActivityEntry};
use jarvis_core::commands::CommandsConfig;
use jarvis_core::engine::{EngineHandles, run_engine};
use jarvis_core::events::{JarvisEvent, TimerKind};
use jarvis_core::llm::catalog::Runtime;
use jarvis_core::llm::{ChatTurn, SharedLlmState};
use jarvis_core::paths;
use jarvis_core::settings::{Settings, UiSettings};
use jarvis_core::stt::Stt;
use jarvis_core::tts::AudioMessage;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// Доступ к настройкам движка: снимок и замена — только через методы.
pub type SettingsHandle = Arc<RwLock<Settings>>;

/// Доступ к списку команд.
pub type CommandsHandle = Arc<RwLock<CommandsConfig>>;

type SpeakerSender = std::sync::mpsc::SyncSender<jarvis_core::speaker::SpeakerQuery>;

/// Общее состояние движка и интерфейса.
pub struct Shared {
    commands: CommandsHandle,
    settings: SettingsHandle,
    shared_tts: Arc<jarvis_core::tts::SharedTtsState>,
    tts_failed: Arc<AtomicBool>,
    shared_llm: Arc<SharedLlmState>,
    is_speaking: Arc<AtomicBool>,
    stop_audio_flag: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    wakeword_reload: Arc<AtomicBool>,
    llm_cancel: Arc<AtomicBool>,
    chat_history: Arc<Mutex<Vec<ChatTurn>>>,
    engine_running: Arc<AtomicBool>,
    speaker_invalidate: Arc<AtomicBool>,
    speaker_tx: std::sync::OnceLock<SpeakerSender>,
    audio_tx: Sender<AudioMessage>,
    events_tx: Sender<JarvisEvent>,
    events_rx: Mutex<Receiver<JarvisEvent>>,
    timer_totals: Arc<Mutex<HashMap<u64, u64>>>,
}

impl Shared {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        audio_tx: Sender<AudioMessage>,
        shared_tts: Arc<jarvis_core::tts::SharedTtsState>,
        tts_failed: Arc<AtomicBool>,
        is_speaking: Arc<AtomicBool>,
        stop_audio_flag: Arc<AtomicBool>,
        shared_llm: Arc<SharedLlmState>,
        settings: Arc<RwLock<Settings>>,
        events_tx: Sender<JarvisEvent>,
        events_rx: Receiver<JarvisEvent>,
    ) -> Arc<Self> {
        let commands = CommandsConfig::load(&paths::commands_file()).unwrap_or_else(|e| {
            eprintln!("⚠️ {e:#}; использую пустой список команд");
            CommandsConfig::default()
        });
        commands.apply_ringtones();

        Arc::new(Self {
            commands: Arc::new(RwLock::new(commands)),
            settings,
            shared_tts,
            tts_failed,
            shared_llm,
            is_speaking,
            stop_audio_flag,
            paused: Arc::new(AtomicBool::new(false)),
            wakeword_reload: Arc::new(AtomicBool::new(false)),
            llm_cancel: Arc::new(AtomicBool::new(false)),
            chat_history: Arc::new(Mutex::new(Vec::new())),
            engine_running: Arc::new(AtomicBool::new(false)),
            speaker_invalidate: Arc::new(AtomicBool::new(false)),
            speaker_tx: std::sync::OnceLock::new(),
            audio_tx,
            events_tx,
            events_rx: Mutex::new(events_rx),
            timer_totals: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Статус мозга: "ready" | "loading" | "missing" | "failed" | "offline".
    pub fn llm_status(&self) -> String {
        if self.shared_llm.missing.load(Ordering::SeqCst) {
            "missing".into()
        } else if self.shared_llm.failed.load(Ordering::SeqCst) {
            "failed".into()
        } else if self.shared_llm.ready.load(Ordering::SeqCst) {
            "ready".into()
        } else if self.engine_running.load(Ordering::SeqCst) {
            "loading".into()
        } else {
            "offline".into()
        }
    }

    pub fn engine_running(&self) -> bool {
        self.engine_running.load(Ordering::SeqCst)
    }

    fn engine_failed(&self, message: String) {
        self.engine_running.store(false, Ordering::SeqCst);
        self.send_event(JarvisEvent::Error { message });
    }

    fn run_voice_loop(&self, model: Stt, handles: EngineHandles) {
        self.engine_running.store(true, Ordering::SeqCst);
        if let Err(e) = run_engine(model, handles) {
            eprintln!("❌ Движок остановился: {e:#}");
            self.engine_failed(format!("Движок остановился: {e:#}"));
        }
    }

    fn shutdown(&self) {
        self.engine_running.store(false, Ordering::SeqCst);
        self.stop_speech();
    }

    fn register_speaker(&self, sender: &SpeakerSender) -> Result<(), String> {
        self.speaker_tx
            .set(sender.clone())
            .map_err(|_| "Проверка голоса уже запущена".into())
    }

    pub fn speaker_queries(&self) -> Result<SpeakerSender, String> {
        self.speaker_tx
            .get()
            .cloned()
            .ok_or_else(|| "Проверка голоса ещё не готова".into())
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn toggle_pause(&self) -> bool {
        !self.paused.fetch_xor(true, Ordering::SeqCst)
    }

    pub fn speaking(&self) -> bool {
        self.is_speaking.load(Ordering::SeqCst)
    }

    pub fn stop_audio(&self) {
        self.stop_audio_flag.store(true, Ordering::SeqCst);
    }

    pub fn cancel_llm(&self) {
        self.llm_cancel.store(true, Ordering::SeqCst);
    }

    pub fn request_wakeword_reload(&self) {
        self.wakeword_reload.store(true, Ordering::SeqCst);
    }

    pub fn settings(&self) -> SettingsHandle {
        self.settings.clone()
    }

    pub fn replace_settings(&self, next: Settings) {
        let mut guard = self.settings.write().unwrap_or_else(|e| e.into_inner());
        *guard = next;
    }

    pub fn commands(&self) -> CommandsHandle {
        self.commands.clone()
    }

    pub fn replace_commands(&self, next: CommandsConfig) {
        let mut guard = self.commands.write().unwrap_or_else(|e| e.into_inner());
        *guard = next;
    }

    pub fn llm_state(&self) -> Arc<SharedLlmState> {
        self.shared_llm.clone()
    }

    pub fn tts_state(&self) -> Arc<jarvis_core::tts::SharedTtsState> {
        self.shared_tts.clone()
    }

    pub fn tts_failed(&self) -> Arc<AtomicBool> {
        self.tts_failed.clone()
    }

    pub fn chat_history(&self) -> Arc<Mutex<Vec<ChatTurn>>> {
        self.chat_history.clone()
    }

    pub fn events(&self) -> Sender<JarvisEvent> {
        self.events_tx.clone()
    }

    pub fn audio(&self) -> Sender<AudioMessage> {
        self.audio_tx.clone()
    }

    pub fn speaking_flag(&self) -> Arc<AtomicBool> {
        self.is_speaking.clone()
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop_audio_flag.clone()
    }

    pub fn paused_flag(&self) -> Arc<AtomicBool> {
        self.paused.clone()
    }

    pub fn wakeword_flag(&self) -> Arc<AtomicBool> {
        self.wakeword_reload.clone()
    }

    pub fn llm_cancel_flag(&self) -> Arc<AtomicBool> {
        self.llm_cancel.clone()
    }

    pub fn speaker_flag(&self) -> Arc<AtomicBool> {
        self.speaker_invalidate.clone()
    }

    pub fn send_event(&self, event: JarvisEvent) {
        let _ = self.events_tx.send(event);
    }

    pub fn send_audio(&self, message: AudioMessage) {
        let _ = self.audio_tx.send(message);
    }

    pub fn tts_ready(&self) -> bool {
        self.shared_tts
            .tts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    pub fn timer_total(&self, id: u64) -> Option<u64> {
        self.timer_totals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .copied()
    }

    pub fn remember_timer(&self, id: u64, seconds: u64) {
        self.timer_totals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, seconds);
    }

    pub fn poll_event(&self, timeout: Duration) -> EventPoll {
        let rx = self.events_rx.lock().unwrap_or_else(|e| e.into_inner());
        match rx.recv_timeout(timeout) {
            Ok(event) => EventPoll::Event(event),
            Err(RecvTimeoutError::Timeout) => EventPoll::Empty,
            Err(RecvTimeoutError::Disconnected) => EventPoll::Closed,
        }
    }

    /// Остановить озвучку: обрывает и генерацию, и звук.
    pub fn stop_speech(&self) {
        self.stop_audio();
        jarvis_core::llm::cancel_all();
        self.send_audio(AudioMessage::Stop);
    }

    /// Перезагрузить модель без перезапуска приложения.
    pub fn llm_reload(&self) {
        let llm = Arc::clone(&self.shared_llm);
        let events = self.events_tx.clone();
        jarvis_core::llm::reload_llm(&llm, &events);
    }
}

/// Что пришло из шины событий.
pub enum EventPoll {
    Event(JarvisEvent),
    Empty,
    Closed,
}

// --- Сообщения фоновых действий в интерфейс --------------------------------

/// Итог фонового действия, который интерфейс разбирает в своём цикле.
pub enum UiMessage {
    MicStarted(Result<String, String>),
    Event(JarvisEvent),
    Activity(ActivityEntry),
    ModelsLoaded {
        seq: u64,
        models: Vec<ModelCardDto>,
    },
    ModelProgress {
        name: String,
        percent: u8,
    },
    ModelFinished {
        name: String,
        result: Result<(), String>,
    },
    CloudModels {
        seq: u64,
        result: Result<Vec<String>, String>,
    },
    VoiceChecked,
    SettingsSaved(Result<Box<UiSettings>, String>),
    ActivityCleared,
    PluginsLoaded(Vec<PluginDto>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

/// Снимок состояния для статус-бара и экрана «Ядро».
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDto {
    pub engine_running: bool,
    pub paused: bool,
    pub llm_status: String,
    pub tts_ready: bool,
    pub cwd: String,
    pub llm_backend: Option<String>,
    pub llm_preset: Option<String>,
    pub llm_model: Option<String>,
    pub wake_word: String,
    pub mic_granted: bool,
    pub push_to_talk: bool,
}

pub use jarvis_core::settings::UiSettings as SettingsDto;

/// Карточка модели в менеджере моделей.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCardDto {
    pub name: String,
    pub title: String,
    /// "llm".
    pub role: String,
    pub installed: bool,
    pub size_mb: u64,
    pub path: Option<String>,
    pub note: Option<String>,
}

/// Чат Telegram.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramChatDto {
    pub name: String,
    pub username: Option<String>,
    pub chat_id: i64,
    pub allowed: bool,
    pub blocked: bool,
    pub is_channel: bool,
    pub last_seen: i64,
}

/// Задача из задачника.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDto {
    pub id: usize,
    pub text: String,
    pub done: bool,
}

/// Активный таймер.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerDto {
    pub id: u64,
    pub label: String,
    pub remaining_secs: u64,
    pub total_secs: Option<u64>,
    pub kind: String,
    pub ringing: bool,
}

/// Задача планировщика.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDto {
    pub id: u64,
    pub prompt: String,
    pub when: String,
    pub enabled: bool,
    pub last_run: Option<u64>,
}

/// Плагин Spark.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDto {
    pub tool: String,
    pub name: String,
    pub description: String,
    pub args_hint: String,
    pub source: String,
    pub error: Option<String>,
    pub capabilities: Vec<String>,
}

/// Разрешение системы.
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionDto {
    pub id: String,
    pub title: String,
    pub granted: bool,
    pub purpose: String,
    pub remedy: String,
    pub settings_url: Option<String>,
}

/// Состояние ядра и канал обновлений интерфейса.
pub struct Backend {
    catalog_seq: std::sync::atomic::AtomicU64,
    shared: Arc<Shared>,
    tx: Sender<UiMessage>,
    rx: Mutex<Receiver<UiMessage>>,
}

impl Backend {
    /// Поднять ядро и вернуть канал обновлений интерфейса.
    pub fn init() -> Self {
        eprintln!("[Jarvis] backend startup");
        jarvis_core::warm_startup();
        jarvis_core::commands::provision_default_config();
        set_agent_cwd();

        let (events_tx, events_rx) = channel::<JarvisEvent>();
        let resource_dir = jarvis_core::provision::resource_dir();
        jarvis_core::provision::provision_data(&events_tx, resource_dir.as_deref());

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

        let shared_tts = Arc::new(jarvis_core::tts::SharedTtsState::new());
        shared_tts.defer_speech();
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

        eprintln!("[Jarvis] audio player");
        let audio_tx = jarvis_core::tts::spawn_audio_player(
            events_tx.clone(),
            Arc::clone(&shared_tts),
            Arc::clone(&tts_failed),
            Arc::clone(&is_speaking),
            Arc::clone(&stop_audio_flag),
        );
        std::thread::spawn(jarvis_core::tts::prune_tts_cache);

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

        let (tx, rx) = channel::<UiMessage>();
        spawn_pump(Arc::clone(&shared), tx.clone());

        if std::env::var_os("JARVIS_NO_ENGINE").is_none() {
            eprintln!("[Jarvis] voice engine");
            spawn_engine(&shared, tx.clone());
        } else {
            if tx.send(UiMessage::VoiceChecked).is_err() {
                eprintln!("Интерфейс закрыт");
            }
        }

        eprintln!("[Jarvis] backend ready");
        Self {
            shared,
            catalog_seq: Default::default(),
            tx,
            rx: Mutex::new(rx),
        }
    }

    pub fn speaking(&self) -> bool {
        self.shared.speaking()
    }
    pub fn stop_speech(&self) {
        self.shared.stop_speech();
    }
    pub fn cancel_llm(&self) {
        self.shared.cancel_llm();
    }
    pub fn llm_reload(&self) {
        self.shared.llm_reload();
    }
    pub fn resume(&self) {
        self.shared.resume();
    }
    pub fn paused(&self) -> bool {
        self.shared.paused()
    }
    pub fn toggle_pause(&self) -> bool {
        self.shared.toggle_pause()
    }

    pub fn shared_handle(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    pub fn is_current_catalog(&self, seq: u64) -> bool {
        self.catalog_seq.load(Ordering::Relaxed) == seq
    }

    pub fn refresh_models(&self) {
        let tx = self.sender();
        let seq = self
            .catalog_seq
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        std::thread::spawn(move || {
            let _ = tx.send(UiMessage::ModelsLoaded {
                seq,
                models: models_status(),
            });
        });
    }

    pub fn sender(&self) -> Sender<UiMessage> {
        self.tx.clone()
    }

    /// Забрать накопленные сообщения, не блокируя поток интерфейса.
    pub fn drain(&self) -> Vec<UiMessage> {
        let rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        while let Ok(message) = rx.try_recv() {
            out.push(message);
        }
        out
    }

    /// Статус для статус-бара.
    pub fn status(&self) -> StatusDto {
        read_status(&self.shared)
    }

    pub fn settings_dto(&self) -> UiSettings {
        self.shared
            .settings()
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .to_ui()
    }
}

/// Снимок состояния: те же поля, что отдаёт команда `status`.
pub fn read_status(shared: &Shared) -> StatusDto {
    let active = jarvis_core::llm::active_backend(&shared.llm_state());
    let mic = mic_granted();
    StatusDto {
        engine_running: shared.engine_running(),
        paused: shared.paused(),
        llm_status: shared.llm_status(),
        tts_ready: shared.tts_ready(),
        cwd: jarvis_core::tools::cwd(),
        llm_backend: active.as_ref().map(|b| b.backend.clone()),
        llm_preset: active
            .as_ref()
            .map(|b| b.preset.clone())
            .filter(|p| !p.is_empty()),
        llm_model: active.as_ref().map(|b| b.model.clone()),
        wake_word: shared
            .settings()
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .wake_word
            .clone(),
        mic_granted: mic,
        push_to_talk: mic && shared.tts_ready(),
    }
}

/// Рабочая директория агента — домашний каталог пользователя.
fn set_agent_cwd() {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .or_else(|| Some(paths::app_data_dir().into_os_string()));
    if let Some(home) = home {
        jarvis_core::tools::set_cwd(&home.to_string_lossy());
    }
}

/// Насос событий: единственный путь из ядра в интерфейс.
pub fn spawn_pump(shared: Arc<Shared>, tx: Sender<UiMessage>) {
    std::thread::Builder::new()
        .name("Jarvis Events".into())
        .spawn(move || {
            loop {
                let event = match shared.poll_event(Duration::from_millis(200)) {
                    EventPoll::Event(event) => event,
                    EventPoll::Empty => continue,
                    EventPoll::Closed => break,
                };

                if let JarvisEvent::TimerStarted { id, seconds, .. } = &event {
                    shared.remember_timer(*id, *seconds);
                }

                let entry = activity::entry_from_event(&event);
                let _ = tx.send(UiMessage::Event(event));

                if let Some(entry) = entry {
                    activity::append(&entry);
                    let _ = tx.send(UiMessage::Activity(entry));
                }
            }
        })
        .expect("Jarvis Events worker");
}

/// Запустить движок: микрофон, wake-слово, модели и голосовой цикл.
fn spawn_engine(shared: &Arc<Shared>, tx: Sender<UiMessage>) {
    let shared_engine = Arc::clone(shared);

    jarvis_core::commands::spawn_config_watcher(paths::commands_file(), shared_engine.commands());
    let llm_for_watcher = shared_engine.llm_state();
    let events_for_watcher = shared_engine.events();
    jarvis_core::settings::spawn_settings_watcher_with(
        paths::settings_file(),
        shared_engine.settings(),
        move |_| {
            jarvis_core::llm::reload_llm(&llm_for_watcher, &events_for_watcher);
        },
    );

    std::thread::Builder::new()
        .name("Jarvis Voice".into())
        .spawn(move || {
            if let Ok(cfg) = CommandsConfig::load(&paths::commands_file()) {
                cfg.apply_ringtones();
                shared_engine.replace_commands(cfg);
            }
            if let Ok(s) = Settings::load(&paths::settings_file()) {
                s.apply();
                shared_engine.replace_settings(s);
            }

            paths::migrate_models();
            jarvis_core::llm::spawn_llm_loader(&shared_engine.llm_state(), &shared_engine.events());
            match jarvis_core::model_fetch::voice_verified() {
                Ok(true) => {
                    if let Err(message) = start_voice(&shared_engine) {
                        shared_engine.engine_failed(message);
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    shared_engine.engine_failed(format!("Не удалось проверить Jarvis Voice: {e:#}"))
                }
            }
            if tx.send(UiMessage::VoiceChecked).is_err() {
                return;
            }
            // Installation publishes the engine and wakes this worker. No polling or auto-download.
            let tts = shared_engine.tts_state();
            let slot = tts.tts.lock().unwrap_or_else(|e| e.into_inner());
            drop(
                tts.condvar
                    .wait_while(slot, |v| v.is_none())
                    .unwrap_or_else(|e| e.into_inner()),
            );
            let settings_handle = shared_engine.settings();
            let speaker_filter_on = settings_handle
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .speaker_filter;
            let speaker_gate = if speaker_filter_on {
                jarvis_core::speaker::load_gate(&shared_engine.events())
            } else {
                None
            };
            let (speaker_tx, speaker_rx) = jarvis_core::speaker::spawn_speaker_worker(
                speaker_gate,
                shared_engine.speaker_flag(),
            );
            if let Err(message) = shared_engine.register_speaker(&speaker_tx) {
                shared_engine.send_event(JarvisEvent::Error { message });
                return;
            }
            if speaker_filter_on {
                let _ = speaker_tx.send(jarvis_core::speaker::SpeakerQuery::Rebuild);
            }

            let models_dir = paths::models_dir();

            let model = loop {
                match Stt::load(&models_dir) {
                    Ok(model) => break model,
                    Err(e) => {
                        let gguf = jarvis_core::asr::audiocpp::gguf_path(&models_dir);
                        if !gguf.exists() {
                            shared_engine.send_event(JarvisEvent::Log {
                                message: "Проверьте Jarvis Voice в настройках".into(),
                            });
                            std::thread::sleep(Duration::from_secs(3));
                            continue;
                        }
                        shared_engine.engine_failed(format!("Распознавание не работает: {e:#}"));
                        std::thread::sleep(Duration::from_secs(5));
                    }
                }
            };

            let handles = EngineHandles {
                shared_tts: shared_engine.tts_state(),
                commands: shared_engine.commands(),
                settings: shared_engine.settings(),
                audio_tx: shared_engine.audio(),
                is_speaking: shared_engine.speaking_flag(),
                stop_audio_flag: shared_engine.stop_flag(),
                paused: shared_engine.paused_flag(),
                wakeword_reload: shared_engine.wakeword_flag(),
                llm_cancel: shared_engine.llm_cancel_flag(),
                llm_history: shared_engine.chat_history(),
                llm: shared_engine.llm_state(),
                events: shared_engine.events(),
                speaker_tx,
                speaker_rx,
            };

            shared_engine.run_voice_loop(model, handles);
        })
        .expect("Jarvis Voice worker");
}

/// Доступ к микрофону разрешён?
pub fn mic_granted() -> bool {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        jarvis_core::mic_access::authorized().unwrap_or(true)
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        true
    }
}

// --- Действия -------------------------------------------------------------

/// Сохранить настройки: на диск, в живое состояние и в подсистемы.
pub fn save_settings(shared: &Shared, dto: SettingsDto) -> Result<SettingsDto, String> {
    let current = shared
        .settings()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let mut next = current.clone();
    next.apply_ui(&dto);

    let wake_changed = current.wake_word != next.wake_word;
    let llm_changed = current.llm_backend != next.llm_backend
        || current.llm_model != next.llm_model
        || current.api_preset != next.api_preset
        || current.api_base_url != next.api_base_url
        || current.api_key != next.api_key
        || current.api_model != next.api_model
        || current.api_scope != next.api_scope
        || current.api_folder_id != next.api_folder_id;

    if next.llm_backend == "api" && next.has_api_key() {
        let wanted = next.api_model.clone();
        if let Some(pick) = next.resolve_cloud_model()
            && pick != wanted
        {
            next.set_api_model(&pick);
        }
    }

    next.save(&paths::settings_file())
        .map_err(|e| format!("Не сохранил настройки: {e:#}"))?;
    if current.llm_backend != next.llm_backend
        || current.api_base_url != next.api_base_url
        || current.api_model != next.api_model
        || current.api_preset != next.api_preset
        || current.api_key != next.api_key
        || current.api_scope != next.api_scope
        || current.api_folder_id != next.api_folder_id
    {
        jarvis_core::dive::disconnect_cloud()?;
    }
    next.apply();
    let snapshot = next.to_ui();
    shared.replace_settings(next);

    if wake_changed {
        shared.request_wakeword_reload();
    }
    if llm_changed {
        shared.llm_reload();
    }
    Ok(snapshot)
}

/// Сохранить настройки в фоне (проверка облачной модели ходит в сеть).
pub fn save_settings_async(backend: &Backend, dto: SettingsDto) {
    let shared = backend.shared_handle();
    let tx = backend.sender();
    std::thread::spawn(move || {
        let result = save_settings(&shared, dto);
        let _ = tx.send(UiMessage::SettingsSaved(result.map(Box::new)));
    });
}

/// Список моделей облачного провайдера по ещё не сохранённым настройкам.
pub fn list_cloud_models(
    preset: &str,
    base_url: &str,
    key: &str,
    scope: &str,
    folder_id: &str,
) -> Result<Vec<String>, String> {
    let preset =
        jarvis_core::llm::config::normalize_preset(preset).map_err(|e| format!("{e:#}"))?;
    jarvis_core::llm::api_models::list_models(&preset, base_url, key, scope, folder_id)
        .map(|models| models.into_iter().map(|model| model.id).collect())
        .map_err(|e| format!("{e:#}"))
}

pub fn list_cloud_models_async(
    backend: &Backend,
    seq: u64,
    preset: String,
    base_url: String,
    key: String,
    scope: String,
    folder_id: String,
) {
    let tx = backend.sender();
    std::thread::spawn(move || {
        let result = list_cloud_models(&preset, &base_url, &key, &scope, &folder_id);
        let _ = tx.send(UiMessage::CloudModels { seq, result });
    });
}

impl Backend {
    /// Текстовая реплика в тот же конвейер, что и голосовой транскрипт.
    pub fn local_answer(&self, text: String, speak: bool) {
        if speak {
            self.shared
                .send_audio(AudioMessage::SynthesizeAndPlay(text.clone()));
        }
        self.shared.send_event(JarvisEvent::LlmDone { text });
    }

    pub fn send_chat(&self, text: &str) {
        let prompt = text.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let entry = activity::entry("user", Some("Команда".into()), prompt.clone(), None, None);
        activity::append(&entry);
        let _ = self.sender().send(UiMessage::Activity(entry));
        ask_llm(&self.shared, prompt);
    }
}

/// Отдать фразу в конвейер ядра. У каждого запроса свой токен отмены.
pub fn ask_llm(shared: &Shared, prompt: String) {
    jarvis_core::dive::begin_local_turn(&prompt);
    shared.cancel_llm();
    jarvis_core::llm::new_request();
    jarvis_core::llm::cancel_all();
    if jarvis_core::core::batch::dispatch(
        &prompt,
        shared.llm_state(),
        shared.chat_history(),
        shared.audio(),
        shared.events(),
        shared.stop_flag(),
    )
    .is_some()
    {
        return;
    }
    if let Some(_worker) =
        jarvis_core::dive::start(&prompt, shared.audio(), shared.events(), shared.llm_state())
    {
        return;
    }

    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(_worker) = jarvis_core::dive::start_screen_dialog(
        &prompt,
        shared.audio(),
        shared.events(),
        shared.llm_state(),
    ) {
        return;
    }
    let cancel_id = jarvis_core::llm::register_cancel(Arc::clone(&cancel));

    let llm = shared.llm_state();
    let history = shared.chat_history();
    let audio_tx = shared.audio();
    let events = shared.events();

    std::thread::spawn(move || {
        if let Some(handle) = jarvis_core::agent_loop::ask(
            llm,
            jarvis_core::llm::CHAT_SYSTEM_PROMPT,
            prompt,
            history,
            audio_tx,
            events,
            Arc::clone(&cancel),
        ) {
            let _ = handle.join();
        }
        jarvis_core::llm::unregister_cancel(cancel_id);
    });
}

impl Backend {
    /// Разрешить или отменить ожидающий выбор.
    pub fn resolve_choice(&self, choice_id: u64, index: Option<u64>) -> Result<(), String> {
        let events = self.shared.events();
        match index {
            Some(index) => {
                std::thread::spawn(move || {
                    match jarvis_core::choice::resolve_index(choice_id, index as usize) {
                        Ok(speech) => {
                            let _ = events.send(JarvisEvent::ActionResult {
                                ok: true,
                                summary: speech,
                            });
                        }
                        Err(e) => {
                            let _ = events.send(JarvisEvent::Error { message: e });
                        }
                    }
                });
            }
            None => {
                jarvis_core::choice::expire();
                let _ = events.send(JarvisEvent::ChoiceResolved {
                    choice_id,
                    index: None,
                    label: None,
                });
            }
        }
        Ok(())
    }
}

/// Чаты, которые писали боту, и их положение в списках.
pub fn telegram_chats() -> Vec<TelegramChatDto> {
    let (allowed, blocked) = jarvis_core::telegram_api::chat_policy();
    let mut out: Vec<TelegramChatDto> = jarvis_core::telegram_api::load_seen_chats()
        .into_iter()
        .map(|chat| TelegramChatDto {
            name: chat.name,
            username: chat.username,
            chat_id: chat.chat_id,
            allowed: allowed.contains(&chat.chat_id),
            blocked: blocked.contains(&chat.chat_id),
            is_channel: chat.is_channel,
            last_seen: chat.last_seen,
        })
        .collect();
    for chat_id in allowed.iter().chain(blocked.iter()) {
        if out.iter().any(|c| c.chat_id == *chat_id) {
            continue;
        }
        out.push(TelegramChatDto {
            name: String::new(),
            username: None,
            chat_id: *chat_id,
            allowed: allowed.contains(chat_id),
            blocked: blocked.contains(chat_id),
            is_channel: false,
            last_seen: 0,
        });
    }
    out
}

/// Карточки моделей для менеджера моделей.
pub fn models_status() -> Vec<ModelCardDto> {
    let models_dir = paths::models_dir();
    let mut out = Vec::new();

    for model in jarvis_core::llm::catalog::MODELS {
        let (installed, size_mb, path) = match model.runtime {
            Runtime::Burn => {
                let dir = models_dir.join(model.name);
                let ready = jarvis_core::model_fetch::qwen35_ready(&dir);
                (ready, ready.then(|| dir_size_mb(&dir)), Some(dir))
            }
            Runtime::Uzu => {
                let dir = jarvis_core::llm::uzu_backend::mirai_model_dir_by_name(model.name);
                (dir.is_some(), dir.as_deref().map(dir_size_mb), dir)
            }
        };
        out.push(ModelCardDto {
            name: model.name.to_string(),
            title: model.title.to_string(),
            role: "llm".into(),
            installed,
            size_mb: size_mb.unwrap_or(model.size_mb),
            path: path.map(|p| p.display().to_string()),
            note: Some(model.runtime.note().to_string()),
        });
    }

    if let Ok(entries) = std::fs::read_dir(&models_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if matches!(
                name,
                "qwen3.5-0.8b"
                    | "gigaedge-tts"
                    | "giga-embeddings"
                    | "speakrs"
                    | "audiocpp"
                    | "gigaam"
                    | "uzu"
            ) {
                continue;
            }
            if !name.starts_with('.')
                && jarvis_core::llm::catalog::model_by_name(name).is_none()
                && path.join("config.json").is_file()
                && path.join("tokenizer.json").is_file()
            {
                out.push(ModelCardDto {
                    name: name.to_string(),
                    title: name.to_string(),
                    role: "llm".into(),
                    installed: true,
                    size_mb: dir_size_mb(&path),
                    path: Some(path.display().to_string()),
                    note: Some("модель из каталога models".into()),
                });
            }
        }
    }

    out
}

pub const VOICE: &str = "jarvis-voice";

fn start_voice(shared: &Shared) -> Result<(), String> {
    jarvis_core::tts::ensure_tts_loaded(&shared.tts_state(), &shared.tts_failed())
        .map_err(|e| format!("Не удалось запустить Jarvis Voice: {e:#}"))
}

fn fetch_model(name: &str, progress: &mut dyn FnMut(u8)) -> Result<(), String> {
    use jarvis_core::{llm, model_fetch as fetch};
    let m = llm::catalog::model_by_name(name).ok_or("Модель отсутствует в каталоге")?;
    let result = match m.runtime {
        Runtime::Burn => {
            fetch::ensure_burn_model_with_progress(&paths::models_dir().join(name), name, progress)
        }
        Runtime::Uzu => llm::uzu_backend::download_mirai_model(name, progress),
    };
    result.map_err(|e| format!("{e:#}"))?;
    if !models_status()
        .iter()
        .any(|m| m.name == name && m.installed)
    {
        return Err("Не удалось подтвердить наличие всех файлов модели.".into());
    }
    Ok(())
}

pub fn download_model(backend: &Backend, name: &str) -> Result<(), String> {
    let name = name.to_owned();
    let shared = backend.shared_handle();
    let tx = backend.sender();
    let original = backend.settings_dto();
    let original = (original.llm_source, original.llm_local_model);
    std::thread::Builder::new()
        .name("Jarvis Models".into())
        .spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                    let mut last = None;
                    let mut report = |p: u8| {
                        let pct = p.min(99);
                        if last != Some(pct) {
                            last = Some(pct);
                            let _ = tx.send(UiMessage::ModelProgress {
                                name: name.clone(),
                                percent: pct,
                            });
                        }
                    };
                    if name == VOICE {
                        jarvis_core::model_fetch::ensure_voice(&mut report)
                            .map_err(|e| format!("{e:#}"))?;
                        return start_voice(&shared);
                    }
                    fetch_model(&name, &mut report)?;
                    if let Some(model) = jarvis_core::llm::catalog::model_by_name(&name) {
                        let handle = shared.settings();
                        let mut guard = handle.write().unwrap_or_else(|e| e.into_inner());
                        let current = guard.to_ui();
                        // Respect any explicit change made while this transfer was running.
                        if (current.llm_source, current.llm_local_model) == original {
                            let mut next = guard.clone();
                            next.use_model(&name, model.runtime.id());
                            next.save(&paths::settings_file()).map_err(|e| {
                                format!("Файлы установлены, но выбор модели не сохранён. {e:#}")
                            })?;
                            next.apply();
                            *guard = next;
                            drop(guard);
                            shared.llm_reload();
                        }
                    }
                    Ok(())
                }))
                .unwrap_or_else(|_| Err("Загрузчик остановился. Повторите попытку.".into()));
            let _ = tx.send(UiMessage::ModelFinished { name, result });
        })
        .map_err(|e| format!("Не удалось запустить загрузку. {e}"))?;
    Ok(())
}

/// Only optional language models can be removed from the catalog.
pub fn remove_model(name: &str) -> Result<(), String> {
    let name = name.trim();
    let model =
        jarvis_core::llm::catalog::model_by_name(name).ok_or("Нет такой языковой модели")?;
    match model.runtime {
        Runtime::Burn => jarvis_core::model_fetch::qwen35_remove(&paths::models_dir().join(name)),
        Runtime::Uzu => jarvis_core::llm::model_dir_remove(name),
    }
    .map_err(|e| format!("Не удалил модель: {e:#}"))
}

impl Backend {
    /// Активные таймеры для интерфейса.
    pub fn timers_list(&self) -> Vec<TimerDto> {
        jarvis_core::timers::active()
            .into_iter()
            .map(|timer| TimerDto {
                id: timer.id,
                label: timer.label,
                remaining_secs: timer.remaining_secs,
                total_secs: self.shared.timer_total(timer.id),
                kind: match timer.kind {
                    TimerKind::Timer => "timer".into(),
                    TimerKind::Alarm => "alarm".into(),
                },
                ringing: timer.ringing,
            })
            .collect()
    }

    /// Поставить таймер из интерфейса.
    pub fn timer_start(&self, label: &str, seconds: u64) -> Result<(), String> {
        if seconds == 0 {
            return Err("Длительность должна быть больше нуля".into());
        }
        let label = if label.trim().is_empty() {
            "Таймер"
        } else {
            label.trim()
        };
        jarvis_core::timers::start(
            &self.shared.events(),
            &self.shared.audio(),
            label,
            seconds,
            TimerKind::Timer,
        );
        Ok(())
    }

    /// Отменить таймер по id.
    pub fn timer_cancel(&self, id: u64) -> Result<(), String> {
        let stopped = jarvis_core::timers::cancel(
            &self.shared.events(),
            &self.shared.audio(),
            None,
            Some(id),
        );
        match stopped {
            Some(_) => Ok(()),
            None => Err("Таймер не найден: он уже сработал или был отменён".into()),
        }
    }
}

pub fn tasks_list() -> Vec<TaskDto> {
    jarvis_core::tasks::load()
        .into_iter()
        .map(|task| TaskDto {
            id: task.id,
            text: task.text,
            done: task.done,
        })
        .collect()
}

pub fn task_add(text: &str) -> Result<TaskDto, String> {
    let task = jarvis_core::tasks::add(text).map_err(|e| format!("Не добавил задачу: {e:#}"))?;
    Ok(TaskDto {
        id: task.id,
        text: task.text,
        done: task.done,
    })
}

pub fn task_set_done(id: usize, done: bool) -> Result<(), String> {
    jarvis_core::tasks::set_done(id, done)
        .map(|_| ())
        .ok_or_else(|| "Задача не найдена".to_string())
}

pub fn task_remove(id: usize) -> Result<(), String> {
    jarvis_core::tasks::remove(id)
        .map(|_| ())
        .ok_or_else(|| "Задача не найдена".to_string())
}

pub fn schedule_list() -> Vec<ScheduleDto> {
    jarvis_core::schedule::list()
        .into_iter()
        .map(|task| ScheduleDto {
            id: task.id,
            prompt: task.prompt,
            when: task.schedule.describe(),
            enabled: task.enabled,
            last_run: task.last_run,
        })
        .collect()
}

pub fn schedule_add(
    prompt: &str,
    schedule: jarvis_core::schedule::Schedule,
) -> Result<u64, String> {
    jarvis_core::schedule::add(prompt, schedule).map_err(|e| format!("{e:#}"))
}

pub fn schedule_remove(id: u64) -> bool {
    jarvis_core::schedule::remove(id)
}

pub fn plugins_load_all() -> Vec<PluginDto> {
    let _ = jarvis_core::plugins::load_all();
    jarvis_core::plugins::all()
        .into_iter()
        .map(|p| PluginDto {
            tool: p.tool,
            name: p.name,
            description: p.description,
            args_hint: p.args_hint,
            source: p.source.display().to_string(),
            error: p.error,
            capabilities: p.capabilities.granted(),
        })
        .collect()
}

pub fn plugins_load_async(backend: &Backend) {
    let tx = backend.sender();
    std::thread::spawn(move || {
        let plugins = plugins_load_all();
        let _ = tx.send(UiMessage::PluginsLoaded(plugins));
    });
}

#[cfg(not(target_os = "macos"))]
pub fn permissions_list() -> Vec<PermissionDto> {
    jarvis_core::permissions::check()
        .permissions
        .into_iter()
        .map(|p| PermissionDto {
            id: p.id,
            title: p.title,
            granted: p.granted,
            purpose: p.purpose,
            remedy: p.remedy,
            settings_url: p.settings_url,
        })
        .collect()
}

/// Открыть каталог или файл в системном проводнике.
pub fn open_path(path: &str) {
    let _ = std::fs::create_dir_all(path);
    spawn_opener(&[path]);
}

fn spawn_opener(args: &[&str]) -> bool {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").args(args).spawn();
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("cmd")
        .arg("/C")
        .arg("start")
        .args(args)
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let result = std::process::Command::new("xdg-open").args(args).spawn();
    result.is_ok()
}

/// Выход без аварии: AppKit освобождает Metal-ресурсы audio.cpp, а ggml
/// на этом падает. Завершаем процесс напрямую — буферы освободит ОС.
pub fn quit_now(shared: Option<&Arc<Shared>>) -> ! {
    use std::io::Write as _;
    if let Some(shared) = shared {
        shared.shutdown();
    }
    activity::flush();
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    crate::platform_exit::exit()
}

fn dir_size_mb(dir: &Path) -> u64 {
    fn walk(dir: &Path) -> u64 {
        let mut total = 0u64;
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                total += walk(&entry.path());
            } else if meta.is_file() {
                total += meta.len();
            }
        }
        total
    }
    walk(dir) / 1_048_576
}

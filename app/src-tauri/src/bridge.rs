//! Мост jarvis-core ↔ Tauri: общее состояние движка и доставка событий в вебвью.
//!
//! Здесь живёт то, что нельзя держать в командах Tauri: состояние движка
//! (общее с консольным запуском — порт `Shared` из ядра), запуск
//! голосового конвейера и насос, который перекладывает события ядра в
//! `jarvis-event`, а записи журнала — в `jarvis-activity`.

use jarvis_core::commands::CommandsConfig;
use jarvis_core::engine::{EngineHandles, run_engine};
use jarvis_core::events::{JarvisEvent, TimerKind};
use jarvis_core::llm::catalog::Runtime;
use jarvis_core::llm::{ChatTurn, SharedLlmState};
use jarvis_core::paths;
use jarvis_core::settings::Settings;
use jarvis_core::stt::Stt;
use jarvis_core::tts::AudioMessage;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

use crate::activity;

/// Доступ к настройкам движка: снимок и замена — только через методы.
pub type SettingsHandle = Arc<RwLock<Settings>>;

/// Доступ к списку команд: тот же контракт.
pub type CommandsHandle = Arc<RwLock<CommandsConfig>>;

/// Общее состояние движка и интерфейса.
///
/// Движок, плеер озвучки и команды Tauri работают с одним экземпляром —
/// иначе флаги «пауза», «остановить речь» и «движок запущен» расходились
/// бы между собой. Поля закрыты: к состоянию обращаются только методы
/// ниже, иначе флаги разъезжаются между движком и интерфейсом.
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
    /// Отмена голосовой генерации LLM (команда «замолчи»).
    llm_cancel: Arc<AtomicBool>,
    /// История диалога: пары (роль, текст) из `llm::ask`.
    chat_history: Arc<Mutex<Vec<ChatTurn>>>,
    /// Отмена записи образца голоса: резерв на будущую команду.
    #[allow(dead_code)]
    record_cancel: Arc<AtomicBool>,
    engine_running: Arc<AtomicBool>,
    /// Флаг пересборки голосового профиля.
    speaker_invalidate: Arc<AtomicBool>,
    /// Канал плеера озвучки.
    audio_tx: Sender<AudioMessage>,
    /// Шина событий движка: сюда пишут движок, мосты и команды.
    events_tx: Sender<JarvisEvent>,
    events_rx: Mutex<Receiver<JarvisEvent>>,
    /// Полная длительность таймеров: в списке активных её нет, а интерфейсу
    /// она нужна для шкалы. Запоминаем из события `TimerStarted`.
    timer_totals: Arc<Mutex<HashMap<u64, u64>>>,
    /// Подписчики RAW IPC: каждый сложный компонент держит свой канал.
    channel_subs: Arc<Mutex<Vec<EventChannel>>>,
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
            record_cancel: Arc::new(AtomicBool::new(false)),
            engine_running: Arc::new(AtomicBool::new(false)),
            speaker_invalidate: Arc::new(AtomicBool::new(false)),
            audio_tx,
            events_tx,
            events_rx: Mutex::new(events_rx),
            timer_totals: Arc::new(Mutex::new(HashMap::new())),
            channel_subs: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// Статус мозга для интерфейса.
    ///
    /// Значение сырое, как в ядре: "ready" | "loading" | "missing" |
    /// "failed" | "offline". Перевод на человеческий язык — на стороне
    /// фронтенда, иначе пришлось бы дублировать словарь в двух местах.
    pub fn llm_status(&self) -> String {
        if self.shared_llm.missing.load(Ordering::SeqCst) {
            // Модель ещё не скачана — это не ошибка, а отсутствие весов.
            "missing".into()
        } else if self.shared_llm.failed.load(Ordering::SeqCst) {
            "failed".into()
        } else if self.shared_llm.ready.load(Ordering::SeqCst) {
            // Готовность читаем по атомарному флагу, а не по мьютексу движка:
            // мьютекс удерживается всю генерацию, и опрос статуса вставал бы
            // в очередь за модель.
            "ready".into()
        } else if self.engine_running.load(Ordering::SeqCst) {
            "loading".into()
        } else {
            // Движка нет: отвечать некому — показываем это честно.
            "offline".into()
        }
    }

    // --- Флаги состояния -------------------------------------------------

    /// Записать атомарный флаг состояния.
    ///
    /// Отдельная функция, а не `store` прямо в методе: так флаг остаётся
    /// внутренним делом `Shared` — наружу уходит смысл («движок запущен»),
    /// а не сам флаг.
    fn write_flag(flag: &AtomicBool, value: bool) {
        flag.store(value, Ordering::SeqCst);
    }

    /// Запущен ли голосовой движок.
    pub fn engine_running(&self) -> bool {
        self.engine_running.load(Ordering::SeqCst)
    }

    /// Пометить движок запущенным или остановленным.
    pub fn set_engine_running(&self, running: bool) {
        Self::write_flag(&self.engine_running, running);
    }

    /// На паузе ли прослушивание.
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Поставить прослушивание на паузу или снять её.
    pub fn set_paused(&self, paused: bool) {
        Self::write_flag(&self.paused, paused);
    }

    /// Попросить озвучку замолчать.
    pub fn stop_audio(&self) {
        self.stop_audio_flag.store(true, Ordering::SeqCst);
    }

    /// Погасить текущую генерацию LLM.
    pub fn cancel_llm(&self) {
        self.llm_cancel.store(true, Ordering::SeqCst);
    }

    /// Попросить пересобрать детектор фразы-активации.
    pub fn request_wakeword_reload(&self) {
        self.wakeword_reload.store(true, Ordering::SeqCst);
    }

    // --- Доступ к общему состоянию ---------------------------------------

    /// Настройки движка.
    pub fn settings(&self) -> SettingsHandle {
        self.settings.clone()
    }

    /// Заменить настройки целиком.
    pub fn replace_settings(&self, next: Settings) {
        let mut guard = self.settings.write().unwrap_or_else(|e| e.into_inner());
        *guard = next;
    }

    /// Список команд движка.
    pub fn commands(&self) -> CommandsHandle {
        self.commands.clone()
    }

    /// Заменить список команд целиком.
    pub fn replace_commands(&self, next: CommandsConfig) {
        let mut guard = self.commands.write().unwrap_or_else(|e| e.into_inner());
        *guard = next;
    }

    /// Состояние движка LLM.
    pub fn llm_state(&self) -> Arc<SharedLlmState> {
        self.shared_llm.clone()
    }

    /// Состояние озвучки.
    pub fn tts_state(&self) -> Arc<jarvis_core::tts::SharedTtsState> {
        self.shared_tts.clone()
    }

    /// Флаг «озвучка не поднялась».
    pub fn tts_failed(&self) -> Arc<AtomicBool> {
        self.tts_failed.clone()
    }

    /// История диалога.
    pub fn chat_history(&self) -> Arc<Mutex<Vec<ChatTurn>>> {
        self.chat_history.clone()
    }

    /// Шина событий движка.
    pub fn events(&self) -> Sender<JarvisEvent> {
        self.events_tx.clone()
    }

    /// Канал плеера озвучки.
    pub fn audio(&self) -> Sender<AudioMessage> {
        self.audio_tx.clone()
    }

    /// Флаг «движок говорит» — его же отдаёт движку.
    pub fn speaking_flag(&self) -> Arc<AtomicBool> {
        self.is_speaking.clone()
    }

    /// Флаг «остановить озвучку» — его же отдаёт движку.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop_audio_flag.clone()
    }

    /// Флаг паузы — его же отдаёт движку.
    pub fn paused_flag(&self) -> Arc<AtomicBool> {
        self.paused.clone()
    }

    /// Флаг пересборки детектора — его же отдаёт движку.
    pub fn wakeword_flag(&self) -> Arc<AtomicBool> {
        self.wakeword_reload.clone()
    }

    /// Флаг отмены генерации — его же отдаёт движку.
    pub fn llm_cancel_flag(&self) -> Arc<AtomicBool> {
        self.llm_cancel.clone()
    }

    /// ФLAG пересборки голосового профиля — его же отдаёт движку.
    pub fn speaker_flag(&self) -> Arc<AtomicBool> {
        self.speaker_invalidate.clone()
    }

    // --- Действия ---------------------------------------------------------

    /// Отправить событие в общую шину.
    pub fn send_event(&self, event: JarvisEvent) {
        let _ = self.events_tx.send(event);
    }

    /// Отправить сообщение плееру озвучки.
    pub fn send_audio(&self, message: AudioMessage) {
        let _ = self.audio_tx.send(message);
    }

    /// Озвучка готова принимать речь?
    pub fn tts_ready(&self) -> bool {
        self.shared_tts
            .tts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Полная длительность таймера — её нет в списке активных.
    pub fn timer_total(&self, id: u64) -> Option<u64> {
        self.timer_totals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .copied()
    }

    /// Запомнить полную длительность таймера из события.
    pub fn remember_timer(&self, id: u64, seconds: u64) {
        self.timer_totals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, seconds);
    }

    /// Взять следующее событие движка, подождав до `timeout`.
    pub fn poll_event(&self, timeout: Duration) -> EventPoll {
        let rx = self.events_rx.lock().unwrap_or_else(|e| e.into_inner());
        match rx.recv_timeout(timeout) {
            Ok(event) => EventPoll::Event(event),
            Err(RecvTimeoutError::Timeout) => EventPoll::Empty,
            Err(RecvTimeoutError::Disconnected) => EventPoll::Closed,
        }
    }

    /// Подписать канал на поток событий.
    pub fn subscribe_channel(&self, channel: EventChannel) {
        self.channel_subs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(channel);
    }

    /// Разослать событие подписчикам RAW IPC, убрав отвалившиеся каналы.
    pub fn broadcast_channel(&self, event: &JarvisEvent) {
        let mut subs = self.channel_subs.lock().unwrap_or_else(|e| e.into_inner());
        subs.retain(|channel| channel.send(event.clone()).is_ok());
    }

    /// Остановить озвучку (кнопка «стоп», пока Джарвис говорит).
    ///
    /// Кнопка «стоп» должна обрывать и генерацию, а не только звук:
    /// ответ, который ещё печатается, замолкает вместе с речью.
    pub fn stop_speech(&self) {
        self.stop_audio();
        jarvis_core::llm::cancel_all();
        self.send_audio(AudioMessage::Stop);
    }

    /// Перезагрузить модель без перезапуска приложения.
    pub fn llm_reload(&self) {
        let llm = Arc::clone(&self.shared_llm);
        let events = self.events_tx.clone();
        // Загрузчик сам поднимает поток: вызываем его напрямую, события уходят
        // в общую шину.
        jarvis_core::llm::spawn_llm_loader(&llm, &events);
    }
}

/// Что пришло из шины событий.
pub enum EventPoll {
    /// Событие есть.
    Event(JarvisEvent),
    /// Пока пусто — ждать дальше.
    Empty,
    /// Шина закрыта: движок больше не пришлёт событий.
    Closed,
}

/// Снимок состояния для статус-бара.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDto {
    pub engine_running: bool,
    pub paused: bool,
    pub llm_status: String,
    pub tts_ready: bool,
    /// Рабочая директория агента: от неё считаются относительные пути
    /// файловых инструментов.
    pub cwd: String,
    pub llm_backend: Option<String>,
    pub llm_preset: Option<String>,
    pub llm_model: Option<String>,
    pub wake_word: String,
    pub mic_granted: bool,
    pub push_to_talk: bool,
}

/// Настройки в виде фронтенда (camelCase).
///
/// Тип живёт в ядре: перенос настроек — дело ядра, оболочка только
/// показывает окно (см. `jarvis_core::settings::UiSettings`).
pub use jarvis_core::settings::UiSettings as SettingsDto;

/// Карточка модели в менеджере моделей.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCardDto {
    pub name: String,
    pub title: String,
    /// "llm" | "asr" | "tts".
    pub role: String,
    pub installed: bool,
    pub size_mb: u64,
    pub path: Option<String>,
    pub progress: Option<f64>,
    pub note: Option<String>,
}

/// Чат, который писал боту: карточка в списке настроек Telegram.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramChatDto {
    /// Имя чата: заголовок группы или «Имя Фамилия».
    pub name: String,
    /// Ник Telegram (@user), если есть.
    pub username: Option<String>,
    pub chat_id: i64,
    /// Бот отвечает этому чату.
    pub allowed: bool,
    /// Чат в списке запрещённых: бот его не видит.
    pub blocked: bool,
    /// Это канал: бот видит его посты и отвечает на вопросы о них.
    pub is_channel: bool,
    /// Unix-время последнего сообщения.
    pub last_seen: i64,
}

/// Задача из задачника.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDto {
    pub id: usize,
    pub text: String,
    pub done: bool,
}

/// Активный таймер.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerDto {
    pub id: u64,
    pub label: String,
    pub remaining_secs: u64,
    pub total_secs: Option<u64>,
    /// "timer" | "alarm".
    pub kind: String,
    pub ringing: bool,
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
        // Push-to-talk — это тот же микрофон: без доступа к нему кнопка
        // «удерживай, чтобы говорить» работать не может.
        push_to_talk: mic,
    }
}


/// Сохранить настройки: на диск, в живое состояние и в подсистемы.
///
/// Смена фразы активации пересобирает детектор, смена бэкенда или модели —
/// перезагружает LLM. Оба действия применяются сразу, без перезапуска
/// приложения.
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

    // Облачная модель: сохранённое имя проверяем по списку провайдера.
    // Модель, которой у него нет, в запросе даёт 404 — пользователь не
    // понимает, что именно не так. Поэтому при сохранении подставляем
    // доступную.
    if next.llm_backend == "api" && next.has_api_key() {
        let wanted = next.api_model.clone();
        match next.resolve_cloud_model() {
            Some(pick) if pick != wanted => {
                next.set_api_model(&pick);
            }
            _ => {}
        }
    }

    next.save(&paths::settings_file())
        .map_err(|e| format!("Не сохранил настройки: {e:#}"))?;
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

/// Модели облачного провайдера по введённым, но ещё не сохранённым
/// настройкам. Это единственный честный способ показать пользователю выбор:
/// модель, которой у провайдера нет, в запросе даёт 404.
pub fn list_cloud_models(
    preset: &str,
    base_url: &str,
    key: &str,
    scope: &str,
    folder_id: &str,
) -> Result<Vec<String>, String> {
    let preset = jarvis_core::llm::config::normalize_preset(preset)
        .map_err(|e| format!("{e:#}"))?;
    jarvis_core::llm::api_models::list_models(&preset, base_url, key, scope, folder_id)
        .map(|models| models.into_iter().map(|model| model.id).collect())
        .map_err(|e| format!("{e:#}"))
}

/// Текстовая реплика в тот же конвейер, что и голосовой транскрипт: та же
/// обработка (роутер действие/вопрос, веб-поиск, чат), та же история
/// диалога и та же озвучка.
pub fn send_chat(app: &AppHandle, shared: &Shared, text: &str) {
    let prompt = text.trim().to_string();
    if prompt.is_empty() {
        return;
    }
    // Команда пользователя видна в «Активности» так же, как голосовая.
    let entry = activity::entry("user", Some("Команда".into()), prompt.clone(), None, None);
    let _ = activity::append(&entry);
    let _ = app.emit("jarvis-activity", &entry);
    ask_llm(shared, prompt);
}

/// Отдать фразу в конвейер ядра.
///
/// У каждого запроса СВОЙ токен отмены. Раньше все делили один общий флаг,
/// и он сбрасывался чужой рукой: второй запрос (из интерфейса) снимал
/// отмену первого, и оба ответа звучали одновременно. Теперь новый запрос
/// гасит предыдущий явно, а «стоп» из голоса гасит все живые запросы
/// разом (см. `jarvis_core::llm::cancel_all`).
pub fn ask_llm(shared: &Shared, prompt: String) {
    // Гасим всё, что сейчас отвечает: голосовую генерацию и прошлые
    // текстовые запросы.
    shared.cancel_llm();
    jarvis_core::llm::cancel_all();

    // Свой токен: он рождается снятым, поэтому новому запросу не нужен
    // прежний фокус со «сбросом через 120 мс».
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_id = jarvis_core::llm::register_cancel(Arc::clone(&cancel));

    let llm = shared.llm_state();
    let history = shared.chat_history();
    let audio_tx = shared.audio();
    let events = shared.events();

    std::thread::spawn(move || {
        // ask() возвращает поток генерации: дожидаемся его, и только потом
        // снимаем токен — иначе «стоп» перестал бы доставать до запроса,
        // который ещё идёт.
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
        // Запрос закончился — токен снимаем, чтобы список живых не рос.
        jarvis_core::llm::unregister_cancel(cancel_id);
    });
}

/// Выбор варианта кликом: тот же выбор разрешается по номеру, чтобы
/// действие выполнилось ровно один раз.
pub fn resolve_choice(shared: &Shared, choice_id: u64, index: Option<u64>) -> Result<(), String> {
    let events = shared.events();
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
        // Отмена выбора: вариантов нет, закрываем запрос без действия.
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

/// Чаты, которые писали боту, и их положение в списках.
///
/// Список собирает сам бот: он запоминает, кто ему писал, а интерфейс
/// выбирает из этого списка — кому отвечать и кого не замечать. Чаты из
/// настроек, которых бот ещё не видел, тоже попадают в список: иначе
/// запись руками было бы не увидеть.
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
///
/// Обход размеров каталогов тяжёлый (веса — гигабайты), поэтому вызов
/// уходит в отдельный поток.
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
                // Веса uzu лежат в кэше Mirai, а не в models/.
                let dir = jarvis_core::llm::uzu_backend::mirai_model_dir_by_name(model.name);
                (dir.is_some(), dir.as_deref().map(dir_size_mb), dir)
            }
        };
        out.push(ModelCardDto {
            name: model.name.to_string(),
            title: model.title.to_string(),
            role: "llm".into(),
            installed,
            size_mb: size_mb.unwrap_or(0),
            path: path.map(|p| p.display().to_string()),
            progress: None,
            note: Some(model.runtime.note().to_string()),
        });
    }

    // Модели, положенные пользователем руками: их не качать, но видеть надо.
    if let Ok(entries) = std::fs::read_dir(&models_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if matches!(
                name,
                "qwen3.5-0.8b" | "omnivoice" | "audiocpp" | "gigaam" | "uzu"
            ) {
                continue;
            }
            if path.join("config.json").is_file() && path.join("tokenizer.json").is_file() {
                out.push(ModelCardDto {
                    name: name.to_string(),
                    title: name.to_string(),
                    role: "llm".into(),
                    installed: true,
                    size_mb: dir_size_mb(&path),
                    path: Some(path.display().to_string()),
                    progress: None,
                    note: Some("модель из каталога models".into()),
                });
            }
        }
    }

    let gigaam = jarvis_core::model_fetch::gigaam_status();
    out.push(ModelCardDto {
        name: "gigaam".into(),
        title: "GigaAM-v4 RNN-T".into(),
        role: "asr".into(),
        installed: gigaam.is_some(),
        size_mb: gigaam.map(|b| b / 1_048_576).unwrap_or(0),
        path: Some(models_dir.join("gigaam").display().to_string()),
        progress: None,
        note: Some("Русская речь".into()),
    });

    let omni_dir = jarvis_core::model_fetch::omnivoice_dir();
    let omni = jarvis_core::model_fetch::omnivoice_ready();
    out.push(ModelCardDto {
        name: "omnivoice".into(),
        title: "OmniVoice · голос Джарвиса".into(),
        role: "tts".into(),
        installed: omni,
        size_mb: if omni { dir_size_mb(&omni_dir) } else { 0 },
        path: Some(omni_dir.display().to_string()),
        progress: None,
        note: Some("Синтез речи".into()),
    });

    out
}

/// Скачать модель по имени: "gigaam", "omnivoice" или имя из каталога LLM.
///
/// Загрузка идёт в фоне, прогресс приходит событиями `DownloadProgress`.
pub fn download_model(shared: &Shared, name: &str) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Не указано имя модели".into());
    }
    let events = shared.events();

    match name.as_str() {
        "gigaam" => {
            std::thread::spawn(move || {
                let mut report = progress_reporter(events.clone(), "Распознавание речи");
                if let Err(e) = jarvis_core::model_fetch::ensure_gigaam_with_progress(&mut report) {
                    let _ = events.send(JarvisEvent::Error {
                        message: format!("Не скачал модель распознавания: {e:#}"),
                    });
                }
            });
            Ok(())
        }
        "omnivoice" => {
            std::thread::spawn(move || {
                let mut report = progress_reporter(events.clone(), "Озвучка");
                if let Err(e) = jarvis_core::model_fetch::ensure_omnivoice_with_progress(&mut report) {
                    let _ = events.send(JarvisEvent::Error {
                        message: format!("Не скачал модель озвучки: {e:#}"),
                    });
                }
            });
            Ok(())
        }
        other => {
            let Some(model) = jarvis_core::llm::catalog::model_by_name(other) else {
                return Err(format!(
                    "Модель «{other}» не скачивается из приложения: опусти её каталог с config.json, \
                     tokenizer.json и весами в {}",
                    paths::models_dir().display()
                ));
            };
            let runtime = model.runtime;
            let llm = shared.llm_state();
            let settings = shared.settings();
            let model_name = other.to_string();
            std::thread::spawn(move || {
                let label = format!("Модель {model_name}");
                let mut report = progress_reporter(events.clone(), &label);
                let result = match runtime {
                    Runtime::Burn => {
                        jarvis_core::model_fetch::ensure_burn_model_with_progress(
                            &paths::models_dir().join(&model_name),
                            &model_name,
                            &mut report,
                        )
                    }
                    // uzu: веса отдаёт каталог Mirai, движок кладёт их в кэш.
                    Runtime::Uzu => {
                        jarvis_core::llm::uzu_backend::download_mirai_model(&model_name, &mut report)
                    }
                };
                report(100);
                match result {
                    Ok(()) => {
                        // Скачанная модель становится активной: иначе движок
                        // продолжил бы грузить прежнюю (которой нет) и падал
                        // с «не скачана».
                        {
                            let mut cur = settings
                                .read()
                                .unwrap_or_else(|e| e.into_inner())
                                .clone();
                            cur.use_model(&model_name, runtime.id());
                            cur.apply();
                            if let Err(e) = cur.save(&paths::settings_file()) {
                                let _ = events.send(JarvisEvent::Error {
                                    message: format!("Не сохранил настройки: {e:#}"),
                                });
                            }
                            *settings.write().unwrap_or_else(|e| e.into_inner()) = cur;
                        }
                        jarvis_core::llm::reload_llm(&llm, &events);
                    }
                    Err(e) => {
                        let _ = events.send(JarvisEvent::Error {
                            message: format!("Загрузка модели не удалась: {e:#}"),
                        });
                    }
                }
            });
            Ok(())
        }
    }
}

/// Удалить модель: LLM-каталог, распознавание или озвучка.
pub fn remove_model(name: &str) -> Result<(), String> {
    let name = name.trim();
    match name {
        "gigaam" => remove_dir(&paths::models_dir().join("gigaam")),
        "omnivoice" => remove_dir(&jarvis_core::model_fetch::omnivoice_dir()),
        other => {
            let Some(model) = jarvis_core::llm::catalog::model_by_name(other) else {
                return Err(format!(
                    "Модель «{other}» не удаляется из приложения: каталог пользовательский"
                ));
            };
            match model.runtime {
                // Локальные веса burn лежат в models/<имя>.
                Runtime::Burn => {
                    jarvis_core::model_fetch::qwen35_remove(&paths::models_dir().join(other))
                        .map_err(|e| format!("Не удалил модель: {e:#}"))
                }
                // Веса uzu лежат в кэше Mirai — их убирает ядро.
                Runtime::Uzu => jarvis_core::llm::model_dir_remove(other)
                    .map_err(|e| format!("Не удалил модель: {e:#}")),
            }
        }
    }
}

/// Удалить каталог модели.
fn remove_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return Err(format!(
            "Модель не скачана — удалять нечего ({})",
            dir.display()
        ));
    }
    std::fs::remove_dir_all(dir).map_err(|e| format!("Не удалил модель: {e}"))
}

/// Отчёт о прогрессе загрузки: события `DownloadProgress`.
///
/// Шаг 2% — иначе событий столько же, сколько байт в архиве, и вебвью
/// забивается.
fn progress_reporter(events: Sender<JarvisEvent>, what: &str) -> impl FnMut(u8) {
    let what = what.to_string();
    let mut last: u8 = 0;
    move |percent: u8| {
        if percent >= last.saturating_add(2) || percent >= 100 {
            last = percent;
            let _ = events.send(JarvisEvent::DownloadProgress {
                what: what.clone(),
                percent,
            });
        }
    }
}

/// Активные таймеры для интерфейса.
pub fn timers_list(shared: &Shared) -> Vec<TimerDto> {
    jarvis_core::timers::active()
        .into_iter()
        .map(|timer| TimerDto {
            id: timer.id,
            label: timer.label,
            remaining_secs: timer.remaining_secs,
            total_secs: shared.timer_total(timer.id),
            kind: match timer.kind {
                TimerKind::Timer => "timer".into(),
                TimerKind::Alarm => "alarm".into(),
            },
            ringing: timer.ringing,
        })
        .collect()
}

/// Поставить таймер из интерфейса.
pub fn timer_start(shared: &Shared, label: &str, seconds: u64) -> Result<(), String> {
    jarvis_core::timers::start(
        &shared.events(),
        &shared.audio(),
        label,
        seconds,
        TimerKind::Timer,
    );
    Ok(())
}

/// Отменить таймер по id.
pub fn timer_cancel(shared: &Shared, id: u64) -> Result<(), String> {
    let stopped = jarvis_core::timers::cancel(&shared.events(), &shared.audio(), None, Some(id));
    match stopped {
        Some(_) => Ok(()),
        // Таймер мог уже сработать или быть отменён — тогда нечего отменять.
        None => Err("Таймер не найден: он уже сработал или был отменён".into()),
    }
}

/// Канал потока событий ядра для RAW IPC.
///
/// Сложные компоненты (реактор на WebGPU, лента активности, стрим ответа)
/// получают поток по собственному каналу Tauri, а не через глобальную шину
/// событий:
///
/// - нагрузка не размазывается по всем слушателям — каждый компонент
///   получает ровно свой поток;
/// - сообщения идут по одному каналу, а не через `emit`, который рассылает
///   всем слушателям сразу;
/// - частый поток (уровень звука, куски ответа) не конкурирует с редкими
///   событиями в общей очереди.
///
/// Канал закрывается сам, когда подписчик отваливается: `send` начинает
/// возвращать ошибку.
pub type EventChannel = tauri::ipc::Channel<JarvisEvent>;

/// Насос событий: единственная точка, где фон ядра попадает в вебвью.
///
/// События ядра уходят в вебвью как есть (`jarvis-event`), а записи
/// журнала — отдельным событием (`jarvis-activity`) и на диск.
///
/// Подписчики RAW IPC получают те же события напрямую по своим каналам.
pub fn spawn_pump(app: AppHandle, shared: Arc<Shared>) {
    std::thread::spawn(move || loop {
        let event = match shared.poll_event(Duration::from_millis(200)) {
            EventPoll::Event(event) => event,
            EventPoll::Empty => continue,
            // Шина закрыта: движок больше не пришлёт событий.
            EventPoll::Closed => break,
        };

        // Полную длительность таймера ядро в списке активных не отдаёт —
        // запоминаем её из события, интерфейсу она нужна для шкалы.
        if let JarvisEvent::TimerStarted { id, seconds, .. } = &event {
            shared.remember_timer(*id, *seconds);
        }

        // Глобальная шина: остаётся для простых подписок.
        let _ = app.emit("jarvis-event", &event);

        // RAW IPC: сложные компоненты получают события по своим каналам.
        // Мёртвые каналы (отвалившийся вебвью) убираем — иначе список
        // подписчиков рос бы бесконечно.
        shared.broadcast_channel(&event);

        if let Some(entry) = activity::entry_from_event(&event) {
            let _ = activity::append(&entry);
            let _ = app.emit("jarvis-activity", &entry);
        }
    });
}

/// Подписать канал на поток событий ядра.
///
/// Канал живёт, пока держит вебвью; при отключении окна отправка в него
/// начинает возвращать ошибку, и насос убирает подписчика сам.
/// Запустить движок: микрофон, wake-слово, модели и голосовой цикл.
///
/// Модели распознавания может ещё не быть на диске — тогда ждём её, а не
/// падаем: пользователь скачает модель в «Настройках → Модели», и движок
/// оживёт сам.
pub fn spawn_engine(shared: &Arc<Shared>) {
    let shared_engine = Arc::clone(shared);

    jarvis_core::commands::spawn_config_watcher(paths::commands_file(), shared_engine.commands());
    let llm_for_watcher = shared_engine.llm_state();
    let events_for_watcher = shared_engine.events();
    jarvis_core::settings::spawn_settings_watcher_with(
        paths::settings_file(),
        shared_engine.settings(),
        move |_| {
            // Выбрал облако в настройках — LLM переключается сразу, а не после
            // перезапуска приложения.
            jarvis_core::llm::reload_llm(&llm_for_watcher, &events_for_watcher);
        },
    );

    std::thread::spawn(move || {
        // Конфиги могли появиться только что — перечитываем их.
        if let Ok(cfg) = CommandsConfig::load(&paths::commands_file()) {
            cfg.apply_ringtones();
            shared_engine.replace_commands(cfg);
        }
        if let Ok(s) = Settings::load(&paths::settings_file()) {
            s.apply();
            shared_engine.replace_settings(s);
        }

        // Фильтр говорящего: пайплайн нужен только когда фильтр включён.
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
        if speaker_filter_on {
            let _ = speaker_tx.send(jarvis_core::speaker::SpeakerQuery::Rebuild);
        }

        let tts_voice = {
            let handle = shared_engine.settings();
            let s = handle.read().unwrap_or_else(|e| e.into_inner());
            s.apply();
            s.tts_voice.clone()
        };
        jarvis_core::tts::spawn_tts_loader(
            &shared_engine.tts_state(),
            &shared_engine.tts_failed(),
            &tts_voice,
        );
        jarvis_core::llm::spawn_llm_loader(&shared_engine.llm_state(), &shared_engine.events());

        // Модели живут в системной папке программы; старые переносятся туда
        // один раз.
        paths::migrate_models();
        let models_dir = paths::models_dir();

        let model = loop {
            match Stt::load(&models_dir) {
                Ok(model) => break model,
                Err(e) => {
                    let gguf = jarvis_core::asr::audiocpp::gguf_path(&models_dir);
                    if !gguf.exists() {
                        // Файла нет — ждём, пока пользователь скачает.
                        shared_engine.send_event(JarvisEvent::Log {
                            message: "Жду модель распознавания — скачай её в Настройках → Модели"
                                .into(),
                        });
                        std::thread::sleep(Duration::from_secs(3));
                        continue;
                    }
                    // Файл есть, но движок его не берёт — вес повреждён.
                    shared_engine.set_engine_running(false);
                    shared_engine.send_event(JarvisEvent::Error {
                        message: format!("Распознавание не работает: {e:#}"),
                    });
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        };

        let error_tx = shared_engine.events();
        let handles = EngineHandles {
            commands: shared_engine.commands(),
            settings: shared_engine.settings(),
            audio_tx: shared_engine.audio(),
            is_speaking: shared_engine.speaking_flag(),
            stop_audio_flag: shared_engine.stop_flag(),
            paused: shared_engine.paused_flag(),
            wakeword_reload: shared_engine.wakeword_flag(),
            llm_cancel: shared_engine.llm_cancel_flag(),
            llm_history: shared_engine.chat_history(),
            voice_history: Arc::new(Mutex::new(Vec::new())),
            llm: shared_engine.llm_state(),
            events: shared_engine.events(),
            speaker_tx,
            speaker_rx,
        };

        shared_engine.set_engine_running(true);
        if let Err(e) = run_engine(model, handles) {
            eprintln!("❌ Движок остановился: {e:#}");
            shared_engine.set_engine_running(false);
            // Причина падения должна дойти до интерфейса: раньше она
            // оставалась только в stderr, и ассистент выглядел живым.
            let _ = error_tx.send(JarvisEvent::Error {
                message: format!("Движок остановился: {e:#}"),
            });
        }
    });
}

/// Доступ к микрофону разрешён?
///
/// На macOS и iOS система может запретить запись — тогда честно говорим
/// «нет», а не «да» с тишиной в канале.
fn mic_granted() -> bool {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        jarvis_core::mic_access::authorized().unwrap_or(true)
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        true
    }
}

/// Размер каталога в мегабайтах.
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

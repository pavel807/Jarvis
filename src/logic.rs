//! Мост jarvis-core ↔ GPUI: полная замена Tauri-бэкенда (`app/src-tauri/src/lib.rs`).
//!
//! Здесь живёт всё, что раньше было IPC-командами и `Shared`-состоянием:
//! запуск движка в фоновом потоке, шина событий [`JarvisEvent`], модель
//! интерфейса [`Logic`] (методы — бывшие `#[tauri::command]`) и насос
//! [`spawn_pump`], который перетаскивает события ядра в GPUI-состояние
//! на главном потоке.
//!
//! Разделение ответственности:
//! - [`Shared`] — то же общее состояние, что делили движок и Tauri-UI:
//!   конфиги, флаги, аудио-канал, история чата. Без GPUI-типов.
//! - [`Logic`] — состояние интерфейса: журнал, реплики чата, статусы,
//!   задачник, карточки моделей. Живёт в GPUI-сущности.
//! - [`spawn_pump`] — единственная точка, где фоновые данные входят в UI.

use gpui_kit::{App, Context, Entity};
use jarvis_core::commands::CommandsConfig;
#[cfg(not(target_os = "ios"))]
use jarvis_core::commands::spawn_config_watcher;
#[cfg(not(target_os = "ios"))]
use jarvis_core::engine::{EngineHandles, run_engine};
use jarvis_core::events::JarvisEvent;
use jarvis_core::llm::{ChatTurn, SharedLlm, SharedLlmState, spawn_llm_loader};
use jarvis_core::paths;
use jarvis_core::settings::Settings;
#[cfg(not(target_os = "ios"))]
use jarvis_core::settings::spawn_settings_watcher_with;
#[cfg(not(target_os = "ios"))]
use jarvis_core::stt::Stt;
use jarvis_core::tts::{self, AudioMessage, SharedTtsState};
#[cfg(not(target_os = "ios"))]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

// ===========================================================================
// Общее состояние движка и интерфейса (порт Tauri `Shared`)
// ===========================================================================

pub struct Shared {
    pub commands: Arc<RwLock<CommandsConfig>>,
    pub settings: Arc<RwLock<Settings>>,
    pub shared_tts: Arc<SharedTtsState>,
    pub tts_failed: Arc<AtomicBool>,
    pub shared_llm: Arc<SharedLlmState>,
    pub is_speaking: Arc<AtomicBool>,
    pub stop_audio_flag: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub wakeword_reload: Arc<AtomicBool>,
    /// Отмена голосовой генерации LLM (команда «замолчи»).
    pub llm_cancel: Arc<AtomicBool>,
    /// История диалога чата: пары (роль, текст) из llm::ask.
    pub chat_history: Arc<Mutex<Vec<ChatTurn>>>,
    pub record_cancel: Arc<AtomicBool>,
    pub engine_running: Arc<AtomicBool>,
    /// Флаг пересборки голосового профиля (после записи новых образцов).
    pub speaker_invalidate: Arc<AtomicBool>,
    /// Диктант для профиля голоса: запись идёт / пользователь нажал «Стоп».
    /// Ленивая инстанция GigaAM для проверки диктанта: движковый STT
    /// принадлежит своему воркеру, а вторая загрузка (mmap-веса) дешёвая.
    #[cfg(not(target_os = "ios"))]
    pub audio_tx: Sender<AudioMessage>,
    /// Шина событий движка: сюда пишут движок, мосты и UI-команды, из неё
    /// читает насос GPUI (замена моста `bridge.emit("engine-event", …)`).
    pub events_tx: Sender<JarvisEvent>,
    pub events_rx: Mutex<Receiver<JarvisEvent>>,
    /// Ответы тяжёлых фоновых операций (сканы каталогов, проверки) в UI.
    pub results_tx: Sender<LogicResult>,
    pub results_rx: Mutex<Receiver<LogicResult>>,
}

impl Shared {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        audio_tx: Sender<AudioMessage>,
        shared_tts: Arc<SharedTtsState>,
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

        let (results_tx, results_rx) = channel::<LogicResult>();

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
            #[cfg(not(target_os = "ios"))]
            audio_tx,
            events_tx,
            events_rx: Mutex::new(events_rx),
            results_tx,
            results_rx: Mutex::new(results_rx),
        })
    }

    fn llm_status(&self) -> String {
        if self.shared_llm.missing.load(Ordering::SeqCst) {
            // Модель ещё не скачана — это не ошибка, показываем мягкий статус.
            "missing".into()
        } else if self.shared_llm.failed.load(Ordering::SeqCst) {
            "failed".into()
        } else if self.shared_llm.ready.load(Ordering::SeqCst) {
            // Готовность читаем по атомарному флагу, а НЕ по мьютексу
            // движка: мьютекс удерживается всю генерацию, и опрос статуса
            // (интерфейс спрашивает каждые две секунды) вставал в очередь
            // за модель — интерфейс не отвечал, пока Джарвис думал.
            "ready".into()
        } else {
            "loading".into()
        }
    }
}

/// Записи о модели для менеджера в интерфейсе (порт Tauri-структур).
#[derive(Clone)]
pub struct LlmModelInfo {
    pub name: String,
    pub installed: bool,
    /// Размер каталога модели, МБ (None — ещё не скачана).
    pub size_mb: Option<u64>,
    /// Есть ли для модели кнопка «Скачать» (каталог загрузок приложения).
    pub downloadable: bool,
    /// Можно ли удалить кнопкой: скачанные приложением — да, положенные
    /// пользователем в models/ руками — нет.
    pub removable: bool,
}

#[derive(Clone)]
pub struct ModelCard {
    pub name: String,
    pub title: String,
    /// Роль: "llm" | "asr" | "tts".
    pub kind: String,
    pub installed: bool,
    pub size_mb: Option<u64>,
    pub downloadable: bool,
    pub removable: bool,
}

/// Чего приложению не хватает для полной работы.
///
/// Показывается в главном окне: «вот это надо скачать» — с кнопкой
/// «Скачать» у каждой позиции. Скачивание запускает только сам
/// пользователь, при старте ничего не тянется молча.
#[derive(Clone, PartialEq)]
pub struct MissingModel {
    /// Имя для скачивания: "gigaam" | "omnivoice" | имя LLM-модели.
    pub name: String,
    /// Что это: «Распознавание речи — GigaAM-v4».
    pub title: String,
    /// Роль: "llm" | "asr" | "tts".
    pub kind: String,
    /// Примерный размер, МБ.
    pub size_mb: u64,
}

#[derive(Clone)]
pub struct TaskRow {
    pub id: usize,
    pub text: String,
    pub done: bool,
}

#[derive(Clone)]
pub struct ChoiceOptionRow {
    pub index: usize,
    pub label: String,
}

/// «Тонкие» настройки, которые правятся прямо в интерфейсе.
///
/// Раньше всё это лежало только в `settings.toml` и менялось руками в
/// редакторе — то есть ради одной галочки нужно было открыть терминал.
/// Теперь те же значения правятся в листе «Настройки».
#[derive(Clone, Default)]
pub struct Tuning {
    /// Озвучивать ли ответы голосом.
    pub tts_speak_answers: bool,
    /// Скорость речи.
    pub tts_speed: f32,
    /// Шагов генерации голоса.
    pub tts_inference_steps: u32,
    /// Температура ответа модели.
    pub llm_temperature: f64,
    /// Потолок длины ответа в токенах.
    pub llm_max_tokens: usize,
    /// Фильтр говорящего: реакция только на твой голос.
    pub speaker_filter: bool,
    /// Разрешено ли выполнять shell-команды.
    pub allow_shell: bool,
    /// Город для запросов погоды.
    pub weather_city: String,
    /// Токен Telegram-бота.
    pub telegram_token: String,
    /// Разрешённые чаты Telegram (через запятую).
    pub telegram_chats: String,
    /// Выполнять ли команды из Telegram-чатов.
    pub telegram_execute: bool,
}

impl std::fmt::Debug for Tuning {
    /// Токен Telegram-бота — секрет: в отладочном выводе его быть не должно.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tuning")
            .field("tts_speak_answers", &self.tts_speak_answers)
            .field("tts_speed", &self.tts_speed)
            .field("tts_inference_steps", &self.tts_inference_steps)
            .field("llm_temperature", &self.llm_temperature)
            .field("llm_max_tokens", &self.llm_max_tokens)
            .field("speaker_filter", &self.speaker_filter)
            .field("allow_shell", &self.allow_shell)
            .field("weather_city", &self.weather_city)
            .field("telegram_token", &"***")
            .field("telegram_chats", &self.telegram_chats)
            .field("telegram_execute", &self.telegram_execute)
            .finish()
    }
}

/// Снимок статуса для статус-бара (порт Tauri-команды `status`).
#[derive(Clone, PartialEq)]
pub struct Status {
    pub engine_running: bool,
    pub paused: bool,
    pub llm_status: String,
    pub tts_ready: bool,
    /// Рабочая директория агента: от неё считаются относительные пути
    /// файловых инструментов, её же меняет `cd` в shell.
    pub cwd: String,
    /// Какая модель **фактически** загружена и отвечает. None — движок
    /// ещё не готов или упал.
    pub llm_backend: Option<String>,
    pub llm_preset: Option<String>,
    pub llm_model: Option<String>,
    /// Текущая фраза-активация (нормализованная) — для выбора в настройках.
    pub wake_word: String,
}

/// Результат тяжёлой фоновой операции, доставленный в интерфейс.
pub enum LogicResult {
    ModelCards(Vec<ModelCard>),
    ApiTest(Result<String, String>),
    TtsVoices(Vec<(String, String)>),
    /// Список моделей облака: какие модели провайдер реально отдаёт.
    /// Ошибка — текстом: ключ может быть неверным, и пользователь должен
    /// видеть почему, а не пустой список.
    ///
    /// Пресет в ответе обязателен: список могли запросить для одного
    /// облака, а пользователь уже переключился на другое — такой ответ
    /// игнорируем, иначе в выпадашке окажутся чужие модели.
    ApiModels {
        preset: String,
        result: Result<Vec<String>, String>,
    },
}

// ===========================================================================
// Модель интерфейса: бывшие IPC-команды стали методами
// ===========================================================================

#[derive(Clone)]
pub struct Turn {
    pub role: Role,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    User,
    Assistant,
    Note,
}

pub struct LogLine {
    pub error: bool,
    pub message: String,
}

#[derive(Clone)]
pub struct PendingChoice {
    pub id: u64,
    pub prompt: String,
    pub options: Vec<ChoiceOptionRow>,
}

/// Модель GPUI-интерфейса. Держит [`Shared`] и всё видимое состояние.
pub struct Logic {
    pub shared: Arc<Shared>,
    pub status: Status,
    pub engine_state: String,
    pub listening: bool,
    pub processing: bool,
    pub wake_score: f32,
    pub audio_level: f32,
    /// Сглаженный уровень: атака быстрая, спад медленный. Интерфейс читает
    /// его вместо сырого audio_level, чтобы реактор дышал без дёрганий.
    pub audio_smooth: f32,
    /// Плавно натекающая фаза «говорит» (0..1) — кроссфейд свечения.
    pub speaking_blend: f32,
    /// Плавная фаза «пользователь говорит» (0..1) — горение реактора.
    pub listening_blend: f32,
    /// Сырой уровень микрофона отдельно от TTS: по нему реактор загорается
    /// именно когда говорит пользователь, а не когда говорит сам Джарвис.
    pub mic_level: f32,
    /// Плавная фаза «горит пользователь» (0..1): быстрая атака, медленный спад.
    pub voice_blend: f32,
    pub audio_source: String,
    pub speaking: bool,
    pub mic_granted: bool,
    pub matched_command: String,
    pub transcript: String,
    pub turns: Vec<Turn>,
    /// Нарастающий фрагмент ответа LLM.
    pub streaming: String,
    pub journal: Vec<LogLine>,
    pub last_error: Option<String>,
    pub download: Option<(String, u8)>,
    pub pending_choice: Option<PendingChoice>,
    pub tasks: Vec<TaskRow>,
    pub models: Vec<ModelCard>,
    /// Чего не хватает для работы: показывается в главном окне списком
    /// с кнопками «Скачать».
    pub missing: Vec<MissingModel>,
    /// Пользователь закрыл блок «НАДО СКАЧАТЬ» крестиком. Он вернётся,
    /// если появится новая недостающая модель.
    pub missing_hidden: bool,
    pub voices: Vec<(String, String)>,
    /// Модели текущего облачного провайдера (из его /models).
    pub api_models: Vec<String>,
    /// Пресет, для которого пришли последние модели.
    pub api_models_preset: String,
    /// Ошибка загрузки списка моделей (если была).
    pub api_models_error: Option<String>,
    pub timers: Vec<TimerRow>,
    pub intro_request: bool,
    /// Счётчик тиков насоса: статус опрашиваем каждые 2 секунды.
    tick: u32,
    /// Когда уровень звука обновляли в последний раз: ограничиваем частоту
    /// перерисовки панели.
    last_level_notify: Option<std::time::Instant>,
}

#[derive(Clone)]
pub struct TimerRow {
    pub id: u64,
    pub label: String,
    pub remaining_secs: u64,
    pub alarm: bool,
    pub ringing: bool,
}

/// Максимум строк журнала и реплик в интерфейсе: старые вытесняются.
const JOURNAL_CAP: usize = 400;
const TURNS_CAP: usize = 120;

impl Logic {
    pub fn new(shared: Arc<Shared>) -> Self {
        let status = read_status(&shared);
        Self {
            shared,
            status,
            engine_state: "wake_word".into(),
            listening: false,
            processing: false,
            wake_score: 0.0,
            audio_level: 0.0,
            audio_smooth: 0.0,
            speaking_blend: 0.0,
            listening_blend: 0.0,
            mic_level: 0.0,
            voice_blend: 0.0,
            audio_source: "mic".into(),
            speaking: false,
            mic_granted: true,
            matched_command: String::new(),
            transcript: String::new(),
            turns: Vec::new(),
            streaming: String::new(),
            journal: Vec::new(),
            last_error: None,
            download: None,
            pending_choice: None,
            tasks: Vec::new(),
            models: Vec::new(),
            missing: Vec::new(),
            missing_hidden: false,
            voices: Vec::new(),
            api_models: Vec::new(),
            api_models_preset: String::new(),
            api_models_error: None,
            timers: Vec::new(),
            intro_request: false,
            last_level_notify: None,
            tick: 0,
        }
    }

    // ------------------------------------------------------------------
    // Насос: единая точка входа фоновых данных в интерфейс.
    // ------------------------------------------------------------------

    /// Один шаг насоса: события движка, результаты фоновых операций,
    /// фазы «говорит»/«движок» и периодический статус.
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let mut level_dirty = false;

        // События движка (замена моста `bridge.emit("engine-event", …)`).
        let events: Vec<JarvisEvent> = {
            let rx = self
                .shared
                .events_rx
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            while let Ok(ev) = rx.try_recv() {
                out.push(ev);
            }
            out
        };
        for ev in events {
            // Уровень звука приходит десятки раз в секунду. Каждое событие
            // раньше вызывало полную перерисовку панели — из-за этого
            // интерфейс подтормаживал. Значение обновляем всегда, а панель
            // перерисовываем не чаще 20 раз в секунду.
            match ev {
                JarvisEvent::AudioLevel { level, source } => {
                    let level = level.clamp(0.0, 1.0);
                    // Микрофон и синтез речи считаем раздельно: реактор
                    // загорается от голоса пользователя, а не от ответа
                    // Джарвиса.
                    if source == "tts" {
                        if (level - self.audio_level).abs() > 0.02 {
                            self.audio_level = level;
                            self.audio_source = source;
                            level_dirty = true;
                        }
                    } else if (level - self.mic_level).abs() > 0.01 {
                        self.mic_level = level;
                        level_dirty = true;
                    }
                }
                _ => {
                    self.apply_event(ev, cx);
                    changed = true;
                }
            }
        }

        // Результаты фоновых операций (замена async IPC-ответов).
        let results: Vec<LogicResult> = {
            let rx = self
                .shared
                .results_rx
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            while let Ok(res) = rx.try_recv() {
                out.push(res);
            }
            out
        };
        for res in results {
            self.apply_result(res, cx);
            changed = true;
        }

        // Фаза «говорит»: в движке для неё нет события — следим за флагом
        // (порт отдельного Tauri-потока с emit("speech")).
        let speaking = self.shared.is_speaking.load(Ordering::SeqCst);
        if speaking != self.speaking {
            self.speaking = speaking;
            changed = true;
        }

        // Пауза и живость движка — мгновенно, без ожидания статус-опроса.
        let paused = self.shared.paused.load(Ordering::SeqCst);
        if paused != self.status.paused {
            self.status.paused = paused;
            changed = true;
        }
        let engine_running = self.shared.engine_running.load(Ordering::SeqCst);
        if engine_running != self.status.engine_running {
            self.status.engine_running = engine_running;
            changed = true;
        }

        // Статус — каждые 2 секунды (50 тиков по 40 мс), как делал
        // Tauri-интерфейс своими опросами IPC-команды `status`.
        self.tick += 1;
        if self.tick % 50 == 0 {
            let fresh = read_status(&self.shared);
            if fresh != self.status {
                self.status = fresh;
                changed = true;
            }
            // Список недостающих моделей: он же и кнопки «Скачать» в
            // главном окне. Пересчитываем редко — проверки лёгкие, но
            // список меняется только по действию пользователя.
            if self.refresh_missing() {
                changed = true;
            }
        }

        // Сглаживание уровня и фазы «говорит». Насос тикает каждые 40 мс,
        // поэтому коэффициенты фиксированы: атака ~100 мс, спад ~450 мс.
        // Движок не шлёт уровень TTS-воспроизведения, поэтому в тишине сырой
        // уровень затухает к нулю сам.
        let target = self.audio_level.clamp(0.0, 1.0);
        let k: f32 = if target > self.audio_smooth {
            0.35
        } else {
            0.12
        };
        self.audio_smooth += (target - self.audio_smooth) * k;
        if self.audio_smooth < 0.004 {
            self.audio_smooth = 0.0;
        }
        let speaking_target = if self.speaking { 1.0 } else { 0.0 };
        self.speaking_blend += (speaking_target - self.speaking_blend) * 0.15;
        if self.speaking_blend < 0.004 {
            self.speaking_blend = 0.0;
        }
        // Горение реактора: натекает, пока звучит голос пользователя, и
        // плавно гаснет после (та же схема, что у speaking_blend).
        let listening_target = if self.listening { 1.0 } else { 0.0 };
        self.listening_blend += (listening_target - self.listening_blend) * 0.18;
        if self.listening_blend < 0.004 {
            self.listening_blend = 0.0;
        }
        // Фаза «пользователь говорит»: берём уровень микрофона, отсекаем
        // шум и натекаем быстро (реактор отвечает мгновенно), гаснем
        // медленно (после фразы не мигает).
        if !level_dirty && self.mic_level > 0.0 {
            self.mic_level *= 0.85;
        }
        let voice_target = if self.mic_level > 0.055 {
            ((self.mic_level - 0.055) * 2.6).min(1.0)
        } else {
            0.0
        };
        let vk: f32 = if voice_target > self.voice_blend {
            0.45
        } else {
            0.09
        };
        self.voice_blend += (voice_target - self.voice_blend) * vk;
        if self.voice_blend < 0.004 {
            self.voice_blend = 0.0;
        }
        if !level_dirty && self.audio_level > 0.0 {
            self.audio_level *= 0.85;
        }

        // Перерисовка по уровню звука и по собственному сглаживанию —
        // вместе, с частотой 20 кадров в секунду.
        let smooth_dirty = self.audio_smooth > 0.0
            || self.speaking_blend > 0.0
            || self.listening_blend > 0.0
            || self.voice_blend > 0.0;
        if level_dirty || smooth_dirty {
            let now = std::time::Instant::now();
            let due = self.last_level_notify.map_or(true, |at| {
                now.duration_since(at) >= std::time::Duration::from_millis(50)
            });
            if due {
                self.last_level_notify = Some(now);
                changed = true;
            }
        }

        if changed {
            cx.notify();
        }
    }

    fn push_log(&mut self, error: bool, message: impl Into<String>) {
        let message = message.into();
        if error {
            self.last_error = Some(message.clone());
        }
        self.journal.push(LogLine { error, message });
        if self.journal.len() > JOURNAL_CAP {
            self.journal.remove(0);
        }
    }

    fn push_turn(&mut self, role: Role, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        self.turns.push(Turn { role, text });
        if self.turns.len() > TURNS_CAP {
            self.turns.remove(0);
        }
    }

    /// Заметка интерфейса в чат (служебные события).
    pub fn push_note(&mut self, text: &str, cx: &mut Context<Self>) {
        self.push_turn(Role::Note, text.to_string());
        cx.notify();
    }

    /// Перечитать активные таймеры в интерфейс.
    pub fn refresh_timers_public(&mut self) {
        self.refresh_timers();
    }

    /// Очистить журнал.
    pub fn journal_clear(&mut self, cx: &mut Context<Self>) {
        self.journal.clear();
        cx.notify();
    }

    fn apply_event(&mut self, ev: JarvisEvent, _cx: &mut Context<Self>) {
        match ev {
            JarvisEvent::StateChanged { state } => {
                self.engine_state = state.clone();
                self.listening = state == "listening";
                self.processing = state == "processing" || state == "recognizing";
            }
            JarvisEvent::WakeWordDetected { name, score } => {
                self.wake_score = score;
                self.transcript = String::new();
                self.processing = false;
                self.matched_command = String::new();
                self.push_log(false, format!(" Wake-слово «{name}» (score {score:.2})"));
            }
            JarvisEvent::Transcript { text } => {
                self.transcript = text.clone();
                if self.transcript.trim().is_empty() {
                    return;
                }
                self.push_turn(Role::User, self.transcript.clone());
                self.processing = true;
            }
            JarvisEvent::Reply { text } => {
                // Короткий голосовой ответ до генерации LLM.
                self.push_turn(Role::Assistant, text);
                self.processing = false;
            }
            JarvisEvent::LlmChunk { text } => {
                self.streaming = text.clone();
                self.processing = true;
            }
            JarvisEvent::LlmDone { text } => {
                self.streaming = String::new();
                self.processing = false;
                self.push_turn(Role::Assistant, text);
            }
            JarvisEvent::LlmStatus { status } => {
                self.processing = status == "thinking";
                let human = match status.as_str() {
                    "ready" => "готова",
                    "loading" => "загружается",
                    "missing" => "не скачана",
                    "failed" => "ошибка загрузки",
                    other => other,
                };
                self.push_log(false, format!("Модель: {human}"));
            }
            JarvisEvent::CommandMatched { name } => {
                self.matched_command = name.clone();
                self.push_log(false, format!("Команда «{name}»"));
            }
            JarvisEvent::CommandNotFound { text } => {
                self.push_log(false, format!("Команда не найдена: {text}"));
            }
            JarvisEvent::ActionStarted { tool, summary } => {
                self.push_log(false, format!("{tool}: {summary}"));
            }
            JarvisEvent::ActionResult { ok, summary } => {
                self.matched_command = String::new();
                self.push_turn(Role::Assistant, summary.clone());
                self.push_log(!ok, summary);
            }
            JarvisEvent::TopicResumed { topic } => {
                self.push_log(false, format!("Вернулись к теме: {topic}"));
            }
            JarvisEvent::RouterVerdict {
                intent,
                confidence,
                force_tool,
            } => {
                self.push_log(
                    false,
                    format!(
                        "Роутер: {intent} ({confidence:.2}{})",
                        if force_tool {
                            ", принудительно"
                        } else {
                            ""
                        }
                    ),
                );
            }
            JarvisEvent::ToolParseFailed { reason, raw } => {
                self.push_log(true, format!("Tool не разобран ({reason}): {raw}"));
            }
            JarvisEvent::ChoiceRequested {
                choice_id,
                prompt,
                options,
            } => {
                self.pending_choice = Some(PendingChoice {
                    id: choice_id,
                    prompt: prompt.clone(),
                    options: options
                        .into_iter()
                        .map(|o| ChoiceOptionRow {
                            index: o.index,
                            label: o.label,
                        })
                        .collect(),
                });
                self.push_log(false, prompt);
            }
            JarvisEvent::ChoiceResolved {
                choice_id,
                index,
                label,
            } => {
                if self
                    .pending_choice
                    .as_ref()
                    .is_some_and(|c| c.id == choice_id)
                {
                    self.pending_choice = None;
                }
                if let (Some(index), Some(label)) = (index, label) {
                    self.push_log(false, format!("Выбор №{}: {label}", index + 1));
                }
            }
            JarvisEvent::MicPermission { granted } => {
                self.mic_granted = granted;
            }
            JarvisEvent::TimerStarted { label, kind, .. } => {
                self.refresh_timers();
                let name = if label.is_empty() {
                    "Таймер"
                } else {
                    label.as_str()
                };
                self.push_log(false, format!("{name} поставлен"));
                let _ = kind;
            }
            JarvisEvent::TimerStopped { label, .. } => {
                self.refresh_timers();
                let name = if label.is_empty() {
                    "Таймер"
                } else {
                    label.as_str()
                };
                self.push_log(false, format!("{name} остановлен"));
            }
            JarvisEvent::TimerFired { label, kind, .. } => {
                self.refresh_timers();
                let (name, what) = match kind {
                    jarvis_core::events::TimerKind::Alarm => (
                        "Будильник",
                        if label.is_empty() {
                            "Пора вставать!".into()
                        } else {
                            label.clone()
                        },
                    ),
                    jarvis_core::events::TimerKind::Timer => (
                        "Таймер",
                        if label.is_empty() {
                            "Время вышло".into()
                        } else {
                            format!("{label} — время вышло")
                        },
                    ),
                };
                self.push_log(false, format!("{name}: {what}"));
            }
            JarvisEvent::OpenUtils { tab } => {
                self.refresh_timers();
                self.push_log(false, format!("Утилиты: вкладка «{tab}»"));
            }
            JarvisEvent::CloseUtils => {
                self.push_log(false, "Утилиты закрыты".to_string());
            }
            JarvisEvent::ReactorIntro => {
                // Реактор живёт на главном экране: просим интерфейс
                // переключиться на «Чат» и показать интро.
                self.intro_request = true;
            }
            JarvisEvent::DownloadProgress { what, percent } => {
                if percent >= 100 {
                    self.download = None;
                    self.push_log(false, format!("Загрузка завершена: {what}"));
                } else {
                    self.download = Some((what, percent));
                }
            }
            JarvisEvent::AudioLevel { level, source } => {
                self.audio_level = level.clamp(0.0, 1.0);
                self.audio_source = source;
            }
            JarvisEvent::Error { message } => {
                self.push_log(true, message);
            }
            JarvisEvent::Log { message } => {
                self.push_log(false, message);
            }
        }
    }

    fn apply_result(&mut self, res: LogicResult, cx: &mut Context<Self>) {
        match res {
            LogicResult::ModelCards(cards) => {
                self.models = cards;
            }
            LogicResult::ApiTest(Ok(message)) => {
                self.push_log(false, format!("Облако доступно: {message}"));
            }
            LogicResult::ApiTest(Err(e)) => {
                self.push_log(true, format!("Облако недоступно: {e}"));
            }
            LogicResult::TtsVoices(voices) => {
                self.voices = voices;
            }
            LogicResult::ApiModels { preset, result } => {
                self.api_models_preset = preset;
                match result {
                    Ok(models) => {
                        self.api_models = models;
                        self.api_models_error = None;
                    }
                    Err(e) => {
                        self.api_models.clear();
                        self.api_models_error = Some(e);
                    }
                }
            }
        }
        cx.notify();
    }

    fn refresh_timers(&mut self) {
        self.timers = jarvis_core::timers::active()
            .into_iter()
            .map(|t| TimerRow {
                id: t.id,
                label: t.label,
                remaining_secs: t.remaining_secs,
                alarm: matches!(t.kind, jarvis_core::events::TimerKind::Alarm),
                ringing: t.ringing,
            })
            .collect();
    }

    // ------------------------------------------------------------------
    // Команды интерфейса (бывшие #[tauri::command])
    // ------------------------------------------------------------------

    /// Пауза прослушивания.
    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::SeqCst);
    }

    /// Остановить озвучку (кнопка «стоп», пока Джарвис говорит).
    pub fn stop_speech(&self) {
        self.shared.stop_audio_flag.store(true, Ordering::SeqCst);
        let _ = self.shared.audio_tx.send(AudioMessage::Stop);
    }

    /// Текстовая реплика в тот же конвейер, что и голосовой транскрипт:
    /// та обработка llm::ask (роутер действие/вопрос, веб-поиск, чат), та
    /// история диалога и та озвучка. Порт Tauri-команды `send_chat`.
    #[allow(dead_code)]
    pub fn send_chat(&self, text: &str) {
        let prompt = text.trim().to_string();
        if prompt.is_empty() {
            return;
        }

        // Отменяем предыдущую генерацию: новая реплика важнее старой.
        self.shared.llm_cancel.store(true, Ordering::SeqCst);

        let llm: SharedLlm = Arc::clone(&self.shared.shared_llm);
        let history = Arc::clone(&self.shared.chat_history);
        let audio_tx = self.shared.audio_tx.clone();
        let cancel = Arc::clone(&self.shared.llm_cancel);
        let events = self.shared.events_tx.clone();

        std::thread::spawn(move || {
            // Небольшая пауза: отмена от «предыдущей реплики» успевает
            // дойти до генерации, прежде чем новый запрос сбросит флаг.
            std::thread::sleep(Duration::from_millis(120));
            cancel.store(false, Ordering::SeqCst);
            jarvis_core::llm::ask(
                llm,
                jarvis_core::llm::CHAT_SYSTEM_PROMPT,
                prompt,
                history,
                audio_tx,
                events,
                cancel,
            );
        });
    }

    /// Выбор варианта кликом: тот же выбор разрешается по номеру, чтобы
    /// действие выполнилось ровно один раз.
    pub fn choice_resolve(&self, choice_id: u64, index: usize) {
        let events = self.shared.events_tx.clone();
        std::thread::spawn(
            move || match jarvis_core::choice::resolve_index(choice_id, index) {
                Ok(speech) => {
                    let _ = events.send(JarvisEvent::ActionResult {
                        ok: true,
                        summary: speech,
                    });
                }
                Err(e) => {
                    let _ = events.send(JarvisEvent::Error { message: e });
                }
            },
        );
    }

    // ---------- Менеджер моделей ----------

    /// Каталог моделей: речь (распознавание/озвучка) и мозг. Тяжёлый
    /// рекурсивный обход размеров — в фоне (на Tauri команда была async).
    pub fn refresh_models(&mut self) {
        let results = self.shared.results_tx.clone();
        let llm = self.refresh_llm_models_snapshot();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for m in llm {
                let name = m.name;
                // Рантайм в подписи: каждая модель считается своим движком.
                let runtime = jarvis_core::llm::catalog::model_by_name(&name)
                    .map(|model| model.runtime.note())
                    .unwrap_or_default();
                out.push(ModelCard {
                    title: format!("Мозг (LLM) — {name} · {runtime}"),
                    kind: "llm".into(),
                    name,
                    installed: m.installed,
                    size_mb: m.size_mb,
                    downloadable: m.downloadable,
                    removable: m.removable,
                });
            }

            let gigaam = jarvis_core::model_fetch::gigaam_status();
            out.push(ModelCard {
                name: "gigaam".into(),
                title: "Распознавание речи — GigaAM-v4 RNN-T RU (~486 МБ)".into(),
                kind: "asr".into(),
                installed: gigaam.is_some(),
                size_mb: gigaam.map(|b| b / 1_048_576),
                downloadable: true,
                removable: true,
            });

            let omni = jarvis_core::model_fetch::omnivoice_ready();
            let omni_size = omni.then(|| dir_size(&jarvis_core::model_fetch::omnivoice_dir()));
            out.push(ModelCard {
                name: "omnivoice".into(),
                title: "Озвучка — OmniVoice 0.6B Q8, голос Джарвиса (~1.3 ГБ)".into(),
                kind: "tts".into(),
                installed: omni,
                size_mb: omni_size.map(|b| b / 1_048_576),
                downloadable: true,
                removable: true,
            });

            let _ = results.send(LogicResult::ModelCards(out));
        });
    }

    /// Чего не хватает приложению для полной работы.
    ///
    /// Проверки лёгкие (существование файлов и каталогов), без обхода
    /// размеров: список нужен интерфейсу каждый тик. Мозг считается
    /// достаточным, когда отвечает облако — тогда качать ничего не нужно.
    pub fn missing_models(&self) -> Vec<MissingModel> {
        let mut out = Vec::new();

        if !jarvis_core::model_fetch::gigaam_ready() {
            out.push(MissingModel {
                name: "gigaam".into(),
                title: "Распознавание речи — GigaAM-v4".into(),
                kind: "asr".into(),
                size_mb: 486,
            });
        }

        if !jarvis_core::model_fetch::omnivoice_ready() {
            out.push(MissingModel {
                name: "omnivoice".into(),
                title: "Озвучка — OmniVoice 0.6B".into(),
                kind: "tts".into(),
                size_mb: 1330,
            });
        }

        // Мозг: если отвечает облако — локальные веса не нужны.
        let (backend, model) = self.llm_source();
        if backend != "api" {
            let name = model.trim();
            if !name.is_empty() {
                let ready = match backend.as_str() {
                    "uzu" => jarvis_core::llm::uzu_backend::mirai_model_dir_by_name(name)
                        .is_some(),
                    _ => jarvis_core::model_fetch::qwen35_ready(&paths::models_dir().join(name)),
                };
                if !ready {
                    let (title, size_mb) =
                        match jarvis_core::llm::catalog::model_by_name(name) {
                            Some(model) => (model.title.to_string(), model.size_mb),
                            None => (name.to_string(), 0),
                        };
                    out.push(MissingModel {
                        name: name.to_string(),
                        title: format!("Мозг — {title}"),
                        kind: "llm".into(),
                        size_mb,
                    });
                }
            }
        }

        out
    }

    /// Пересчитать список недостающего и сообщить, если он изменился.
    fn refresh_missing(&mut self) -> bool {
        let fresh = self.missing_models();
        if fresh == self.missing {
            return false;
        }
        // Появилась новая недостающая модель — блок показываем снова: его
        // закрывали, когда не хватало прежнего набора.
        if fresh
            .iter()
            .any(|m| !self.missing.iter().any(|old| old.name == m.name))
        {
            self.missing_hidden = false;
        }
        self.missing = fresh;
        true
    }

    /// Закрыть блок «НАДО СКАЧАТЬ» — крестик в его углу.
    pub fn hide_missing(&mut self) {
        self.missing_hidden = true;
    }

    /// Мгновенный снимок LLM-моделей (лёгкий: без обхода размеров каталогов).
    fn refresh_llm_models_snapshot(&self) -> Vec<LlmModelInfo> {
        let models_dir = paths::models_dir();
        let mut out = Vec::new();

        // Все модели из каталога — их видно в меню и можно скачать:
        // burn (safetensors в models/) и uzu (веса в кэше Mirai).
        // Список один для всех платформ: различается лишь то, на чём
        // считает выбранный рантайм.
        for model in jarvis_core::llm::catalog::MODELS {
            let (installed, size_mb) = match model.runtime {
                jarvis_core::llm::catalog::Runtime::Burn => {
                    let dir = models_dir.join(model.name);
                    let ready = jarvis_core::model_fetch::qwen35_ready(&dir);
                    (ready, ready.then(|| dir_size_mb(&dir)))
                }
                jarvis_core::llm::catalog::Runtime::Uzu => {
                    // Кэш Mirai: ~/.cache/mirai
                    let dir = jarvis_core::llm::uzu_backend::mirai_model_dir_by_name(model.name);
                    (dir.is_some(), dir.as_deref().map(dir_size_mb))
                }
            };
            out.push(LlmModelInfo {
                name: model.name.to_string(),
                installed,
                size_mb,
                downloadable: true,
                removable: true,
            });
        }

        if let Ok(entries) = std::fs::read_dir(&models_dir) {
            for entry in entries.flatten().map(|e| e.path()) {
                let Some(name) = entry.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name == "qwen3.5-0.8b"
                    || name == "omnivoice"
                    || name == "audiocpp"
                    || name == "gigaam"
                    || name == "uzu"
                {
                    continue;
                }
                if entry.join("config.json").is_file() && entry.join("tokenizer.json").is_file() {
                    out.push(LlmModelInfo {
                        name: name.to_string(),
                        installed: true,
                        size_mb: Some(dir_size_mb(&entry)),
                        downloadable: false,
                        removable: false,
                    });
                }
            }
        }
        out
    }

    /// Имя ассистента: как к нему обращаться.
    ///
    /// Пустое имя — значит «Джарвис»: так выглядит приложение из коробки.
    pub fn assistant_name(&self) -> String {
        let s = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let name = s.assistant_name.trim();
        if name.is_empty() {
            "Джарвис".to_string()
        } else {
            name.to_string()
        }
    }

    /// Сохранить имя ассистента.
    pub fn set_assistant_name(&mut self, name: &str) {
        let mut s = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let name = name.trim();
        s.assistant_name = if name.is_empty() {
            "Джарвис".to_string()
        } else {
            name.to_string()
        };
        self.save_settings(s);
    }

    /// Снимок «тонких» настроек для интерфейса.
    pub fn tuning(&self) -> Tuning {
        let s = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner());
        Tuning {
            tts_speak_answers: s.tts_speak_answers,
            tts_speed: s.tts_speed,
            tts_inference_steps: s.tts_inference_steps,
            llm_temperature: s.llm_temperature,
            llm_max_tokens: s.llm_max_tokens,
            speaker_filter: s.speaker_filter,
            allow_shell: s.allow_shell,
            weather_city: s.weather_city.clone(),
            telegram_token: s.telegram_bot_token.clone(),
            telegram_chats: s.telegram_chat_ids.clone(),
            telegram_execute: s.telegram_execute,
        }
    }

    /// Применить одну правку к настройкам: прочитать, изменить, сохранить.
    ///
    /// Через `save_settings`, а не через запись файла напрямую: смена
    /// детектора, облака и модели применяется «на горячую», и обычные
    /// настройки должны вести себя так же.
    fn tune<F: FnOnce(&mut Settings)>(&mut self, f: F) {
        let mut s = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        f(&mut s);
        self.save_settings(s);
    }

    /// Озвучивать ли ответы голосом.
    pub fn set_tts_speak_answers(&mut self, on: bool) {
        self.tune(|s| s.tts_speak_answers = on);
    }

    /// Скорость речи (0.5…2.0).
    pub fn set_tts_speed(&mut self, value: f32) {
        self.tune(|s| s.tts_speed = value.clamp(0.5, 2.0));
    }

    /// Шагов генерации голоса (1…30).
    pub fn set_tts_inference_steps(&mut self, value: u32) {
        self.tune(|s| s.tts_inference_steps = value.clamp(1, 30));
    }

    /// Температура ответа модели (0.0…2.0).
    pub fn set_llm_temperature(&mut self, value: f64) {
        self.tune(|s| s.llm_temperature = value.clamp(0.0, 2.0));
    }

    /// Потолок длины ответа в токенах (64…8192).
    pub fn set_llm_max_tokens(&mut self, value: usize) {
        self.tune(|s| s.llm_max_tokens = value.clamp(64, 8192));
    }

    /// Фильтр говорящего: реакция только на твой голос.
    pub fn set_speaker_filter(&mut self, on: bool) {
        self.tune(|s| s.speaker_filter = on);
    }

    /// Разрешено ли выполнять shell-команды.
    pub fn set_allow_shell(&mut self, on: bool) {
        self.tune(|s| s.allow_shell = on);
    }

    /// Город для запросов погоды.
    pub fn set_weather_city(&mut self, city: &str) {
        let city = city.trim().to_string();
        self.tune(|s| s.weather_city = city);
    }

    /// Telegram: токен бота и список разрешённых чатов.
    ///
    /// Токен — секрет: в лог он не попадает (пишется только «Настройки
    /// сохранены»), а `Debug` у [`Tuning`] его не показывает.
    pub fn save_telegram(&mut self, token: String, chats: String) {
        let token = token.trim().to_string();
        let chats = chats.trim().to_string();
        self.tune(|s| {
            s.telegram_bot_token = token;
            s.telegram_chat_ids = chats;
        });
    }

    /// Право выполнять команды из Telegram-чатов.
    ///
    /// Читается на каждое сообщение, поэтому действует сразу, без
    /// перезапуска приложения.
    pub fn set_telegram_execute(&mut self, on: bool) {
        self.tune(|s| s.telegram_execute = on);
    }

    /// Параметры облачного провайдера: (пресет, адрес, ключ, модель).
    pub fn api_config(&self) -> (String, String, String, String) {
        let s = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner());
        (
            s.api_preset.clone(),
            s.api_base_url.clone(),
            s.api_key.clone(),
            s.api_model.clone(),
        )
    }

    /// Сохранить параметры облачного провайдера. Смена ключа или адреса
    /// пересобирает живой LLM-движок — это делает `save_settings`.
    pub fn save_api_config(
        &mut self,
        preset: String,
        base_url: String,
        key: String,
        model: String,
    ) {
        let mut s = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        s.api_preset = preset;
        s.api_base_url = base_url;
        s.api_key = key;
        s.api_model = model;
        // Облачные параметры сохранены — значит отвечает облако. Раньше
        // бэкенд оставался прежним: пользователь выбирал GigaChat, а
        // отвечала локальная модель.
        s.llm_backend = "api".to_string();
        self.push_log(false, "Отвечает облако");
        self.save_settings(s);
    }

    /// Переключить источник модели: "api" — облако, "local" — веса на диске.
    ///
    /// Отдельное действие нужно потому, что облачные параметры и локальные
    /// веса лежат в разных местах: выбрал GigaChat — облако должно начать
    /// отвечать, а не локальная модель.
    pub fn set_llm_source(&mut self, source: &str) {
        let mut settings = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let backend = if source == "api" {
            "api".to_string()
        } else {
            jarvis_core::llm::config::local_backend().to_string()
        };
        if settings.llm_backend == backend {
            return;
        }
        settings.llm_backend = backend.clone();
        self.push_log(
            false,
            if backend == "api" {
                "Отвечает облако".to_string()
            } else {
                format!("Отвечает локальная модель ({backend})")
            },
        );
        self.save_settings(settings);
    }

    /// Включить локальную модель: веса на диске + локальный бэкенд.
    pub fn set_local_model(&mut self, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let mut settings = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        settings.llm_model = name.clone();
        settings.llm_backend = jarvis_core::llm::config::local_backend().to_string();
        self.push_log(false, format!("Локальная модель: {name}"));
        self.save_settings(settings);
    }

    /// Кто сейчас отвечает: бэкенд и имя модели (для интерфейса).
    pub fn llm_source(&self) -> (String, String) {
        let s = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner());
        (s.llm_backend.clone(), s.llm_model.clone())
    }

    /// Явная загрузка модели по решению пользователя. Прогресс уходит в
    /// интерфейс событиями DownloadProgress (порт `llm_download_model`).
    pub fn download_llm_model(&mut self, name: &str) {
        // Скачиваются все модели каталога: burn-веса из релиза
        // jarvis-models и uzu-модели из каталога Mirai.
        let Some(model) = jarvis_core::llm::catalog::model_by_name(name) else {
            self.push_log(
                true,
                format!(
                    "Модель «{name}» не скачивается из приложения: опусти её каталог с config.json, tokenizer.json и весами в {}",
                    paths::models_dir().display()
                ),
            );
            return;
        };
        let runtime = model.runtime;
        if LLM_DOWNLOADING.swap(true, Ordering::SeqCst) {
            self.push_log(true, "Загрузка уже идёт — дождись окончания");
            return;
        }

        let (tx, rx) = channel::<JarvisEvent>();
        let llm = Arc::clone(&self.shared.shared_llm);
        let settings = Arc::clone(&self.shared.settings);
        let name2 = name.to_string();
        let events = self.shared.events_tx.clone();
        std::thread::spawn(move || {
            let name = name2;
            let mut last: u8 = 0;
            let mut report = |pct: u8| {
                if pct >= last + 2 || pct >= 100 {
                    last = pct;
                    let _ = tx.send(JarvisEvent::DownloadProgress {
                        what: format!("Модель {name}"),
                        percent: pct,
                    });
                }
            };
            let result = match runtime {
                jarvis_core::llm::catalog::Runtime::Burn => {
                    jarvis_core::model_fetch::ensure_burn_model_with_progress(
                        &paths::models_dir().join(&name),
                        &name,
                        &mut report,
                    )
                }
                // uzu: веса отдаёт каталог Mirai, движок кладёт их в кэш.
                jarvis_core::llm::catalog::Runtime::Uzu => {
                    jarvis_core::llm::uzu_backend::download_mirai_model(&name, &mut report)
                }
            };
            let _ = tx.send(JarvisEvent::DownloadProgress {
                what: format!("Модель {name}"),
                percent: 100,
            });
            match result {
                Ok(()) => {
                    let _ = tx.send(JarvisEvent::Log {
                        message: format!("Модель {name} скачана, загружаю движок"),
                    });
                    // Скачанная модель становится активной: иначе движок
                    // продолжил бы грузить прежнюю (которой нет) и падал
                    // с «не скачана». Рантайм — по каталогу: uzu-модель
                    // считается движком Mirai, burn — своими весами.
                    let runtime_id = jarvis_core::llm::catalog::model_by_name(&name)
                        .map(|m| m.runtime.id())
                        .unwrap_or_else(|| jarvis_core::llm::config::local_backend());
                    let _ = tx.send(JarvisEvent::Log {
                        message: format!("Активная модель: {name} ({runtime_id})"),
                    });
                    // Настройки обновляем здесь же, в потоке загрузки: глобальный
                    // конфиг движка (бэкенд и имя модели) читается при старте
                    // загрузчика, и обновление из потока интерфейса пришло бы
                    // слишком поздно.
                    {
                        let mut cur = settings
                            .read()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        cur.llm_model = name.clone();
                        cur.llm_backend = runtime_id.to_string();
                        cur.apply();
                        if let Err(e) = cur.save(&paths::settings_file()) {
                            let _ = tx.send(JarvisEvent::Error {
                                message: format!("Не сохранил настройки: {e:#}"),
                            });
                        }
                        *settings.write().unwrap_or_else(|e| e.into_inner()) = cur;
                    }
                    // Движок перечитает модель без перезапуска приложения.
                    jarvis_core::llm::reload_llm(&llm, &events);
                    for ev in rx {
                        let _ = events.send(ev);
                    }
                }
                Err(_) if jarvis_core::model_fetch::downloads_cancelled() => {
                    let _ = tx.send(JarvisEvent::Log {
                        message: "Загрузка модели отменена".into(),
                    });
                    for ev in rx {
                        let _ = events.send(ev);
                    }
                }
                Err(e) => {
                    let _ = tx.send(JarvisEvent::Error {
                        message: format!("Загрузка модели не удалась: {e:#}"),
                    });
                    for ev in rx {
                        let _ = events.send(ev);
                    }
                }
            }
            LLM_DOWNLOADING.store(false, Ordering::SeqCst);
        });
    }

    /// Скачивание модели речи (GigaAM-v4 / OmniVoice) кнопкой из настроек.
    pub fn download_speech_model(&mut self, name: &str) {
        if !matches!(name, "gigaam" | "omnivoice") {
            self.push_log(
                true,
                "Модель качается из раздела «Модель» (LLM) или не скачивается из приложения",
            );
            return;
        }
        if LLM_DOWNLOADING.swap(true, Ordering::SeqCst) {
            self.push_log(true, "Загрузка уже идёт — дождись окончания");
            return;
        }

        let name2 = name.to_string();
        let shared_tts = Arc::clone(&self.shared.shared_tts);
        let tts_failed = Arc::clone(&self.shared.tts_failed);
        let events = self.shared.events_tx.clone();
        std::thread::spawn(move || {
            let name = name2;
            let mut last: u8 = 0;
            let mut progress = |pct: u8| {
                if pct >= last + 2 || pct >= 100 {
                    last = pct;
                    let _ = events.send(JarvisEvent::DownloadProgress {
                        what: if name == "omnivoice" {
                            "Голос OmniVoice".into()
                        } else {
                            "Распознавание речи".into()
                        },
                        percent: pct,
                    });
                }
            };
            let result = if name == "omnivoice" {
                jarvis_core::model_fetch::ensure_omnivoice_with_progress(&mut progress)
            } else {
                jarvis_core::model_fetch::ensure_gigaam_with_progress(&mut progress)
            };
            let _ = events.send(JarvisEvent::DownloadProgress {
                what: if name == "omnivoice" {
                    "Голос OmniVoice".into()
                } else {
                    "Распознавание речи".into()
                },
                percent: 100,
            });
            match result {
                Ok(()) => {
                    let _ = events.send(JarvisEvent::Log {
                        message: if name == "omnivoice" {
                            "Модель OmniVoice скачана — перезагружаю озвучку".into()
                        } else {
                            "Распознавание скачано — перезагружаю движок".into()
                        },
                    });
                    // ZONOS3 живёт в отдельном движке: перезагружаем сразу.
                    if name == "omnivoice" {
                        tts::set_voice(&shared_tts, &tts_failed, &tts::current_voice());
                    }
                }
                Err(_) if jarvis_core::model_fetch::downloads_cancelled() => {
                    let _ = events.send(JarvisEvent::Log {
                        message: "Загрузка модели отменена".into(),
                    });
                }
                Err(e) => {
                    let _ = events.send(JarvisEvent::Error {
                        message: format!("Загрузка модели не удалась: {e:#}"),
                    });
                }
            }
            LLM_DOWNLOADING.store(false, Ordering::SeqCst);
        });
    }

    /// Отмена текущей загрузки моделей.
    pub fn download_cancel(&mut self) {
        jarvis_core::model_fetch::cancel_downloads();
        self.push_log(false, "Загрузка отменена");
    }

    /// Удаление скачанной модели.
    pub fn model_remove(&mut self, name: &str) {
        if LLM_DOWNLOADING.load(Ordering::SeqCst) {
            self.push_log(true, "Идёт загрузка — отмени её или дождись окончания");
            return;
        }
        match jarvis_core::llm::model_dir_remove(name) {
            Ok(()) => self.push_log(false, format!("Модель {name} удалена")),
            Err(e) => self.push_log(true, format!("{e:#}")),
        }
        self.refresh_models();
    }

    /// Открыть папку моделей в системном файловом менеджере.
    pub fn open_models_dir(&mut self) {
        let dir = paths::models_dir();
        let _ = std::fs::create_dir_all(&dir);
        match open::that(&dir) {
            Ok(()) => {}
            Err(e) => self.push_log(true, format!("Не открыл каталог моделей: {e}")),
        }
    }

    /// Перезагрузка LLM без перезапуска приложения.
    pub fn llm_reload(&mut self) {
        let (tx, rx) = channel::<JarvisEvent>();
        let llm = Arc::clone(&self.shared.shared_llm);
        let events = self.shared.events_tx.clone();
        std::thread::spawn(move || {
            spawn_llm_loader(&llm, &tx);
            for ev in rx {
                let _ = events.send(ev);
            }
        });
        self.push_log(false, "Перезагружаю модель");
    }

    /// Проверка облачной модели минимальным запросом — кнопка «Проверить».
    pub fn llm_api_test(&mut self) {
        let results = self.shared.results_tx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let (tx, _rx) = channel::<JarvisEvent>();
                let engine = jarvis_core::llm::api_backend::ApiEngine::load(&tx)
                    .map_err(|e| format!("{e:#}"))?;
                engine.check_connection().map_err(|e| format!("{e:#}"))
            })();
            let _ = results.send(LogicResult::ApiTest(result));
        });
    }

    // ---------- Настройки ----------

    /// Выбрать фразу-активацию из пресетов: сохраняем и пересобираем
    /// детектор на ходу (без перезапуска приложения).
    pub fn set_wake_phrase(&mut self, phrase: &str) {
        let phrase = phrase.trim();
        if phrase.is_empty() {
            self.push_log(true, "Пустая фраза активации — оставляю прежнюю");
            return;
        }
        let current = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .wake_word
            .clone();
        if jarvis_core::settings::same_wake_phrase(&current, phrase) {
            return;
        }
        let mut settings = self
            .shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        settings.wake_word = phrase.to_string();
        // Статус обновляем сразу: подсветка в настройках не должна ждать
        // следующего тика насоса.
        self.status.wake_word = phrase.to_string();
        self.push_log(false, format!("Фраза активации: «{phrase}»"));
        self.save_settings(settings);
    }

    /// Сохранение настроек с той же логикой «горячих» применений, что была
    /// в Tauri-команде `save_settings`: голос, детектор, LLM — сразу.
    pub fn save_settings(&mut self, settings: Settings) {
        // Голос не переключается: Джарвис всегда говорит голосом «jarvis».
        // Перезагрузка движка озвучки из-за смены голоса не нужна.
        let voice = jarvis_core::tts::VOICE.to_string();
        let voice_changed = false;
        // Смена фразы-активации, режима детектора или длины окна:
        // детектор пересобирается на ходу.
        let wake_changed = {
            let cur = self
                .shared
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            cur.wake_word != settings.wake_word
                || cur.wake_detector != settings.wake_detector
                || cur.wake_window_ms != settings.wake_window_ms
        };
        // Смена бэкенда или облачного провайдера: живой ApiEngine захватил
        // старые значения при загрузке.
        let llm_changed = {
            let cur = self
                .shared
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            cur.llm_backend != settings.llm_backend
                || cur.llm_model != settings.llm_model
                || cur.api_preset != settings.api_preset
                || cur.api_base_url != settings.api_base_url
                || cur.api_key != settings.api_key
                || cur.api_model != settings.api_model
                || cur.api_folder_id != settings.api_folder_id
        };
        if let Err(e) = settings.save(&paths::settings_file()) {
            self.push_log(true, format!("Не сохранил настройки: {e:#}"));
            return;
        }
        settings.apply();
        *self
            .shared
            .settings
            .write()
            .unwrap_or_else(|e| e.into_inner()) = settings;

        if voice_changed {
            tts::set_voice(&self.shared.shared_tts, &self.shared.tts_failed, &voice);
        }
        if wake_changed {
            self.shared.wakeword_reload.store(true, Ordering::SeqCst);
            self.push_log(false, "Wake-детектор пересобирается");
        }
        if llm_changed {
            self.llm_reload();
        }
        self.push_log(false, "Настройки сохранены");
    }

    /// Первый запуск: маркер ещё не записан — показать приветствие.
    pub fn is_first_run(&self) -> bool {
        !jarvis_core::paths::first_run_file().exists()
    }

    /// Завершить первый запуск: приветствие больше не показывается.
    pub fn complete_first_run(&self) {
        let marker = jarvis_core::paths::first_run_file();
        if let Some(parent) = marker.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&marker, b"ok");
    }

    /// Список моделей облака: спрашиваем у провайдера, какие модели у
    /// него реально есть.
    ///
    /// Параметры приходят из формы, а не из настроек: пользователь мог
    /// ещё не нажать «Сохранить», а список ему нужен именно сейчас — по
    /// введённому ключу. Каталог (folder id) для Яндекса берём из
    /// настроек: в форме его нет.
    pub fn refresh_api_models(&mut self, preset: String, base_url: String, key: String) {
        let results = self.shared.results_tx.clone();
        let scope = jarvis_core::llm::config::api_scope();
        let folder = jarvis_core::llm::config::api_folder_id();
        std::thread::spawn(move || {
            let result = jarvis_core::llm::api_models::list_models(
                &preset, &base_url, &key, &scope, &folder,
            )
            .map(|models| models.into_iter().map(|m| m.id).collect::<Vec<String>>())
            .map_err(|e| format!("{e:#}"));
            let _ = results.send(LogicResult::ApiModels { preset, result });
        });
    }

    /// Список голосов (лёгкий вызов — в фоне для единообразия).
    pub fn refresh_voices(&mut self) {
        let results = self.shared.results_tx.clone();
        std::thread::spawn(move || {
            let _ = results.send(LogicResult::TtsVoices(tts::voices()));
        });
    }

    /// Озвучить текст. С параметром `voice` — превью другого диктора:
    /// выбранный голос приложения не меняет, в кэш речи не пишется.
    pub fn tts_test(&self, text: String, voice: Option<String>) {
        match voice {
            Some(v) if !v.trim().is_empty() && v != tts::current_voice() => {
                let _ = self
                    .shared
                    .audio_tx
                    .send(AudioMessage::PreviewVoice { text, voice: v });
            }
            _ => {
                let _ = self
                    .shared
                    .audio_tx
                    .send(AudioMessage::SynthesizeAndPlay(text));
            }
        }
    }

    /// Статус доступа к микрофону.
    pub fn mic_status(&self) -> String {
        jarvis_core::audio::mic_status().to_string()
    }

    /// Повторный запрос доступа к микрофону из Настроек. После отказа macOS
    /// диалог уже не показывает — тогда сразу открываем Системные настройки.
    pub fn mic_request(&mut self) {
        let status = jarvis_core::audio::mic_request_access();
        self.push_log(
            false,
            format!("Запрос доступа к микрофону: статус «{status}»"),
        );
        if status == "denied" {
            open_mic_pane();
        }
    }

    /// Клонировать голос из записи (wav/mp3): файл → эмбеддинг → voices/<name>.
    pub fn voice_clone(&mut self, path: &str, name: &str) {
        // Файл выбирает сам человек, но проверять его всё равно надо:
        // разрешаем только аудио и только разумного размера.
        let src = Path::new(path);
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "wav" | "mp3") {
            self.push_log(true, "Нужен аудиофайл: wav или mp3");
            return;
        }
        let meta = match std::fs::metadata(src) {
            Ok(m) => m,
            Err(e) => {
                self.push_log(true, format!("Файл недоступен: {e}"));
                return;
            }
        };
        if !meta.is_file() {
            self.push_log(true, "Это не файл");
            return;
        }
        if meta.len() > 200 * 1024 * 1024 {
            self.push_log(true, "Файл слишком большой — нужно до 200 МБ");
            return;
        }
        let name = name.trim().to_string();
        let path = path.to_string();
        let events = self.shared.events_tx.clone();
        std::thread::spawn(move || {
            match jarvis_core::tts::clone_voice_from_file(Path::new(&path), &name) {
                Ok(()) => {
                    let _ = events.send(JarvisEvent::Log {
                        message: format!("Голос «{name}» клонирован"),
                    });
                }
                Err(e) => {
                    let _ = events.send(JarvisEvent::Error {
                        message: format!("{e:#}"),
                    });
                }
            }
        });
    }

    // ---------- Задачник ----------

    /// Сколько голосовых команд загружено (для карточки «Система»).
    pub fn commands_count(&self) -> usize {
        self.shared
            .commands
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .commands
            .len()
    }

    /// Перечитать commands.toml с диска (порт `get_commands`: конфиг живёт
    /// в `Shared`, файловый watcher уже следит за правками).
    pub fn commands_reload(&mut self, cx: &mut Context<Self>) {
        match CommandsConfig::load(&paths::commands_file()) {
            Ok(cfg) => {
                cfg.apply_ringtones();
                let count = cfg.commands.len();
                *self
                    .shared
                    .commands
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = cfg;
                self.push_log(false, format!("Команды перечитаны: {count}"));
            }
            Err(e) => {
                self.push_log(true, format!("Не перечитал commands.toml: {e:#}"));
            }
        }
        cx.notify();
    }

    pub fn tasks_reload(&mut self, cx: &mut Context<Self>) {
        self.tasks = jarvis_core::tasks::load()
            .into_iter()
            .map(|t| TaskRow {
                id: t.id,
                text: t.text,
                done: t.done,
            })
            .collect();
        cx.notify();
    }

    pub fn tasks_add(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        match jarvis_core::tasks::add(&text) {
            Ok(task) => {
                self.tasks.push(TaskRow {
                    id: task.id,
                    text: task.text,
                    done: task.done,
                });
            }
            Err(e) => self.push_log(true, format!("Не добавил задачу: {e:#}")),
        }
        cx.notify();
    }

    pub fn tasks_set_done(&mut self, id: usize, done: bool, cx: &mut Context<Self>) {
        if let Some(t) = jarvis_core::tasks::set_done(id, done) {
            if let Some(row) = self.tasks.iter_mut().find(|r| r.id == id) {
                row.done = t.done;
            }
        }
        cx.notify();
    }

    pub fn tasks_remove(&mut self, id: usize, cx: &mut Context<Self>) {
        if jarvis_core::tasks::remove(id).is_some() {
            self.tasks.retain(|t| t.id != id);
        }
        cx.notify();
    }

    /// Открывает tasks.md в системном редакторе — правки подхватятся движком.
    pub fn tasks_open(&mut self) {
        if let Err(e) = open::that(jarvis_core::tasks::path()) {
            self.push_log(true, format!("Не открыл tasks.md: {e}"));
        }
    }

    // ---------- Таймеры из интерфейса ----------

    /// Таймер из окна утилит (ручная кнопка, не голос).
    pub fn timer_start(&mut self, label: &str, seconds: u64) {
        let events = self.shared.events_tx.clone();
        let audio_tx = self.shared.audio_tx.clone();
        let label = label.to_string();
        std::thread::spawn(move || {
            jarvis_core::timers::start(
                &events,
                &audio_tx,
                &label,
                seconds,
                jarvis_core::events::TimerKind::Timer,
            );
        });
    }

    /// Отмена таймера из окна утилит.
    pub fn timer_cancel(&mut self, id: u64) {
        let events = self.shared.events_tx.clone();
        let audio_tx = self.shared.audio_tx.clone();
        std::thread::spawn(move || {
            let _ = jarvis_core::timers::cancel(&events, &audio_tx, None, Some(id));
        });
    }

    /// Открывает ссылку из ответа ассистента в системном браузере.
    /// Принимаются только http/https.
    pub fn open_external(&mut self, url: &str) {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.push_log(true, "Открывать можно только ссылки http(s)");
            return;
        }
        if let Err(e) = open::that(url) {
            self.push_log(true, format!("Не открыл ссылку: {e}"));
        }
    }

    /// Сменить рабочую директорию агента. Пустая строка возвращает её
    /// к корню данных Джарвиса.
    pub fn set_cwd(&mut self, path: &str) {
        let result = jarvis_core::tools::set_cwd(path);
        self.push_log(false, format!("Рабочая директория: {result}"));
    }
}

// ===========================================================================
// Фоновые операции и хелперы
// ===========================================================================

/// Одновременных загрузок не ведём: повторный клик по «Скачать» игнорируется.
static LLM_DOWNLOADING: AtomicBool = AtomicBool::new(false);

fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            match entry.metadata() {
                Ok(meta) if meta.is_file() => total += meta.len(),
                Ok(meta) if meta.is_dir() => total += dir_size_bytes(&entry.path()),
                _ => {}
            }
        }
    }
    total
}

fn dir_size_mb(dir: &Path) -> u64 {
    dir_size_bytes(dir) / 1_048_576
}

/// Суммарный размер каталога (для карточки модели озвучки).
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Статус для интерфейса: снимок флагов + активный LLM-бэкенд (порт
/// Tauri-команды `status`).
pub fn read_status(shared: &Shared) -> Status {
    let active = jarvis_core::llm::active_backend(&shared.shared_llm);
    Status {
        engine_running: shared.engine_running.load(Ordering::SeqCst),
        paused: shared.paused.load(Ordering::SeqCst),
        llm_status: shared.llm_status(),
        tts_ready: shared
            .shared_tts
            .tts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some(),
        cwd: jarvis_core::tools::cwd(),
        llm_backend: active.as_ref().map(|b| b.backend.clone()),
        llm_preset: active
            .as_ref()
            .map(|b| b.preset.clone())
            .filter(|p| !p.is_empty()),
        llm_model: active.as_ref().map(|b| b.model.clone()),
        wake_word: shared
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .wake_word
            .clone(),
    }
}

/// Открывает панель «Конфиденциальность → Микрофон» в Системных настройках
/// macOS. Начиная с Ventura старый путь панели молча не открывается —
/// пробуем новый адрес, затем старый, затем само приложение.
#[cfg(target_os = "macos")]
fn open_mic_pane() {
    let urls = [
        "x-apple.systempreferences:com.apple.settings.privacy?Privacy_Microphone",
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
    ];
    for url in urls {
        if open::that(url).is_ok() {
            return;
        }
    }
    let _ = open::that("/System/Applications/System Settings.app");
}

/// На Linux системного запроса доступа к микрофону нет: доступ не
/// ограничивается.
#[cfg(not(target_os = "macos"))]
fn open_mic_pane() {
    eprintln!(
        "На Linux доступ к микрофону системой не ограничивается — проверьте устройство ввода в настройках звука"
    );
}

// ===========================================================================
// Распаковка ресурсов и запуск движка (порт Tauri setup + spawn_engine)
// ===========================================================================

/// Первый запуск без данных: положить дефолтные команды рядом с настройками,
/// чтобы голосовые команды работали сразу после установки. Существующий файл
/// (в т.ч. пустой — пользователь сам его очистил) не перезаписываем.
/// Сам конфиг встроен в jarvis-core — CLI и GUI берут один и тот же дефолт.
pub fn provision_default_commands() {
    jarvis_core::commands::provision_default_config();
}

/// Распаковывает подготовленный архив из ресурсов приложения в каталог данных
/// при первом запуске (звуки, конфиги, крошечные wake word-модели).
/// Тяжёлые модели (LLM/STT/TTS) в архив не входят и качаются отдельно.
/// Идемпотентно по файлу-маркеру.
#[cfg(not(target_os = "ios"))]
fn provision_data(events: &Sender<JarvisEvent>, resource_dir: Option<&Path>) {
    let home = paths::base_dir();
    // Маркер — собственная метка, которую ставим после успешной распаковки.
    let marker = home.join(".jarvis_provisioned");
    if marker.exists() {
        return;
    }
    let Some(payload) = find_payload(resource_dir) else {
        return;
    };

    let _ = events.send(JarvisEvent::Log {
        message: "Первый запуск: распаковываю ресурсы (один раз)…".into(),
    });
    if let Err(e) = std::fs::create_dir_all(&home) {
        let _ = events.send(JarvisEvent::Error {
            message: format!("Не удалось создать {}: {e}", home.display()),
        });
        return;
    }

    match std::process::Command::new("tar")
        .arg("-xzf")
        .arg(&payload)
        .arg("-C")
        .arg(&home)
        .status()
    {
        Ok(s) if s.success() => {
            let _ = std::fs::write(&marker, "1");
            let _ = events.send(JarvisEvent::Log {
                message: "Ресурсы распакованы.".into(),
            });
        }
        other => {
            let _ = events.send(JarvisEvent::Error {
                message: format!("Распаковка не удалась: {other:?}"),
            });
        }
    }
}

/// Ищет подготовленный архив в `payload/` рядом с исполняемым файлом
/// (аналог Contents/Resources/payload у Tauri).
#[cfg(not(target_os = "ios"))]
fn find_payload(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = resource_dir?;
    [
        // Windows/Linux-пакеты: ресурсы рядом с исполняемым файлом.
        dir.join("payload/jarvis-data.tar.gz"),
        // macOS .app: Contents/MacOS/../Resources/payload.
        dir.join("../Resources/payload/jarvis-data.tar.gz"),
        // deb/AppImage: /usr/bin/../lib/<имя>.
        dir.join("../lib/jarvis/payload/jarvis-data.tar.gz"),
        dir.join("../lib/Jarvis/payload/jarvis-data.tar.gz"),
    ]
    .into_iter()
    .find(|candidate| candidate.exists())
}

/// Каталог ресурсов: рядом с исполняемым файлом (где лежит `assets/`).
pub fn resource_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
}

/// Загружает модели и запускает движок ассистента в фоновом потоке
/// (порт Tauri `spawn_engine`, трей заменён окном GPUI).
#[cfg(not(target_os = "ios"))]
pub fn spawn_engine(shared: &Arc<Shared>) {
    let shared_engine = Arc::clone(shared);

    spawn_config_watcher(paths::commands_file(), Arc::clone(&shared_engine.commands));
    let llm_for_watcher = Arc::clone(&shared_engine.shared_llm);
    let events_for_watcher = shared_engine.events_tx.clone();
    spawn_settings_watcher_with(
        paths::settings_file(),
        Arc::clone(&shared_engine.settings),
        move |_| {
            // Выбрал облако в настройках — LLM переключается сразу,
            // а не после перезапуска.
            jarvis_core::llm::reload_llm(&llm_for_watcher, &events_for_watcher);
        },
    );

    std::thread::spawn(move || {
        provision_data(&shared_engine.events_tx, resource_dir().as_deref());

        // Сообщения о недостающей/битой модели распознавания — по одному
        // разу: иначе журнал засоряется одинаковыми строками.
        let stt_wait_logged = AtomicBool::new(false);
        let stt_broken_logged = AtomicBool::new(false);

        // Конфиги могли появиться только что из архива — перечитываем их.
        if let Ok(cfg) = CommandsConfig::load(&paths::commands_file()) {
            cfg.apply_ringtones();
            *shared_engine
                .commands
                .write()
                .unwrap_or_else(|e| e.into_inner()) = cfg;
        }
        if let Ok(s) = Settings::load(&paths::settings_file()) {
            s.apply();
            *shared_engine
                .settings
                .write()
                .unwrap_or_else(|e| e.into_inner()) = s;
        }

        // Фильтр говорящего: пайплайн speakrs нужен только когда фильтр
        // включён. Собственного VAD у движка больше нет, поэтому в выключенном
        // состоянии пайплайн не грузим вовсе — это и модель, и прогон
        // профиля на старте.
        let speaker_filter_on = shared_engine
            .settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .speaker_filter;
        let speaker_gate = if speaker_filter_on {
            jarvis_core::speaker::load_gate(&shared_engine.events_tx)
        } else {
            None
        };
        let (speaker_tx, speaker_rx) = jarvis_core::speaker::spawn_speaker_worker(
            speaker_gate,
            Arc::clone(&shared_engine.speaker_invalidate),
        );
        if speaker_filter_on {
            let _ = speaker_tx.send(jarvis_core::speaker::SpeakerQuery::Rebuild);
        }

        let tts_voice = {
            let s = shared_engine
                .settings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            s.apply();
            s.tts_voice.clone()
        };

        tts::spawn_tts_loader(
            &shared_engine.shared_tts,
            &shared_engine.tts_failed,
            &tts_voice,
        );

        let _ = shared_engine.events_tx.send(JarvisEvent::Log {
            message: format!("Озвучка: OmniVoice (audio.cpp), голос «{tts_voice}»"),
        });
        spawn_llm_loader(&shared_engine.shared_llm, &shared_engine.events_tx);

        // Модели живут в системной папке программы; старые (рядом с
        // настройками) переносятся туда один раз.
        paths::migrate_models();
        let models_dir = paths::models_dir();

        // Модели распознавания может ещё не быть на диске: тогда ждём её,
        // а не падаем. Пользователь нажимает «Скачать» в Настройках →
        // Модели — и движок оживает сам, без перезапуска приложения.
        // Пока модели нет, работает текстовый путь (чат, Telegram, задачи).
        let model = loop {
            match Stt::load(&models_dir) {
                Ok(model) => break model,
                Err(e) => {
                    let gguf = jarvis_core::asr::audiocpp::gguf_path(&models_dir);
                    if !gguf.exists() {
                        // Файла нет — ждём, пока пользователь скачает.
                        if !stt_wait_logged.swap(true, Ordering::SeqCst) {
                            eprintln!("⏳ STT: ждём модель распознавания ({e:#})");
                            let _ = shared_engine.events_tx.send(JarvisEvent::Log {
                                message: "Жду модель распознавания — скачай её в Настройках → Модели"
                                    .into(),
                            });
                        }
                        std::thread::sleep(Duration::from_secs(3));
                        continue;
                    }
                    // Файл есть, но движок его не берёт — вес повреждён.
                    // Объясняем это и ждём, пока пользователь удалит файл
                    // и скачает заново.
                    shared_engine.engine_running.store(false, Ordering::SeqCst);
                    eprintln!("❌ STT: {e:#}");
                    if !stt_broken_logged.swap(true, Ordering::SeqCst) {
                        let _ = shared_engine.events_tx.send(JarvisEvent::Error {
                            message: format!("Распознавание не работает: {e:#}"),
                        });
                    }
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        };

        // Клон канала для ошибки после moves: events_tx уезжает в handles,
        // а причина падения движка должна дойти до UI.
        let error_tx = shared_engine.events_tx.clone();
        let handles = EngineHandles {
            commands: Arc::clone(&shared_engine.commands),
            settings: Arc::clone(&shared_engine.settings),
            audio_tx: shared_engine.audio_tx.clone(),
            is_speaking: Arc::clone(&shared_engine.is_speaking),
            stop_audio_flag: Arc::clone(&shared_engine.stop_audio_flag),
            paused: Arc::clone(&shared_engine.paused),
            wakeword_reload: Arc::clone(&shared_engine.wakeword_reload),
            llm_cancel: Arc::clone(&shared_engine.llm_cancel),
            llm_history: Arc::clone(&shared_engine.chat_history),
            llm: Arc::clone(&shared_engine.shared_llm),
            events: shared_engine.events_tx.clone(),
            speaker_tx,
            speaker_rx,
        };

        shared_engine.engine_running.store(true, Ordering::SeqCst);
        if let Err(e) = run_engine(model, handles) {
            eprintln!("❌ Движок остановился: {e:#}");
            shared_engine.engine_running.store(false, Ordering::SeqCst);
            // Раньше причина уходила только в stderr терминала: при падении
            // аудио-потока интерфейс выглядел живым, а микрофон не работал.
            // Показываем причину и в журнале UI.
            let _ = error_tx.send(JarvisEvent::Error {
                message: format!("Движок остановился: {e:#}"),
            });
        }
    });
}

// ===========================================================================
// Насос событий: фон → GPUI (замена моста bridge.emit + speech-наблюдателя)
// ===========================================================================

/// Запускает вечную задачу на главном потоке: каждые 40 мс выкачивает
/// события движка и результаты фоновых операций в [`Logic`] и обновляет
/// статусы. Аналог связки `bridge`-потока и опросов IPC в Tauri.
pub fn spawn_pump(logic: &Entity<Logic>, cx: &mut App) {
    let background = cx.background_executor().clone();
    let this = logic.downgrade();
    // App::spawn принимает замыкание с одним аргументом (&mut AsyncApp);
    // доступ к сущности — через заранее ослабленную ссылку.
    cx.spawn(async move |cx| {
        loop {
            background.timer(Duration::from_millis(40)).await;
            // Сущность могла закрыться вместе с окном — насос завершается.
            if this.update(cx, |logic, cx| logic.tick(cx)).is_err() {
                return;
            }
        }
    })
    .detach();
}

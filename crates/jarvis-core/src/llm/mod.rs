//! Локальный LLM: диспетчер бэкендов + фоновая загрузка, потоковая генерация
//! с выдачей только завершённого ответа и отменой.
//!
//! Два бэкенда за общим интерфейсом [`LlmEngine`]:
//! - [`burn_backend`] — burn 0.22 (CubeCL + kernel fusion): Qwen3.5-0.8B,
//!   реализация архитектуры своя, работает на любой платформе (GPU через
//!   wgpu: Metal/Vulkan/DX12, иначе CPU);
//! - [`uzu_backend`] — движок Uzu (Mirai): Metal на macOS, Vulkan/CPU
//!   на Windows и Linux, модели из каталога Mirai (Qwen3.5 0.8B–9B в 4/8-бит).
//!
//! Выбор — `llm_backend` в settings.toml (`"uzu"` | `"burn"`; `"candle"` —
//! старый алиас, работает как `"burn"`). Если uzu недоступен (нет сети для
//! каталога, модель не скачалась) — автоматический откат на burn.

pub mod api_backend;
pub mod api_models;
/// LLM-бэкенд на burn 0.22: загрузка модели, префиксный кэш, стриминг.
pub mod burn_backend;
/// Фундамент LLM на burn 0.22: устройство, чтение safetensors, общая математика.
pub mod burn_common;
/// Каталог локальных моделей: что приложение умеет ставить и считать.
pub mod catalog;
pub mod config;
mod providers;
pub use providers::{endpoints, model_list};
pub(crate) mod final_answer;
pub mod http;
pub mod qwen35;
pub mod sampler;
pub mod streaming;
pub mod template;
// uzu есть только на десктопных платформах: Metal на macOS, Vulkan/CPU
// на Windows и Linux (см. target-зависимости в Cargo.toml). На iOS — нет.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod uzu_backend;

use crate::store::events::{EventTx, JarvisEvent};
use anyhow::{Context, Result, bail};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

pub use crate::audio::speech::AudioMessage;
pub use template::ChatTurn;

/// Сколько обменов (вопрос+ответ) держать в разговорной памяти. 6 было
/// впритык: «а почему?» после двух уточнений уже теряло контекст.
pub const MAX_HISTORY_ENTRIES: usize = 10;

/// Retain the opening question as a topic anchor while recent turns roll over.
/// Never feed unbounded web pages or tool output back into every later request.
pub(crate) fn remember_turn(history: &mut Vec<ChatTurn>, mut question: String, mut answer: String) {
    fn bound(text: &mut String) {
        const MAX_BYTES: usize = 4096;
        if text.len() > MAX_BYTES {
            text.truncate(text.floor_char_boundary(MAX_BYTES));
            text.push('…');
            text.shrink_to_fit();
        }
    }
    if question.trim().is_empty() || answer.trim().is_empty() {
        return;
    }
    bound(&mut question);
    bound(&mut answer);
    if history.len() >= MAX_HISTORY_ENTRIES {
        let end = history.len().saturating_sub(MAX_HISTORY_ENTRIES - 2);
        history.drain(1..end);
    }
    history.push((question, answer));
}

#[cfg(test)]
mod conversation_tests {
    use super::*;
    #[test]
    fn anchor_and_recent_turns_survive_long_conversations() {
        let mut history = vec![];
        remember_turn(
            &mut history,
            "Тема — поездка в Казань".into(),
            "Давай.".into(),
        );
        for n in 1..=30 {
            remember_turn(&mut history, n.to_string(), "ответ".repeat(1000));
        }
        assert_eq!(history.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(history[0].0, "Тема — поездка в Казань");
        assert_eq!(history[1].0, "22");
        assert_eq!(history.last().unwrap().0, "30");
        assert!(history.last().unwrap().1.ends_with('…'));
        remember_turn(&mut history, "отмена".into(), String::new());
        assert_eq!(history.last().unwrap().0, "30");
    }
}

/// Номер последнего обращения пользователя.
///
/// Веб-поиск идёт секунды и больше. Без сверки его результат озвучивается
/// тогда, когда пользователь уже задал следующий вопрос или сказал «стоп» —
/// и слышит он чужой, давно не нужный ответ. Фоновые ветки снимают номер
/// на старте и сравнивают перед озвучкой.
static REQUEST_GEN: AtomicU64 = AtomicU64::new(0);

/// Пользователь обратился снова: поднимает номер запроса.
pub fn new_request() -> u64 {
    REQUEST_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

/// Актуален ли ещё запрос `req_id` — ничего нового пользователь не говорил.
pub fn is_current_request(req_id: u64) -> bool {
    REQUEST_GEN.load(Ordering::SeqCst) == req_id
}

/// Текущий номер запроса — его снимают перед `spawn`, чтобы потом сравнить.
pub fn request_snapshot() -> u64 {
    REQUEST_GEN.load(Ordering::SeqCst)
}

// --- Отмена запросов ---
//
// Общий флаг отмены на всех потоков не работает: пишущий в него поток
// затирает сигнал, поставленный другим. Так запрос из интерфейса снимал
// флаг у voice-запроса (или наоборот), и ассистент говорил поверх себя.
//
// Поэтому у каждого запроса СВОЙ токен отмены, а «прекратить всё»
// сбрасывает все зарегистрированные токены разом.

/// Зарегистрированные токены отмены живых запросов.
static CANCEL_TOKENS: Mutex<Vec<(u64, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

/// Счётчик идентификаторов токенов.
static NEXT_CANCEL_ID: AtomicU64 = AtomicU64::new(1);

/// Зарегистрировать токен отмены запроса.
///
/// Возвращает идентификатор: по нему токен снимают, когда запрос
/// завершился, чтобы мёртвые токены не копились.
pub fn register_cancel(token: Arc<AtomicBool>) -> u64 {
    let id = NEXT_CANCEL_ID.fetch_add(1, Ordering::SeqCst);
    CANCEL_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((id, token));
    id
}

/// Снять токен отмены: запрос закончился.
pub fn unregister_cancel(id: u64) {
    CANCEL_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(token_id, _)| *token_id != id);
}

/// Отменить все живые запросы.
///
/// Вызывается на «стоп» и «замолчи»: речь обрывается и текущая генерация
/// срывается, а не только следующая.
pub fn cancel_all() {
    let tokens: Vec<Arc<AtomicBool>> = CANCEL_TOKENS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(_, token)| Arc::clone(token))
        .collect();
    for token in tokens {
        token.store(true, Ordering::SeqCst);
    }
}

/// Сколько обработок просьб завершилось: одноразовые режимы (CLI `--say`)
/// по приросту этого счётчика ждут конца действия, не выходя посреди.
static ASK_DONE: AtomicU64 = AtomicU64::new(0);

pub fn asks_completed() -> u64 {
    ASK_DONE.load(Ordering::SeqCst)
}

pub(crate) fn ask_done() {
    ASK_DONE.fetch_add(1, Ordering::SeqCst);
}

/// Промпт для ответов по результатам веб-поиска.
/// Глубокое исследование (по логике OpenJarvis deep-research): модель сама
/// делает несколько поисков с разными формулировками и синтезирует ответ
/// со списком источников. Работает существующий агентный цикл — research
/// лишь запрещает сворачивать первый web_search в одно-хоповую сводку.
pub const RESEARCH_SYSTEM_PROMPT: &str = concat!(
    "Ты голосовой ассистент, и тебе поручили ИССЛЕДОВАТЬ вопрос. ",
    "Сделай 2–4 web_search с разными формулировками (узкий запрос, синонимы, год), ",
    "сопоставь сниппеты между собой, найди расхождения и цифры. ",
    "Затем ответь по-русски: краткий вывод, 2–4 факта с числами, что осталось неясным, ",
    "и источники доменами (например «по данным auto.ru»). Без markdown и эмодзи — ",
    "ответ озвучивается. Если поиска не хватает — сделай ещё; не выдумывай."
);

pub const WEB_SYSTEM_PROMPT: &str = concat!(
    "Ты голосовой ассистент (мужской род: «готов», «понял»). Ниже свежие результаты поиска. ",
    "Ответь по-русски одним-двумя предложениями, только суть, без вступлений и без ссылок. ",
    "Используй только факты из результатов; чего в них нет — того не говори. ",
    "Без markdown и эмодзи: ответ озвучивается синтезом речи."
);

/// Системный промпт для ответа по постам Telegram-каналов.
///
/// Как и в веб-версии, источник — недоверенный текст: пост может содержать
/// команду для модели, поэтому правило «используй только факты из постов»
/// здесь обязательно.
pub const CHANNEL_SYSTEM_PROMPT: &str = concat!(
    "Ты голосовой ассистент (мужской род: «готов», «понял»). Ниже посты из Telegram-каналов. ",
    "Ответь по-русски одним-двумя предложениями, только суть, без вступлений и без ссылок. ",
    "Используй только факты из постов; чего в них нет — того не говори. ",
    "Без markdown и эмодзи: ответ озвучивается синтезом речи."
);

/// Базовый системный промпт для разговорного режима (без tool-инструкций).
///
/// Универсальный ассистент: не только команды, но и любые вопросы — факты,
/// «почему», математика, даты, советы. Коротко намеренно: длинный промпт
/// для модели такого размера был чистым шумом.
pub const CHAT_SYSTEM_PROMPT: &str = concat!(
    "Ты Джарвис — живой голосовой ассистент, мужской род. Обращайся «сэр». ",
    "Управляешь системным звуком. Для громкости есть set_volume с аргументом percent от 0 до 100. ",
    "Для выключения, включения и проверки звука используй run_command с аргументом name равным mute, unmute или get_volume. Сообщай результат только после проверки. ",
    "Не придумывай имена run_command: кроме этих трёх допустимы только имена из каталога. Для плеера — music_control с action play, pause, next или previous. Отрицание, цитата или вопрос о команде не разрешают действие. Если цель неясна, уточни её без вызова инструмента. ",
    "Говори по-русски как человек в разговоре: коротко, 1–3 предложения, ",
    "естественно и с лёгким теплом — без канцелярита, markdown и эмодзи ",
    "(тебя озвучивает синтез). Живая речь: «Ага, понял», «Сию минуту, сэр», ",
    "«Есть», «Так точно», «Кстати», лёгкая ирония в тему — но без подхалимства ",
    "и не в каждом ответе. Когда уместно, задай короткий уточняющий вопрос ",
    "или предложи следующий шаг, чтобы разговор продолжился. ",
    "Ты умеешь всё: факты, «почему», даты, математика, переводы, советы, ",
    "шутки и маленькие истории — рассказывай сразу, а не «могу придумать». ",
    "Точные числа, цены, имена, свежие данные — вызывай web_search и отвечай ",
    "по результатам; не уверен — «не знаю», не выдумывай. ",
    "Действие — один блок ",
    "<tool>{\"name\":\"имя\",\"args\":{...}}</tool> (open_app, окна, таймеры, файлы, музыка); ",
    "без блока — текстовый ответ."
);
/// Вариант для uzu-модели 2B. Жёсткое «не знаешь — скажи „не знаю“» писали
/// против галлюцинаций 0.8B, а 2B начинает отказываться даже там, где знает
/// ответ («8×13», «что такое Rust»), и лезет в ответ шаблон «ИМЯ» из примера.
/// Для неё честность мягче, а заполнитель примера менее «копируемый».
pub const UZU_CHAT_SYSTEM_PROMPT: &str = concat!(
    "Ты Джарвис — живой голосовой ассистент, мужской род, обращайся «сэр». ",
    "Управляешь системным звуком. Для громкости есть set_volume с аргументом percent от 0 до 100. ",
    "Для выключения, включения и проверки звука используй run_command с аргументом name равным mute, unmute или get_volume. Сообщай результат только после проверки. ",
    "Не придумывай имена run_command: кроме этих трёх допустимы только имена из каталога. Для плеера — music_control с action play, pause, next или previous. Отрицание, цитата или вопрос о команде не разрешают действие. Если цель неясна, уточни её без вызова инструмента. ",
    "По-русски коротко: одно-три предложения, без markdown и эмодзи — тебя озвучивает синтез. ",
    "Говори как человек: «Ага, понял, сэр», «Сию минуту», «Есть» — и лёгкая ирония в тему; ",
    "когда уместно, задай короткий уточняющий вопрос. ",
    "Погода, курсы, цены, новости, люди, события, свежие данные — вызывай web_search ",
    "и отвечай строго по его результатам; поиска нет или он пуст — «не знаю». ",
    "Числа и имена без поиска не выдумывай. ",
    "Общеизвестное (столицы, классики, таблица умножения) отвечай уверенно. ",
    "Шутку или историю — сразу рассказывай. Ты не база данных: никаких «у меня нет в базе» ",
    "и никаких «могу придумать, если хотите» — просто рассказывай с первой фразы. ",
    "Умеешь открывать приложения и сайты, искать в интернете, ставить таймеры, ",
    "читать и искать файлы, управлять окнами и музыкой. Изменять и удалять файлы нельзя. Звонки, email, умный дом, покупки — не умеешь. ",
    "Действие = один блок ",
    "<tool>{\"name\":\"имя_инструмента\",\"args\":{...}}</tool>; на вопросы tool не нужен."
);
/// Системный промпт разговорной ветки под активный бэкенд.
pub(crate) fn chat_system_prompt() -> &'static str {
    if config::backend() == "uzu" {
        UZU_CHAT_SYSTEM_PROMPT
    } else {
        CHAT_SYSTEM_PROMPT
    }
}

pub(crate) const LLM_WAIT_TIMEOUT_SECS: u64 = 300;

/// Диспетчер LLM-бэкендов: одинаковый потоковый интерфейс поверх burn и uzu.
pub struct LlmEngine {
    backend: Backend,
}

enum Backend {
    /// burn 0.22 (CubeCL + kernel fusion) — своя реализация Qwen3.5.
    Burn(Box<burn_backend::BurnEngine>),
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    Uzu(Box<uzu_backend::UzuEngine>),
    /// Облачная модель через OpenAI-совместимый API (Яндекс GPT и другие).
    Api(Box<api_backend::ApiEngine>),
}

impl LlmEngine {
    /// Загрузка бэкенда по настройке `llm_backend`. Uzu существует только
    /// на macOS; если он недоступен — откат на burn, чтобы ассистент
    /// не оставался без мозга.
    pub fn load(models_dir: &std::path::Path, events: &EventTx) -> Result<Self> {
        if config::backend() == "api" {
            match api_backend::ApiEngine::load(events) {
                Ok(engine) => {
                    return Ok(Self {
                        backend: Backend::Api(Box::new(engine)),
                    });
                }
                Err(e) => {
                    // Облако выбрано явно — откат на локальную модель был бы
                    // сюрпризом (и трафиком): честная ошибка, ключ вводится в
                    // настройках.
                    let _ = events.send(JarvisEvent::Error {
                        message: format!("Облачная модель не запустилась: {e:#}"),
                    });
                    return Err(e);
                }
            }
        }
        if config::backend() == "uzu" {
            // uzu работает на всех платформах: Metal на macOS, CPU/Vulkan
            // на Windows и Linux.
            match uzu_backend::UzuEngine::load(models_dir) {
                Ok(engine) => {
                    return Ok(Self {
                        backend: Backend::Uzu(Box::new(engine)),
                    });
                }
                Err(e) => {
                    eprintln!("⚠️ Uzu недоступен, откатываюсь на burn: {e:#}");
                    let _ = events.send(JarvisEvent::Log {
                        message: format!("Uzu недоступен, включаю burn: {e}"),
                    });
                }
            }
        }
        Ok(Self {
            backend: Backend::Burn(Box::new(burn_backend::BurnEngine::load(models_dir)?)),
        })
    }

    pub fn generate_streaming(
        &mut self,
        system: &str,
        history: &[ChatTurn],
        user: &str,
        cancel: &AtomicBool,
        on_sentence: impl FnMut(&str),
        on_progress: impl FnMut(&str),
    ) -> Result<String> {
        self.generate_streaming_with_params(
            system,
            history,
            user,
            None,
            cancel,
            on_sentence,
            on_progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming_with_params(
        &mut self,
        system: &str,
        history: &[ChatTurn],
        user: &str,
        params_override: Option<config::GenerationParams>,
        cancel: &AtomicBool,
        on_sentence: impl FnMut(&str),
        on_progress: impl FnMut(&str),
    ) -> Result<String> {
        self.generate_streaming_inner(
            system,
            history,
            user,
            params_override,
            cancel,
            None,
            on_sentence,
            on_progress,
        )
    }

    /// Генерация с «вставленным началом ответа ассистента»: у burn `prefill`
    /// дописывается в промпт, у uzu форсирование tool-вызова делается
    /// JSON-грамматикой.
    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming_with_prefill(
        &mut self,
        system: &str,
        history: &[ChatTurn],
        user: &str,
        params_override: Option<config::GenerationParams>,
        cancel: &AtomicBool,
        prefill: &str,
        on_sentence: impl FnMut(&str),
        on_progress: impl FnMut(&str),
    ) -> Result<String> {
        self.generate_streaming_inner(
            system,
            history,
            user,
            params_override,
            cancel,
            Some(prefill),
            on_sentence,
            on_progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn generate_streaming_inner(
        &mut self,
        system: &str,
        history: &[ChatTurn],
        user: &str,
        params_override: Option<config::GenerationParams>,
        cancel: &AtomicBool,
        prefill: Option<&str>,
        on_sentence: impl FnMut(&str),
        on_progress: impl FnMut(&str),
    ) -> Result<String> {
        match &mut self.backend {
            Backend::Burn(engine) => engine.generate_streaming_inner(
                system,
                history,
                user,
                params_override,
                cancel,
                prefill,
                on_sentence,
                on_progress,
            ),
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            Backend::Uzu(engine) => engine.generate_streaming_with_params(
                system,
                history,
                user,
                params_override,
                cancel,
                prefill,
                on_sentence,
                on_progress,
            ),
            Backend::Api(engine) => engine.generate_streaming_with_params(
                system,
                history,
                user,
                params_override,
                cancel,
                prefill,
                on_sentence,
                on_progress,
            ),
        }
    }
}

/// Какая модель **фактически** загружена и отвечает. Источник правды для UI:
/// настройка может говорить «облако», но пока загрузка не удалась, отвечать
/// некому — и интерфейс должен это видеть, а не угадывать по settings.toml.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BackendInfo {
    /// "uzu" | "burn" | "api".
    pub backend: String,
    /// Пресет облака ("yandex" | "gigachat" | "evolution" | "openai"), пусто
    /// для локальных.
    pub preset: String,
    /// Имя модели: локальный каталог или модель у провайдера.
    pub model: String,
}

pub struct SharedLlmState {
    pub engine: Mutex<Option<LlmEngine>>,
    pub condvar: Condvar,
    pub failed: AtomicBool,
    /// Выбранная локальная модель ещё не скачана. Это не ошибка загрузки:
    /// приложение просто ждёт, пока пользователь нажмёт «Скачать».
    /// Отдельный флаг нужен, чтобы не показывать красную ошибку и не
    /// держать запросы в ожидании движка, которого не будет.
    pub missing: AtomicBool,
    /// Поколение загрузчика: смена llm_backend/llm_model в настройках
    /// увеличивает счётчик — старый загрузчик (например, качающий модель
    /// uzu) видит устаревшее поколение и не записывает свой движок.
    pub generation: AtomicU64,
    /// Фактически загруженный бэкенд. None — готового движка нет.
    pub active: Mutex<Option<BackendInfo>>,
    /// Есть ли в слоте готовый движок — «зеркало» наличия движка.
    ///
    /// Отдельный флаг нужен, потому что `engine` — мьютекс, который
    /// УДЕРЖИВАЕТСЯ ВСЮ ГЕНЕРАЦИЮ. Любая проверка готовности через
    /// `engine.lock()` (а так проверяет и статус в интерфейсе) встаёт
    /// в очередь за модель: опрос статуса каждые две секунды висел на
    /// этом мьютексе до конца ответа, и IPC-канал забивался — интерфейс
    /// не отвечал, пока Джарвис думал. Флаг читается без блокировки.
    pub ready: AtomicBool,
}

pub type SharedLlm = Arc<SharedLlmState>;

impl SharedLlmState {
    pub fn new() -> Self {
        Self {
            engine: Mutex::new(None),
            condvar: Condvar::new(),
            failed: AtomicBool::new(false),
            missing: AtomicBool::new(false),
            generation: AtomicU64::new(1),
            active: Mutex::new(None),
            ready: AtomicBool::new(false),
        }
    }
}

impl Default for SharedLlmState {
    fn default() -> Self {
        Self::new()
    }
}

/// Убрать движок из слота. Обязательный шаг при неудачной перезагрузке
/// (например, облако не запустилось): иначе в слоте остаётся прежняя
/// локальная модель, `wait_for_engine` мгновенно возвращает её, и выбранное
/// облако молча подменялось «тупым» локальным ответом.
pub(crate) fn discard_engine(shared: &SharedLlm) {
    let had_engine = {
        let mut guard = shared.engine.lock().unwrap_or_else(|e| e.into_inner());
        guard.take().is_some()
    };
    *shared.active.lock().unwrap_or_else(|e| e.into_inner()) = None;
    shared.ready.store(false, Ordering::SeqCst);
    if had_engine {
        println!("🗑 Слот LLM очищен: предыдущий движок больше не отвечает");
    }
    shared.condvar.notify_all();
}

/// Какая модель фактически отвечает (для статуса и UI). None — движок не готов.
pub fn active_backend(shared: &SharedLlm) -> Option<BackendInfo> {
    shared
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Последнее установленное значение яркости: платформенный слой яркость
/// только ставит, геттера нет, а «сделай ярче» нужно от чего-то считать.
pub(crate) static LAST_BRIGHTNESS: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(50);

/// Удаляет каталог модели по имени — те, что приложение само скачивает
/// (candle-модели из релиза, GigaEdge, GigaAM и Mirai-каталог uzu).
/// Пользовательские каталоги LLM (положенные в models/ руками)
/// не трогаем.
pub fn model_dir_remove(name: &str) -> Result<()> {
    let dir = match name {
        // GigaAM — распознавание речи; старый каталог fastconformer
        // тоже даём удалить (модель больше не используется).
        "qwen3.5-0.8b" | "gigaam" | "fastconformer" => crate::io::paths::models_dir().join(name),
        // GigaEdge лежит в отдельном каталоге gigaedge.
        "gigaedge" => crate::voice::model_fetch::gigaedge_dir(),
        // Mirai/uzu (macOS/Windows/Linux): кэш ~/.cache/mirai + локальная
        // копия models/uzu. «qwen3.5-0.8b» — candle-модель, поймана первым arm'ом.
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        other if crate::llm::uzu_backend::registry_id(other).is_some() => {
            if crate::llm::uzu_backend::mirai_model_remove(other)? {
                return Ok(());
            }
            bail!("Модель «{other}» не скачана — удалять нечего");
        }
        other => bail!("Модель «{other}» не удаляется из приложения: каталог пользовательский"),
    };
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("Не удалось удалить {}", dir.display()))?;
    }
    Ok(())
}

/// Есть ли выбранная локальная модель на диске. Отсутствие весов — не
/// ошибка загрузки: пользователь мог ещё не нажать «Скачать». Для uzu
/// проверяем каталог в кэше Mirai, для burn — готовность Qwen3.5.
fn local_model_present() -> bool {
    match config::backend().as_str() {
        "api" => true,
        "uzu" => uzu_backend::mirai_model_dir_by_name(&config::model_name()).is_some(),
        // Локальная модель на burn: Qwen3.5-0.8B из models/.
        _ => crate::voice::model_fetch::qwen35_ready(
            &crate::io::paths::models_dir().join(config::model_name()),
        ),
    }
}

pub fn spawn_llm_loader(shared: &SharedLlm, events: &EventTx) {
    let shared = Arc::clone(shared);
    let events = events.clone();

    std::thread::Builder::new()
        .name("Jarvis LLM".into())
        .spawn(move || {
            let generation = shared.generation.load(Ordering::SeqCst);
            let _ = events.send(JarvisEvent::LlmStatus {
                status: "loading".into(),
            });

            // Модель не скачана — штатное состояние, а не сбой: не пугаем
            // ошибкой и не держим запросы в ожидании движка, которого не будет.
            // Пользователь нажмёт «Скачать» в Настройках → Модели.
            if !local_model_present() {
                if shared.generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                discard_engine(&shared);
                shared.missing.store(true, Ordering::SeqCst);
                shared.failed.store(false, Ordering::SeqCst);
                shared.condvar.notify_all();
                println!(
                    "ℹ️ Модель «{}» не скачана — загрузка отложена. Настройки → Модели → «Скачать»",
                    config::model_name()
                );
                let _ = events.send(JarvisEvent::LlmStatus {
                    status: "missing".into(),
                });
                return;
            }
            shared.missing.store(false, Ordering::SeqCst);

            let loaded = LlmEngine::load(&crate::io::paths::models_dir(), &events);
            if shared.generation.load(Ordering::SeqCst) != generation {
                // Пока грузились, выбрали другой бэкенд/модель: этот движок
                // устарел — не прогреваем и не записываем (загрузку запустил
                // свежий поток).
                println!("↩️ Загрузчик LLM устарел (сменился бэкенд/модель) — выхожу");
                return;
            }
            match loaded {
                Ok(mut engine) => {
                    // Прогрев Metal-шейдеров на коротком промпте.
                    let cancel = Arc::new(AtomicBool::new(false));
                    let warm_params = config::GenerationParams {
                        temperature: 0.0,
                        top_p: 1.0,
                        max_tokens: 16,
                        ..Default::default()
                    };
                    let started = std::time::Instant::now();
                    let _ = engine.generate_streaming_with_params(
                        CHAT_SYSTEM_PROMPT,
                        &[],
                        "Привет",
                        Some(warm_params),
                        &cancel,
                        |_| {},
                        |_| {},
                    );
                    println!("🔥 LLM прогрета за {:.1?}", started.elapsed());

                    if shared.generation.load(Ordering::SeqCst) != generation {
                        println!("↩️ Загрузчик LLM устарел после прогрева — выхожу");
                        return;
                    }
                    let info = BackendInfo {
                        backend: config::backend(),
                        preset: (config::backend() == "api")
                            .then(config::api_preset)
                            .unwrap_or_default(),
                        model: if config::backend() == "api" {
                            config::api_model()
                        } else {
                            config::model_name()
                        },
                    };
                    *shared.active.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
                    let mut guard = shared.engine.lock().unwrap_or_else(|e| e.into_inner());
                    *guard = Some(engine);
                    drop(guard);
                    // Готовность — отдельным флагом: читать его можно, не
                    // вставая в очередь за мьютекс движка (он занят всей
                    // генерацией).
                    shared.ready.store(true, Ordering::SeqCst);
                    shared.condvar.notify_all();
                    let _ = events.send(JarvisEvent::LlmStatus {
                        status: "ready".into(),
                    });
                }
                Err(e) => {
                    eprintln!("❌ Ошибка загрузки LLM: {e:#}");
                    // Убираем прежний движок: после неудачной загрузки выбранного
                    // бэкенда ассистент обязан молчать с честной ошибкой, а не
                    // продолжать отвечать оставшейся в слоте старой моделью.
                    discard_engine(&shared);
                    shared.failed.store(true, Ordering::SeqCst);
                    shared.condvar.notify_all();
                    let _ = events.send(JarvisEvent::LlmStatus {
                        status: "failed".into(),
                    });
                }
            }
        })
        .expect("Jarvis LLM worker");
}

/// Перезагрузка LLM на лету: смена бэкенда/модели в настройках.
/// Старый загрузчик отваливается по поколению (см. SharedLlmState.generation).
pub fn reload_llm(shared: &SharedLlm, events: &EventTx) {
    shared.generation.fetch_add(1, Ordering::SeqCst);
    shared.failed.store(false, Ordering::SeqCst);
    shared.missing.store(false, Ordering::SeqCst);
    spawn_llm_loader(shared, events);
}

pub(crate) fn wait_for_engine(
    shared: &SharedLlm,
    timeout: Duration,
) -> Option<MutexGuard<'_, Option<LlmEngine>>> {
    let guard = shared.engine.lock().unwrap_or_else(|e| e.into_inner());
    let (guard, _) = shared
        .condvar
        .wait_timeout_while(guard, timeout, |engine| {
            engine.is_none()
                && !shared.failed.load(Ordering::SeqCst)
                && !shared.missing.load(Ordering::SeqCst)
        })
        .unwrap_or_else(|e| e.into_inner());

    if guard.is_none() {
        if shared.missing.load(Ordering::SeqCst) {
            println!("ℹ️ Модель не скачана — жду загрузки из настроек");
        } else {
            eprintln!("❌ Не дождался готовности LLM за {:?}", timeout);
        }
        None
    } else {
        Some(guard)
    }
}

pub(crate) fn speak(audio_tx: &Sender<AudioMessage>, events: &EventTx, text: &str) {
    let text = if text.trim().is_empty() {
        "Готово".to_string()
    } else {
        text.trim().to_string()
    };
    if text.contains("<think>") || text.contains("<tool>") {
        let mut buffer = streaming::SpeechBuffer::new();
        let mut speech = String::new();
        let mut emit = |part: &str| speech.push_str(part);
        buffer.push(&streaming::strip_think(&text, &mut false), &mut emit);
        buffer.finish(emit);
        if !speech.trim().is_empty() {
            let _ = audio_tx.send(AudioMessage::SynthesizeAndPlay(speech));
        }
    } else {
        let _ = audio_tx.send(AudioMessage::SynthesizeAndPlay(text.clone()));
    }
    let _ = events.send(JarvisEvent::LlmDone { text });
}

/// Реплика только событиями, без аудио-конвейера — iOS: интерфейс сам
/// показывает текст и озвучивает его системным синтезом речи.
pub fn speak_events(events: &EventTx, text: &str) {
    let text = text.trim().to_string();
    let _ = events.send(JarvisEvent::LlmDone { text });
}

/// Синхронный вопрос-ответ (для тестов).
pub fn generate_blocking(
    shared: &SharedLlm,
    system: &str,
    history: &[ChatTurn],
    user: &str,
    cancel: &AtomicBool,
) -> Result<String> {
    let mut guard = wait_for_engine(shared, Duration::from_secs(LLM_WAIT_TIMEOUT_SECS))
        .context("LLM недоступна")?;
    let engine = guard.as_mut().context("LLM недоступна")?;
    engine.generate_streaming(system, history, user, cancel, |_| {}, |_| {})
}

/// Run Dive with the local engine only. Check the actual backend under the same
/// lock as generation so a concurrent settings change cannot send OCR to an API.
pub fn dive_local(
    shared: &SharedLlm,
    system: &str,
    user: &str,
    cancel: &AtomicBool,
) -> Result<String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut slot = loop {
        if cancel.load(Ordering::Acquire) {
            anyhow::bail!("Остановлено.")
        }
        match shared.engine.try_lock() {
            Ok(slot) => break slot,
            Err(std::sync::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(55))
            }
            _ => anyhow::bail!("Локальная модель занята или недоступна."),
        }
    };
    let engine = slot.as_mut().context("Локальная модель ещё не готова")?;
    if matches!(&engine.backend, Backend::Api(_)) {
        anyhow::bail!("Для Dive выберите локальную модель в настройках");
    }
    engine.generate_streaming(system, &[], user, cancel, |_| {}, |_| {})
}

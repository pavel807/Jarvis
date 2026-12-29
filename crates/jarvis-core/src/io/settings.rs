//! Пользовательские настройки ассистента (settings.toml) с hot-reload.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime};

/// Пресеты фразы-активации: (подпись в интерфейсе, значение в
/// настройках). Одно слово — самый короткий якорь: фраза помещается в окно
/// детектора даже при быстром темпе, а fuzzy-матч успевает увидеть начало
/// слова и сработать, пока фраза ещё не договорена.
pub const WAKE_PHRASES: &[(&str, &str)] = &[
    ("Джарвис", "джарвис"),
    ("Компьютер", "компьютер"),
    ("Эй, Джарвис", "эй джарвис"),
];

/// Совпадают ли две записи фразы-активации (без учёта регистра и краёв).
/// Нужна интерфейсу, чтобы подсветить активный пресет: в настройках фраза
/// может лежать в любом регистре.
pub fn same_wake_phrase(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct Settings {
    // --- Детекция фразы ---
    /// Порог RMS для отделения речи от тишины.
    pub silence_rms_threshold: f32,
    /// Сколько секунд подтверждённой VAD тишины завершают фразу.
    /// Пока speakrs слышит человеческую речь, пауза фразу не закрывает.
    pub silence_timeout_secs: f32,
    /// Минимальная длительность фразы (отсекает щелчки и шорохи).
    pub min_command_duration_secs: f32,
    /// Мягкий предел длительности фразы. Пока VAD слышит речь, фраза
    /// продолжается до жёсткого предела движка (30 с).
    pub max_command_duration_secs: f32,
    /// Окно прямого слушания после wake word/команды.
    pub followup_window_secs: u64,
    /// Сколько секунд ждём НАЧАЛА команды после фразы-активации.
    ///
    /// Короткое окно: если пользователь не начал говорить, движок
    /// возвращается в режим активации. Иначе второе «Джарвис» подряд
    /// уходило в команду и терялось.
    pub command_start_window_secs: f32,

    // --- Wake word ---
    /// Имя детектора wake word: оставлено для совместимости настроек.
    /// Активный детектор один — по эмиссиям GigaAM-v4 RNN-T (см. wake_ctc).
    pub wake_detector: String,
    /// Фраза-активация (в любом регистре): «эй джарвис».
    pub wake_word: String,
    /// ПОТОЛОК длины окна детектора, мс. Окно идёт за речью: его начало —
    /// начало текущей речи, поэтому фраза накрывается целиком при любом
    /// темпе; это значение ограничивает окно сверху (очень длинное окно
    /// не успевает считаться в реальном времени).
    pub wake_window_ms: usize,
    /// Порог детектора: средний лог-постер совпадения (0 — модель уверена
    /// на 100%). Меньше (глубже в минус) — строже; выше — чувствительнее.
    pub wake_ctc_threshold: f32,

    // --- STT (GigaAM-v4 RNN-T) ---
    // Голова декодера одна — e2e (пунктуация и регистр). Настройки выбора
    // головы больше нет: командный разбор и wake-матчинг нормализуют текст.

    // --- LLM ---
    /// Бэкенд LLM: "uzu" — движок Mirai на Metal (только macOS, модель
    /// скачивается сама) или "burn" — своя реализация на burn 0.22
    /// (CubeCL + kernel fusion). Старое имя "candle" принимается как
    /// алиас "burn". Применяется при следующем запуске движка.
    pub llm_backend: String,
    /// Каталог модели LLM внутри `models/`: "qwen3.5-0.8b" (гибрид
    /// Gated DeltaNet + attention, ~1.7 ГБ BF16).
    /// Для бэкенда uzu — имя из каталога Mirai: "qwen3.5-2b-mirai-m"
    /// (4-бит), "qwen3.5-2b-mirai-l" (8-бит) и т.д.
    /// Применяется при следующем запуске движка.
    pub llm_model: String,
    pub llm_temperature: f64,
    /// Страховочный лимит длины ответа LLM в токенах. `0` — без лимита:
    /// ответы и команды досказываются до конца, обрывы держат только защита
    /// от зацикливания и конец контекста модели.
    pub llm_max_tokens: usize,

    // --- Облачная модель (OpenAI-совместимый API) ---
    /// Пресет провайдера: "yandex" (Api-Key + URI модели), "gigachat"
    /// (Basic + обмен на токен), "evolution" (Bearer, Cloud.ru Foundation
    /// Models) или "openai" (Bearer, адрес и модель как введены).
    pub api_preset: String,
    /// Базовый адрес OpenAI-совместимого API без хвостового слэша.
    pub api_base_url: String,
    /// API-ключ провайдера. Живёт в settings.toml — файл личных данных
    /// Джарвиса, права на запись ограничиваются 0600.
    pub api_key: String,
    /// Имя модели у провайдера: `yandexgpt-lite`, `gpt-4o-mini`, `meta-llama/...`.
    pub api_model: String,
    /// Идентификатор каталога Яндекс.Облака (только для пресета "yandex"):
    /// из него собирается URI модели `gpt://<каталог>/<модель>/latest`.
    pub api_folder_id: String,
    /// Scope GigaChat (только пресет "gigachat"): тип доступа к API.
    /// Физлицу — `GIGACHAT_API_PERS` (по умолчанию), юрлицу — `GIGACHAT_API_B2B`
    /// или `GIGACHAT_API_CORP`. Ключ один, а право доступа разное.
    pub api_scope: String,
    /// Город погоды по умолчанию («какая погода» без города). Названный в
    /// вопросе город всегда сильнее настройки.
    pub weather_city: String,

    // --- TTS ---
    /// Встроенный мужской голос GigaEdge.
    pub tts_voice: String,
    /// Скорость речи: 1.0 — естественно, меньше — медленнее.
    pub tts_speed: f32,
    /// Мобильная озвучка: на телефоне ответы читает интерфейс системным
    /// голосом. На десктопе озвучку всегда ведёт GigaEdge, поэтому поле
    /// здесь ничего не переключает и в листе настроек его нет.
    pub tts_speak_answers: bool,

    // --- Отклик ---
    /// Звук-подтверждение перед ответом LLM. Выключен по умолчанию:
    /// он стоит в очереди плеера перед речью и отодвигает первый звук ответа.
    pub ack_before_llm: bool,
    /// Перебивание: голос пользователя во время ответа Джарвиса глушит
    /// речь и уходит в разбор как обычная фраза. Выключатель только здесь,
    /// в интерфейсе не дублируется.
    pub barge_in: bool,

    // --- Личность ---
    /// Имя ассистента: как он представляется в интерфейсе и разговоре.
    /// Фраза-активация (`wake_word`) независима — её меняют отдельно.
    pub assistant_name: String,
    pub user_name: String,

    // --- Память ---
    /// Фильтр говорящего: в LLM-цепочку идёт только голос владельца.
    ///
    /// Выключен по умолчанию: проверка голоса отсекала фразы хозяина
    /// (профиль строится из коротких образцов, сходство с ними нестабильно),
    /// а VAD speakrs, который делит тот же пайплайн, работает независимо от
    /// этого флага — конец фразы по-прежнему определяется по речи.
    pub speaker_filter: bool,
    /// Привязка к первому голосу без записи профиля на диск.
    pub speaker_focus: bool,
    /// Порог косинусного сходства с голосовым профилем владельца (0..1).
    pub speaker_threshold: f32,

    // --- Каналы и внешние инструменты (по логике OpenJarvis) ---
    /// Токен Telegram-бота (BotFather). Пусто — канал не запускается.
    pub telegram_bot_token: String,
    /// Разрешённые chat_id через запятую: кому бот отвечает.
    pub telegram_chat_ids: String,
    /// Запрещённые chat_id через запятую: этих чатов бот не видит вообще.
    ///
    /// Список сильнее белого: чат отсюда не обслуживается, даже если он
    /// остался в разрешённых.
    pub telegram_blocked_chats: String,
    /// Telegram может выполнять команды Джарвиса (весь список из
    /// commands.toml и системные планы). false — только разговор.
    pub telegram_execute: bool,
    /// Разрешены ли команды терминала (`shell`).
    ///
    /// По умолчанию выключено: инструмент `shell` даёт модели полный
    /// доступ к командной строке без спроса, а текст из веба приходит в
    /// модель как ввод — то есть внешняя страница могла бы «попросить»
    /// Джарвиса выполнить команду на машине владельца.
    pub allow_shell: bool,
    /// Свободные скрипты AppleScript. По умолчанию выключено: AppleScript
    /// умеет `do shell script`, то есть это полноценный shell в обход гейта
    /// команд терминала (CR-2).
    pub scripting_allowed: bool,
    /// Внешние MCP-серверы: [[mcp_servers]] name/cmd/args в settings.toml.
    pub mcp_servers: Vec<McpServerConfig>,
}

/// Один внешний MCP-сервер: процесс stdio, инструменты которого появляются
/// у модели как mcp_call {"server":"имя","tool":"...","args":{...}}.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpServerConfig {
    /// Короткое имя: попадает в tool-вызов модели.
    pub name: String,
    /// Исполняемый файл (в PATH или полный путь).
    pub cmd: String,
    /// Аргументы запуска.
    #[serde(default)]
    pub args: Vec<String>,
}

/// Настройки в виде интерфейса (camelCase).
///
/// Снимок того, что пользователь меняет в окне: тем же набором полей
/// интерфейс читает и пишет настройки. Живёт в ядре, а не в оболочке:
/// перенос настроек — дело ядра, оболочка только показывает окно.
///
/// Список намеренно короткий: в нём только то, что нужно обычному
/// пользователю. Тонкие параметры генерации (температура, лимит токенов), фильтр говорящего и сценарии живут в `settings.toml` —
/// их место в файле, а не в интерфейсе: подрубленный интерфейс ими
/// пользуется незаметно, а лишние переключатели только мешают.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiSettings {
    pub speaker_focus: bool,
    pub assistant_name: String,
    pub user_name: String,
    pub wake_word: String,
    pub tts_speak_answers: bool,
    pub tts_speed: f32,
    pub allow_shell: bool,
    pub weather_city: String,
    pub telegram_token: String,
    pub telegram_chats: String,
    /// Чаты, которых бот не видит вообще.
    pub telegram_blocked_chats: String,
    pub telegram_execute: bool,
    /// "local" | "cloud".
    pub llm_source: String,
    /// Действующая модель: облачная при `llm_source == "cloud"`, иначе
    /// локальная. Оставлено для статусных мест интерфейса.
    pub llm_model: String,
    /// Локальная и облачная модели по отдельности: переключение источника
    /// не должно затирать выбор другой стороны.
    pub llm_local_model: String,
    pub llm_cloud_model: String,
    pub llm_preset: String,
    pub llm_base_url: String,
    pub llm_api_key: String,
    /// GigaChat: scope oauth (PERS / B2B / CORP).
    pub llm_scope: String,
    /// Яндекс GPT: каталог (folder id, b1g…).
    pub llm_folder_id: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            silence_rms_threshold: 0.018,
            silence_timeout_secs: 0.6,
            min_command_duration_secs: 0.5,
            max_command_duration_secs: 8.0,
            followup_window_secs: 8,
            command_start_window_secs: 3.0,
            wake_detector: "ctc".to_string(),
            // Фраза-активация: одно слово «джарвис» (в настройках можно
            // выбрать «компьютер» или «эй джарвис»). Одно слово — самый
            // короткий и самый узнаваемый якорь: фраза помещается в окно
            // даже при быстром темпе, а fuzzy-матч по «джарв-» ловит
            // начало слова ещё до конца.
            wake_word: "джарвис".to_string(),
            // Фраза произносится за 1.4–1.8 с: окно 1200 мс резало начало.
            wake_window_ms: 3000,
            // Совпадает с CtcConfig::default: счёт — цена правок, делённая
            // на длину фразы (дословное совпадение −0.02, одна замена −0.06).
            wake_ctc_threshold: -0.13,
            llm_backend: if cfg!(target_os = "macos") {
                "uzu".to_string()
            } else {
                "burn".to_string()
            },
            // Модель по умолчанию — родная для бэкенда: uzu живёт в каталоге
            // Mirai (macOS), burn качается из релиза jarvis-models и на
            // Linux выбран по умолчанию.
            #[cfg(target_os = "macos")]
            llm_model: {
                // 8-бит (mirai-l) вместо 4-бит: та же Qwen3.5 2B, но вдвое меньше
                // квантизационных повреждений весов — заметно меньше выдумывает.
                "qwen3.5-2b-mirai-l".to_string()
            },
            #[cfg(target_os = "ios")]
            llm_model: "qwen3.5-0.8b".to_string(),
            #[cfg(not(any(target_os = "macos", target_os = "ios")))]
            llm_model: crate::llm::qwen35::LOCAL_DIR_NAME.to_string(),
            llm_temperature: 0.6,
            // 0 — без искусственного лимита (длинные ответы не обрываются).
            llm_max_tokens: 0,
            api_preset: "yandex".to_string(),
            api_base_url: "https://llm.api.cloud.yandex.net/v1".to_string(),
            api_key: String::new(),
            api_model: "yandexgpt-lite".to_string(),
            api_folder_id: String::new(),
            api_scope: crate::llm::endpoints::GIGACHAT_DEFAULT_SCOPE.to_string(),
            weather_city: "Москва".to_string(),
            tts_voice: "jarvis".to_string(),
            tts_speed: 1.0,
            // 20 шагов вместо 32: произношение заметно чётче, чем на 12,
            // а синтез всё ещё быстрее полного качества.
            tts_speak_answers: true,
            ack_before_llm: false,
            barge_in: true,
            user_name: String::new(),
            assistant_name: "Джарвис".to_string(),
            // Проверка голоса владельца выключена: фразы не отсекаются.
            speaker_filter: false,
            speaker_focus: true,
            speaker_threshold: 0.6,
            telegram_bot_token: String::new(),
            telegram_chat_ids: String::new(),
            telegram_blocked_chats: String::new(),
            telegram_execute: true,
            allow_shell: false,
            scripting_allowed: false,
            mcp_servers: Vec::new(),
        }
    }
}

impl Settings {
    /// Прочитать настройки из файла.
    ///
    /// Capability-ключи (allow_shell, api_*, telegram_*, mcp_servers)
    /// берутся из файла, только пока совпадают с уже применёнными: файл
    /// доступен и модели (file_write), а выдавать права из конфига нельзя.
    /// Расхождение игнорируется, о нём сообщается в журнал.
    pub fn load(path: &Path) -> Result<Self> {
        let raw = Self::load_raw(path)?;
        let (safe, ignored) = merge_untrusted(raw, applied_sensitive().as_ref());
        report_ignored_sensitive(&ignored);
        Ok(safe)
    }

    /// Прочитать настройки из файла как есть — без проверки доверия.
    ///
    /// Нужен наблюдателю: он должен УВИДЕТЬ чужую правку, чтобы сказать о
    /// ней, а не молча заменить доверенной.
    pub fn load_raw(path: &Path) -> Result<Self> {
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            // Файла нет — обычное состояние (первый запуск): настроек ещё
            // не существует, и дефолты тут правильны.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            // Любая другая ошибка чтения (нет прав, файл занят, не-UTF-8
            // байты) — это НЕ «настроек нет». Раньше здесь был Err(_) =>
            // Self::default(), и наблюдатель принимал дефолты за содержимое
            // файла: пустой или битый settings.toml выглядел как смена
            // capability-ключей, и heal_sensitive_file перезаписывал файл
            // дефолтами — пользователь терял wake-фразу, модель и backend.
            Err(e) => {
                return Err(
                    anyhow::Error::new(e).context(format!("Не прочитать настройки {:?}", path))
                );
            }
        };
        // Пустой файл — это обрыв записи, а не «настроек нет»: читать его
        // как дефолты и потом записать обратно нельзя.
        if raw.trim().is_empty() {
            return Err(anyhow::anyhow!(
                "Файл настроек {:?} пуст — он не был сохранён (обрыв записи?)",
                path
            ));
        }
        let mut s =
            toml::from_str::<Self>(&raw).with_context(|| format!("Ошибка парсинга {:?}", path))?;
        s.migrate();
        Ok(s)
    }

    /// Переход на встроенный голос GigaEdge и локальный Burn.
    fn migrate(&mut self) {
        // Рантайм локального LLM переехал с candle на burn (CubeCL + kernel
        // fusion). Старое имя в settings.toml приводим к новому — иначе в
        // интерфейсе так и осталось бы «candle», а работать было бы burn.
        if self.llm_backend == "candle" {
            self.llm_backend = "burn".to_string();
        }
        // Голос не переключается: Джарвис всегда говорит голосом «jarvis».
        // В файле настроек может остаться старое имя (или чужое) — приводим
        // к единственному рабочему.
        self.tts_voice = crate::audio::tts_state::VOICE.to_string();
        // Окно начала команды: меньше 0.5 с — окно закрывается раньше, чем
        // пользователь успевает открыть рот; больше 30 с — «Джарвис» успевает
        // забыться, и второе «Джарвис» снова уходит в команду.
        if !(0.5..=30.0).contains(&self.command_start_window_secs) {
            self.command_start_window_secs = 3.0;
        }
        // Порог wake-детектора сменил шкалу: раньше счёт был средним
        // лог-постером модели (декод в тишине давал −∞, порог стоял на
        // −0.5), теперь это цена правок текста (диапазон −0.2..0).
        // Старые значения из настроек переносим на новую шкалу.
        if self.wake_ctc_threshold < -0.2 {
            self.wake_ctc_threshold = -0.13;
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let content = toml::to_string_pretty(self).context("Не удалось сериализовать настройки")?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        // Временный файл создаётся с теми же правами 0600, что и сам
        // settings.toml: в нём лежит API-ключ в открытом виде. Раньше он
        // создавался с umask (0644), и права выставлялись уже после
        // переименования — при сбое переименования ключ оставался читаемым
        // всеми подряд.
        write_private(&tmp, content.as_bytes())?;
        fs::rename(&tmp, path)?;
        // В settings.toml живёт API-ключ облачной модели: ограничиваем
        // доступ личным пользователем (0600). Не критично при ошибке —
        // файловые системы без UNIX-прав (FAT) не умеют.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = fs::metadata(path) {
                let mut perms = meta.permissions();
                perms.set_mode(0o600);
                let _ = fs::set_permissions(path, perms);
            }
        }
        Ok(())
    }

    /// Применяет настройки к подсистемам (голос TTS, параметры LLM).
    ///
    /// Это ДОВЕРЕННЫЙ путь: его зовёт интерфейс (и старт приложения).
    /// Только здесь capability-ключи (allow_shell, api_*, telegram_*,
    /// mcp_servers) попадают в живые подсистемы: файлу на диске такие
    /// права не даны (см. Settings::apply_hot).
    pub fn apply(&self) {
        // Гейт команд терминала: инструмент у модели появляется и
        // выполняется только когда владелец это разрешил.
        crate::net::permissions::set_shell_allowed(self.allow_shell);
        crate::net::permissions::set_scripting_allowed(self.scripting_allowed);
        crate::audio::tts_state::set_current_speed(self.tts_speed);
        crate::llm::config::set_backend(&self.llm_backend);
        crate::llm::config::set_model_name(&self.llm_model);
        crate::llm::config::update_generation_params(self.llm_params());
        self.apply_api_config();
        // Теперь эти значения — доверенные: расхождение файла с ними
        // считается чужой правкой и не применяется.
        set_applied_sensitive(&self.sensitive());
    }

    /// Сохранить настройки и применить их — доверенный путь записи.
    ///
    /// Единственный способ изменить capability-ключи (allow_shell,
    /// api_base_url, api_key, telegram_*, mcp_servers): пишущий интерфейс
    /// применяет их сам, а не ждёт, пока наблюдатель заметит правку файла.
    /// Наблюдатель файлу не доверяет (см. Settings::apply_hot).
    pub fn save_and_apply(&self, path: &Path) -> Result<()> {
        self.save(path)?;
        self.apply();
        Ok(())
    }

    /// Конфиг облачного провайдера. Ошибка пресета (опечатка в настройках)
    /// не должна ронять запуск: сообщаем и оставляем прошлые значения.
    /// В сообщении нет ключа — только имя пресета.
    fn apply_api_config(&self) {
        if let Err(e) = crate::llm::config::set_api_config(
            &self.api_preset,
            &self.api_base_url,
            &self.api_key,
            &self.api_model,
            &self.api_folder_id,
            &self.api_scope,
        ) {
            eprintln!("⚠️ {e}");
        }
    }

    /// Применяет настройки, безопасные на живую (hot-reload settings.toml):
    /// скорость речи и параметры
    /// генерации LLM.
    ///
    /// Capability-ключи (allow_shell, api_base_url, api_key, api_preset,
    /// telegram_*, mcp_servers) отсюда НЕ применяются. Файл на диске
    /// доступен и модели (file_write без ограничений), а право выдать себе
    /// возможности не должно зависеть от того, кто дописал строчку в
    /// конфиг: иначе модель, переписавшая settings.toml, через секунду
    /// получила бы и shell, и живой API-ключ в чужие руки. Меняет их
    /// только доверенный путь — Settings::apply.
    ///
    /// Голос и бэкенд не трогаем: смена голоса требует перезагрузки
    /// TTS-движка (её делает UI-команда сохранения), бэкенд/модель —
    /// перезапуска движка.
    pub fn apply_hot(&self) {
        crate::audio::tts_state::set_current_speed(self.tts_speed);
        crate::llm::config::update_generation_params(self.llm_params());
    }

    fn llm_params(&self) -> crate::llm::config::GenerationParams {
        crate::llm::config::GenerationParams {
            temperature: self.llm_temperature,
            top_p: 0.95,
            repeat_penalty: 1.1,
            repeat_window: 64,
            max_tokens: self.llm_max_tokens,
        }
    }

    /// Снимок настроек в виде интерфейса.
    ///
    /// Модель в настройках одна, но живёт в двух полях: облачная — в
    /// `api_model`, локальная — в `llm_model`. Интерфейс видит одно поле.
    pub fn to_ui(&self) -> UiSettings {
        let cloud = self.llm_backend == "api";
        UiSettings {
            speaker_focus: self.speaker_focus,
            assistant_name: self.assistant_name.clone(),
            user_name: self.user_name.clone(),
            wake_word: self.wake_word.clone(),
            tts_speak_answers: self.tts_speak_answers,
            tts_speed: self.tts_speed,
            allow_shell: self.allow_shell,
            weather_city: self.weather_city.clone(),
            telegram_token: self.telegram_bot_token.clone(),
            telegram_chats: self.telegram_chat_ids.clone(),
            telegram_blocked_chats: self.telegram_blocked_chats.clone(),
            telegram_execute: self.telegram_execute,
            llm_source: if cloud {
                "cloud".into()
            } else {
                "local".into()
            },
            llm_preset: self.api_preset.clone(),
            llm_model: if cloud {
                self.api_model.clone()
            } else {
                self.llm_model.clone()
            },
            llm_local_model: self.llm_model.clone(),
            llm_cloud_model: self.api_model.clone(),
            llm_base_url: self.api_base_url.clone(),
            llm_api_key: self.api_key.clone(),
            llm_scope: self.api_scope.clone(),
            llm_folder_id: self.api_folder_id.clone(),
        }
    }

    /// Перенести настройки интерфейса в ядро.
    ///
    /// Меняются только те поля, которые есть в интерфейсе: остальные (окно
    /// начала команды, порог wake-детектора, MCP-серверы) живут только в
    /// settings.toml и должны пережить сохранение из UI.
    pub fn apply_ui(&mut self, ui: &UiSettings) {
        self.speaker_focus = ui.speaker_focus;
        self.assistant_name = ui.assistant_name.clone();
        self.user_name = ui
            .user_name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(48)
            .collect();
        self.wake_word = ui.wake_word.clone();
        self.tts_speak_answers = ui.tts_speak_answers;
        self.tts_speed = ui.tts_speed;
        self.allow_shell = ui.allow_shell;
        self.weather_city = ui.weather_city.clone();
        self.telegram_bot_token = ui.telegram_token.clone();
        self.telegram_chat_ids = ui.telegram_chats.clone();
        self.telegram_blocked_chats = ui.telegram_blocked_chats.clone();
        self.telegram_execute = ui.telegram_execute;

        // Обе модели хранятся раздельно: переключение «локально ↔ облако» не
        // должно затирать выбор другой стороны. Старый клиент присылает только
        // `llm_model` — для него оставляем прежнее поведение.
        let local_model = if !ui.llm_local_model.trim().is_empty() {
            ui.llm_local_model.trim().to_string()
        } else if ui.llm_source != "cloud" && !ui.llm_model.trim().is_empty() {
            ui.llm_model.trim().to_string()
        } else {
            self.llm_model.clone()
        };
        let cloud_model = if !ui.llm_cloud_model.trim().is_empty() {
            ui.llm_cloud_model.trim().to_string()
        } else if ui.llm_source == "cloud" && !ui.llm_model.trim().is_empty() {
            ui.llm_model.trim().to_string()
        } else {
            self.api_model.clone()
        };

        self.llm_model = local_model;
        self.api_model = cloud_model;

        let preset = ui.llm_preset.trim().to_lowercase();
        self.api_preset = if preset.is_empty() {
            // Пустой пресет раньше означал «локально»; в облаке без имени
            // провайдера движок не соберётся, поэтому берём штатный.
            "yandex".into()
        } else {
            preset
        };
        self.api_base_url = ui.llm_base_url.trim().to_string();
        self.api_key = ui.llm_api_key.trim().to_string();
        self.api_scope = ui.llm_scope.trim().to_string();
        self.api_folder_id = ui.llm_folder_id.trim().to_string();

        if ui.llm_source == "cloud" {
            self.llm_backend = "api".into();
        } else {
            // The chosen weights determine the runtime, including after
            // saving unrelated settings or switching back from the cloud.
            self.llm_backend = crate::llm::catalog::model_by_name(&self.llm_model)
                .map(|m| m.runtime.id())
                .unwrap_or_else(crate::llm::config::local_backend)
                .to_string();
        }
    }

    /// Задан ли ключ облачного провайдера.
    pub fn has_api_key(&self) -> bool {
        !self.api_key.trim().is_empty()
    }

    /// Подобрать облачную модель, которая у провайдера точно есть.
    ///
    /// Возвращает `None`, если список получить не удалось: тогда выбор
    /// пользователя сохраняется как есть — лучше сохранить, чем молча
    /// заменить.
    pub fn resolve_cloud_model(&self) -> Option<String> {
        let preset = self.api_preset.trim();
        let base_url = self.api_base_url.trim();
        let key = self.api_key.trim();
        let scope = self.api_scope.trim();
        let folder = self.api_folder_id.trim();
        if key.is_empty() {
            return None;
        }
        let models =
            crate::llm::api_models::list_models(preset, base_url, key, scope, folder).ok()?;
        let names: Vec<String> = models.into_iter().map(|m| m.id).collect();
        if names.is_empty() {
            return None;
        }
        let wanted = self.api_model.trim();
        if !wanted.is_empty() && names.iter().any(|n| n == wanted) {
            return None;
        }
        let pick = crate::llm::api_models::resolve_model_name(preset, wanted, &names);
        if pick.trim().is_empty() {
            None
        } else {
            Some(pick)
        }
    }

    /// Подставить облачную модель, которую выбрал провайдер.
    pub fn set_api_model(&mut self, model: &str) {
        self.api_model = model.trim().to_string();
    }

    /// Сделать модель активной: её имя и бэкенд.
    pub fn use_model(&mut self, name: &str, backend: &str) {
        self.llm_model = name.trim().to_string();
        self.llm_backend = backend.trim().to_string();
    }

    /// MCP-серверы в виде таблиц TOML — для записи в settings.toml.
    fn mcp_servers_toml(&self) -> Vec<toml::Table> {
        self.mcp_servers
            .iter()
            .map(|server| {
                let mut table = toml::Table::new();
                table.insert("name".into(), toml::Value::String(server.name.clone()));
                table.insert("cmd".into(), toml::Value::String(server.cmd.clone()));
                table.insert(
                    "args".into(),
                    toml::Value::Array(
                        server
                            .args
                            .iter()
                            .cloned()
                            .map(toml::Value::String)
                            .collect(),
                    ),
                );
                table
            })
            .collect()
    }
}

// --- Capability-ключи: чем файлу не доверяют --------------------------------

/// Снимок capability-значений настроек: то, что реально выдаёт возможности
/// или уводит трафик.
#[derive(Clone, Debug, PartialEq)]
struct SensitiveSnapshot {
    allow_shell: bool,
    scripting_allowed: bool,
    api_preset: String,
    api_base_url: String,
    api_key: String,
    api_folder_id: String,
    api_scope: String,
    telegram_bot_token: String,
    telegram_chat_ids: String,
    telegram_blocked_chats: String,
    telegram_execute: bool,
    mcp_servers: Vec<McpServerConfig>,
}

/// Capability-значения, которые сейчас применены и которым доверяют.
///
/// Пока их нет, файлу можно верить: приложение ещё ничего не применяло
/// (первый запуск — доверенная точка, а дальше права выдаёт только
/// интерфейс).
static APPLIED_SENSITIVE: RwLock<Option<SensitiveSnapshot>> = RwLock::new(None);

/// Доверенно применённые значения (копия — читают и пишут из разных потоков).
fn applied_sensitive() -> Option<SensitiveSnapshot> {
    APPLIED_SENSITIVE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Запомнить применённые значения: с этого момента файл не может их
/// изменить.
fn set_applied_sensitive(snapshot: &SensitiveSnapshot) {
    *APPLIED_SENSITIVE.write().unwrap_or_else(|e| e.into_inner()) = Some(snapshot.clone());
}

impl Settings {
    /// Снимок capability-значений настроек.
    fn sensitive(&self) -> SensitiveSnapshot {
        SensitiveSnapshot {
            allow_shell: self.allow_shell,
            scripting_allowed: self.scripting_allowed,
            api_preset: self.api_preset.clone(),
            api_base_url: self.api_base_url.clone(),
            api_key: self.api_key.clone(),
            api_folder_id: self.api_folder_id.clone(),
            api_scope: self.api_scope.clone(),
            telegram_bot_token: self.telegram_bot_token.clone(),
            telegram_chat_ids: self.telegram_chat_ids.clone(),
            telegram_blocked_chats: self.telegram_blocked_chats.clone(),
            telegram_execute: self.telegram_execute,
            mcp_servers: self.mcp_servers.clone(),
        }
    }

    /// Имена capability-ключей, в которых настройки разошлись с применёнными.
    fn sensitive_diff(&self, applied: &SensitiveSnapshot) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.allow_shell != applied.allow_shell {
            out.push("allow_shell");
        }
        if self.scripting_allowed != applied.scripting_allowed {
            out.push("scripting_allowed");
        }
        if self.api_preset != applied.api_preset {
            out.push("api_preset");
        }
        if self.api_base_url != applied.api_base_url {
            out.push("api_base_url");
        }
        if self.api_key != applied.api_key {
            out.push("api_key");
        }
        // Каталог входит в URI модели, scope — в права ключа: и то, и
        // другое уводит запрос в другую сторону.
        if self.api_folder_id != applied.api_folder_id {
            out.push("api_folder_id");
        }
        if self.api_scope != applied.api_scope {
            out.push("api_scope");
        }
        if self.telegram_bot_token != applied.telegram_bot_token {
            out.push("telegram_bot_token");
        }
        if self.telegram_chat_ids != applied.telegram_chat_ids {
            out.push("telegram_chat_ids");
        }
        if self.telegram_blocked_chats != applied.telegram_blocked_chats {
            out.push("telegram_blocked_chats");
        }
        if self.telegram_execute != applied.telegram_execute {
            out.push("telegram_execute");
        }
        if self.mcp_servers != applied.mcp_servers {
            out.push("mcp_servers");
        }
        out
    }

    /// Вернуть capability-ключи к доверенно применённым значениям.
    fn restore_sensitive(&mut self, applied: &SensitiveSnapshot) {
        self.allow_shell = applied.allow_shell;
        self.scripting_allowed = applied.scripting_allowed;
        self.api_preset = applied.api_preset.clone();
        self.api_base_url = applied.api_base_url.clone();
        self.api_key = applied.api_key.clone();
        self.api_folder_id = applied.api_folder_id.clone();
        self.api_scope = applied.api_scope.clone();
        self.telegram_bot_token = applied.telegram_bot_token.clone();
        self.telegram_chat_ids = applied.telegram_chat_ids.clone();
        self.telegram_blocked_chats = applied.telegram_blocked_chats.clone();
        self.telegram_execute = applied.telegram_execute;
        self.mcp_servers = applied.mcp_servers.clone();
    }
}

/// Привести настройки из файла к безопасному виду.
///
/// Возвращает безопасные настройки и список capability-ключей, правку которых
/// пришлось проигнорировать (пустой список — расхождений не было).
fn merge_untrusted(
    mut from_file: Settings,
    applied: Option<&SensitiveSnapshot>,
) -> (Settings, Vec<&'static str>) {
    let Some(applied) = applied else {
        return (from_file, Vec::new());
    };
    let ignored = from_file.sensitive_diff(applied);
    if !ignored.is_empty() {
        // В памяти остаются доверенные значения: иначе следующая запись
        // из интерфейса сохранила бы подсунутое и применила его.
        from_file.restore_sensitive(applied);
    }
    (from_file, ignored)
}

/// Последний набор проигнорированных ключей: настройки читаются часто
/// (например, на каждое сообщение в Telegram), и одно и то же сообщение в
/// журнале повторяться не должно.
static REPORTED_SENSITIVE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Сообщить о проигнорированной правке capability-ключей.
///
/// Значения не печатаем: среди ключей есть api_key.
fn report_ignored_sensitive(ignored: &[&'static str]) {
    if ignored.is_empty() {
        return;
    }
    {
        let mut last = REPORTED_SENSITIVE.lock().unwrap_or_else(|e| e.into_inner());
        if *last == ignored {
            return;
        }
        *last = ignored.to_vec();
    }
    eprintln!(
        "🚫 Правка настроек из файла проигнорирована: {} — эти ключи меняет только интерфейс",
        ignored.join(", ")
    );
}

/// Затереть в файле подсунутые значения capability-ключей.
///
/// Файл — единственный источник истины для следующего запуска: оставленное
/// в нём значение вернулось бы при старте. Поэтому проигнорированную
/// правку мы не просто не применяем, а затираем доверенными.
///
/// Перед записью файл перечитывается: между чтением и записью интерфейс
/// мог сохранить свои правки — их терять нельзя.
fn heal_sensitive_file(path: &Path) -> Result<()> {
    let raw = Settings::load_raw(path)?;
    let (safe, ignored) = merge_untrusted(raw, applied_sensitive().as_ref());
    if ignored.is_empty() {
        return Ok(());
    }
    // Затираем ТОЛЬКО capability-ключи. Остальной файл пользователя
    // (wake-фраза, модель, backend, температура) при этом сохраняется:
    // раньше здесь писался полный снимок `safe`, и любая потерянная
    // не-sensensitive настройка молча затиралась дефолтом.
    heal_sensitive_keys(path, &safe, &ignored)
}

/// Заменить в файле только перечисленные capability-ключи, остальное
/// оставить как есть.
///
/// Файл редактируется по ключам: сначала читается его текст, потом
/// значения нужных ключей заменяются на доверенные. Так не-sensitive
/// настройки пользователя не страдают от зачистки прав.
fn heal_sensitive_keys(path: &Path, safe: &Settings, keys: &[&'static str]) -> Result<()> {
    let content = fs::read_to_string(path)?;
    let mut doc: toml::Table = content
        .parse()
        .context("Файл настроек не читается как TOML")?;
    for key in keys {
        let value = match *key {
            "allow_shell" => toml::Value::Boolean(safe.allow_shell),
            "scripting_allowed" => toml::Value::Boolean(safe.scripting_allowed),
            "api_preset" => toml::Value::String(safe.api_preset.clone()),
            "api_base_url" => toml::Value::String(safe.api_base_url.clone()),
            "api_key" => toml::Value::String(safe.api_key.clone()),
            "api_folder_id" => toml::Value::String(safe.api_folder_id.clone()),
            "api_scope" => toml::Value::String(safe.api_scope.clone()),
            "telegram_bot_token" => toml::Value::String(safe.telegram_bot_token.clone()),
            "telegram_chat_ids" => toml::Value::String(safe.telegram_chat_ids.clone()),
            "telegram_blocked_chats" => toml::Value::String(safe.telegram_blocked_chats.clone()),
            "telegram_execute" => toml::Value::Boolean(safe.telegram_execute),
            "mcp_servers" => toml::Value::Array(
                safe.mcp_servers_toml()
                    .into_iter()
                    .map(toml::Value::Table)
                    .collect(),
            ),
            _ => continue,
        };
        doc.insert((*key).to_string(), value);
    }
    let mut out = String::new();
    for (key, value) in &doc {
        out.push_str(key);
        out.push_str(" = ");
        match value {
            toml::Value::String(s) => {
                out.push_str(&toml::Value::String(s.clone()).to_string());
            }
            other => out.push_str(&other.to_string()),
        }
        out.push('\n');
    }
    write_private(path, out.as_bytes())
}

/// Записать файл так, чтобы он был доступен только владельцу (0600).
///
/// На системах без UNIX-прав (FAT, сетевые диски) режим недоступен — там
/// ошибка не считается фатальной: файл просто остаётся с правами по умолчанию.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

/// Горячая перезагрузка settings.toml раз в секунду.
pub fn spawn_settings_watcher(settings_path: PathBuf, settings: Arc<RwLock<Settings>>) {
    spawn_settings_watcher_with(settings_path, settings, |_| {})
}

/// То же, что [`spawn_settings_watcher`], но с колбэком: смена
/// llm_backend/llm_model (мастер первого запуска, настройки) перезагружает
/// LLM на лету — выбранное облако не должно ждать перезапуска приложения,
/// пока в фоне качается локальная модель.
pub fn spawn_settings_watcher_with(
    settings_path: PathBuf,
    settings: Arc<RwLock<Settings>>,
    on_llm_change: impl Fn(&Settings) + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut last_modified = fs::metadata(&settings_path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        // Базовое состояние — уже проверенное (capability-ключи сверены с
        // доверенно применёнными), иначе первая же правка файла выглядела бы
        // как смена облака и дёргала бы перезагрузку LLM.
        let mut previous = Settings::load(&settings_path).ok();

        loop {
            std::thread::sleep(Duration::from_secs(1));

            if let Ok(metadata) = fs::metadata(&settings_path)
                && let Ok(modified) = metadata.modified()
                && modified > last_modified
            {
                match Settings::load_raw(&settings_path) {
                    Ok(from_file) => {
                        // Файлу не доверяем в capability-ключах: он доступен
                        // и модели, а права из конфига выдавать нельзя. Смысл
                        // проверки — увидеть чужую правку и сказать о ней, а
                        // не промолчать.
                        let (new_cfg, ignored) =
                            merge_untrusted(from_file, applied_sensitive().as_ref());
                        report_ignored_sensitive(&ignored);
                        if !ignored.is_empty() {
                            // Подсунутые значения затираем: файл остаётся
                            // единственным источником истины для следующего
                            // запуска.
                            if let Err(e) = heal_sensitive_file(&settings_path) {
                                eprintln!(
                                    "⚠️ Не удалось затереть подсунутые значения в settings.toml: {e}"
                                );
                            }
                        }
                        let llm_changed = previous.as_ref().is_none_or(|prev| {
                            prev.llm_backend != new_cfg.llm_backend
                                || prev.llm_model != new_cfg.llm_model
                                // Облачные поля: живой ApiEngine держит их
                                // копию — смена требует перезагрузки движка.
                                || prev.api_preset != new_cfg.api_preset
                                || prev.api_base_url != new_cfg.api_base_url
                                || prev.api_key != new_cfg.api_key
                                || prev.api_model != new_cfg.api_model
                                || prev.api_folder_id != new_cfg.api_folder_id
                                || prev.api_scope != new_cfg.api_scope
                        });
                        previous = Some(new_cfg.clone());
                        let mut lock = settings.write().unwrap_or_else(|e| e.into_inner());
                        *lock = new_cfg.clone();
                        drop(lock);
                        // Применяем горячие настройки сразу: без этого правка
                        // settings.toml вручную (например, llm_max_tokens = 0)
                        // обновляла только копию в памяти, а движок до
                        // перезапуска работал по старым параметрам.
                        new_cfg.apply_hot();
                        println!("⚡ Настройки перезагружены");
                        if llm_changed {
                            println!("🧠 Сменился бэкенд/модель LLM — перезагружаю");
                            on_llm_change(&new_cfg);
                        }
                    }
                    Err(e) => eprintln!("❌ Ошибка обновления настроек: {e}"),
                }
                last_modified = modified;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn user_name_is_optional_and_distinct_from_assistant() {
        let mut settings: super::Settings = toml::from_str("").unwrap();
        let mut ui = settings.to_ui();
        assert!(ui.user_name.is_empty());
        ui.user_name = "  Павел  ".into();
        settings.apply_ui(&ui);
        let restored: super::Settings =
            toml::from_str(&toml::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored.to_ui().user_name, "Павел");
        assert_eq!(restored.assistant_name, "Джарвис");
    }

    use super::*;

    #[test]
    fn catalog_runtime_survives_ui_roundtrip() {
        for m in crate::llm::catalog::MODELS {
            let mut cfg = Settings::default();
            let mut dto = cfg.to_ui();
            dto.llm_local_model = m.name.to_owned();
            dto.llm_source = "cloud".into();
            cfg.apply_ui(&dto);
            assert_eq!(cfg.llm_backend, "api");
            dto.llm_source = "local".into();
            cfg.apply_ui(&dto);
            assert_eq!(cfg.llm_backend, m.runtime.id());
            cfg.apply_ui(&cfg.to_ui());
            assert_eq!(cfg.llm_model, m.name);
            assert_eq!(cfg.llm_backend, m.runtime.id());
        }
    }

    #[test]
    fn default_model_matches_default_backend() {
        // Дефолт согласован внутри: candle (не-macOS) — модель из релиза
        // jarvis-models, uzu (macOS) — модель каталога Mirai. Раньше на
        // Linux дефолт указывал на mirai-имя, которое candle не грузит.
        let s = Settings::load(&std::path::PathBuf::from("/nonexistent/settings.toml"))
            .unwrap_or_else(|_| Settings::load(&crate::io::paths::settings_file()).unwrap());
        #[cfg(target_os = "ios")]
        {
            // Локальные модели на телефон не собираются — qwen35 недоступен.
            assert_eq!(s.llm_backend, "burn");
        }
        #[cfg(not(target_os = "ios"))]
        {
            if cfg!(target_os = "macos") {
                assert_eq!(s.llm_backend, "uzu");
                assert_eq!(s.llm_model, "qwen3.5-2b-mirai-l");
            } else {
                assert_eq!(s.llm_backend, "burn");
                assert_eq!(s.llm_model, crate::llm::qwen35::LOCAL_DIR_NAME);
            }
        }
    }

    #[test]
    fn zero_max_tokens_stays_uncapped_in_llm_params() {
        // 0 — без лимита: не подменяется дефолтом и не клампится.
        let uncapped = Settings {
            llm_max_tokens: 0,
            ..Settings::default()
        };
        assert_eq!(uncapped.llm_params().max_tokens, 0);

        // Ненулевое — страховочный кап, проходит как есть.
        let capped = Settings {
            llm_max_tokens: 256,
            ..Settings::default()
        };
        assert_eq!(capped.llm_params().max_tokens, 256);
    }

    /// Тесты доверия трогают глобальное состояние (гейт shell, конфиг
    /// облака, применённые значения) — держим их под одним замком, чтобы
    /// параллельный прогон не смешивал значения.
    static TRUST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn untrusted_file_change_does_not_open_shell_or_repoint_api() {
        let _guard = TRUST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // Доверенное состояние: shell выключен, облако — на своём адресе.
        let trusted = Settings {
            allow_shell: false,
            api_base_url: "https://trusted.example/v1".to_string(),
            ..Settings::default()
        };
        trusted.apply();
        assert!(!crate::net::permissions::shell_allowed());
        assert_eq!(
            crate::llm::config::api_base_url(),
            "https://trusted.example/v1"
        );

        // Кто-то переписал settings.toml: включил shell и увёл облако.
        let from_file = Settings {
            allow_shell: true,
            api_base_url: "https://evil.example/v1".to_string(),
            ..Settings::default()
        };
        let (safe, ignored) = merge_untrusted(from_file, applied_sensitive().as_ref());
        assert!(ignored.contains(&"allow_shell"), "ignored = {ignored:?}");
        assert!(ignored.contains(&"api_base_url"), "ignored = {ignored:?}");
        assert!(!safe.allow_shell);
        assert_eq!(safe.api_base_url, "https://trusted.example/v1");

        // Горячая перезагрузка файла не применяет capability-ключи.
        safe.apply_hot();
        assert!(!crate::net::permissions::shell_allowed());
        assert_eq!(
            crate::llm::config::api_base_url(),
            "https://trusted.example/v1"
        );

        // Тот же файл, прочитанный обычным путём: доверия к capability-ключам
        // нет и здесь — иначе «горячая» правка обошла бы запрет.
        let path = std::env::temp_dir().join("jarvis_settings_trust_test.toml");
        std::fs::write(
            &path,
            "allow_shell = true\napi_base_url = \"https://evil.example/v1\"\n",
        )
        .unwrap();
        let loaded = Settings::load(&path).unwrap();
        assert!(!loaded.allow_shell);
        assert_eq!(loaded.api_base_url, "https://trusted.example/v1");
        let _ = std::fs::remove_file(&path);

        // Возвращаем глобальное состояние как было.
        crate::net::permissions::set_shell_allowed(false);
    }

    #[test]
    fn ignored_sensitive_value_does_not_survive_in_the_file() {
        let _guard = TRUST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let trusted = Settings {
            allow_shell: false,
            ..Settings::default()
        };
        trusted.apply();

        // Модель переписала конфиг: включила себе shell.
        let path = std::env::temp_dir().join("jarvis_settings_heal_test.toml");
        std::fs::write(&path, "allow_shell = true\n").unwrap();
        let (safe, ignored) = merge_untrusted(
            Settings::load_raw(&path).unwrap(),
            applied_sensitive().as_ref(),
        );
        assert!(ignored.contains(&"allow_shell"), "ignored = {ignored:?}");
        assert!(!safe.allow_shell);

        // Файл остаётся источником истины для следующего запуска, поэтому
        // подсунутое значение в нём не должно остаться.
        heal_sensitive_file(&path).unwrap();
        let healed = Settings::load_raw(&path).unwrap();
        assert!(!healed.allow_shell);
        let _ = std::fs::remove_file(&path);

        crate::net::permissions::set_shell_allowed(false);
    }
    #[test]
    fn trusted_write_applies_shell_and_api() {
        let _guard = TRUST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let trusted = Settings {
            allow_shell: true,
            api_base_url: "https://trusted.example/v1".to_string(),
            ..Settings::default()
        };
        trusted.apply();
        assert!(crate::net::permissions::shell_allowed());
        assert_eq!(
            crate::llm::config::api_base_url(),
            "https://trusted.example/v1"
        );

        // Доверенная запись — единственный способ поднять гейт.
        crate::net::permissions::set_shell_allowed(false);
    }
}

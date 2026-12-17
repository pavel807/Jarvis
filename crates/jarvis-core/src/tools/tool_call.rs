//! Контракт вызова инструмента и результата его выполнения.
//!
//! Типы намеренно живут отдельно от исполнителя: ими пользуются агент,
//! платформенный слой, разбор ответа модели и обученные команды — и ни
//! один из них не должен зависеть от `tools`.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum ToolCall {
    Shell {
        cmd: String,
    },
    OpenApp {
        name: String,
    },
    /// Полностью закрыть приложение (в отличие от `Window { action: close }`,
    /// который закрывает только окно).
    QuitApp {
        name: String,
    },
    OpenUrl {
        url: String,
        /// Браузер, названный в просьбе («в сафари»). `None` — по умолчанию.
        browser: Option<String>,
    },
    OpenPath {
        path: String,
    },
    SetTimer {
        seconds: u64,
        label: Option<String>,
    },
    SetAlarm {
        seconds_from_now: u64,
        label: Option<String>,
    },
    AlarmStop,
    /// Открыть окно утилит Джарвиса. `tab` — "timer" | "stopwatch" | "calendar",
    /// None — вкладка по умолчанию.
    OpenUtils {
        tab: Option<String>,
    },
    CloseUtils,
    /// Проиграть анимацию сборки реактора («проиграй анимацию реактора»).
    PlayReactorIntro,
    /// Управление собственным интерфейсом: вкладки, настройки, mini-режим,
    /// пауза, озвучка. `action` — каноническое действие, `target` — вкладка,
    /// раздел настроек или значение.
    UiControl {
        action: String,
        target: Option<String>,
    },
    SetVolume {
        percent: u8,
    },
    SetBrightness {
        percent: u8,
    },
    Screenshot,
    LockScreen,
    Sleep,
    Notify {
        title: String,
        body: String,
    },
    /// Точная арифметика: «сколько будет 128*46», «17% от 23400». Модель
    /// 2B в арифметике ошибается — считаем детерминированно.
    Calc {
        expr: String,
    },
    ClipboardRead,
    ClipboardWrite {
        text: String,
    },
    AppleScript {
        script: String,
    },
    SystemInfo,
    FileRead {
        path: String,
        /// С какой строки читать (1-based). `None` — с начала.
        offset: Option<usize>,
        /// Сколько строк вернуть. `None` — умолчание движка.
        limit: Option<usize>,
    },
    FileWrite {
        path: String,
        content: String,
    },
    /// Дописать в конец файла, не затирая содержимое.
    FileAppend {
        path: String,
        content: String,
    },
    /// Заменить фрагмент в файле. `old` должен встречаться ровно один раз,
    /// если не указан `all`.
    FileEdit {
        path: String,
        old: String,
        new: String,
        all: bool,
    },
    FileList {
        path: String,
    },
    /// Найти строки с текстом внутри файла или каталога.
    FileSearch {
        query: String,
        path: Option<String>,
        /// Сколько строк контекста вокруг совпадения.
        context: Option<usize>,
    },
    /// Найти файлы по маске имени.
    FileGlob {
        pattern: String,
        path: Option<String>,
    },
    /// Поставить задачу в задачник.
    TaskAdd {
        text: String,
    },
    /// Прочитать задачник голосом.
    TaskList,
    /// Закрыть задачу галочкой.
    TaskDone {
        id: usize,
    },
    /// Удалить задачу из задачника.
    TaskRemove {
        id: usize,
    },
    /// Взять задачу в работу: цикл LLM стартует с её текстом.
    TaskRun {
        id: Option<usize>,
    },
    /// Открыть файл задачника в редакторе.
    TaskOpen,
    /// Найти в интернете (нужно, чтобы узнать точный домен, а не угадать его).
    WebSearch {
        query: String,
    },
    /// Прочитать страницу целиком (текст статьи без меню и скриптов):
    /// «что написано на …», «прочитай, что там» — модель пересказывает.
    ReadPage {
        url: String,
    },
    TimerStop,
    /// Управление окнами приложений: развернуть, свернуть, закрыть, список,
    /// а также столы (воркспейсы) и геометрия: desktop/movetodesktop +
    /// desktop — номер стола, minimizeall, half_left/half_right.
    Window {
        action: String,
        app: Option<String>,
        /// Номер стола для desktop и movetodesktop («3»).
        desktop: Option<String>,
    },
    /// Ввод текста, клавиатурные сочетания и мышь в активном приложении.
    DesktopInput {
        action: crate::platform::desktop::DesktopAction,
    },
    /// Пауза между действиями интерфейса (например, после запуска программы).
    Wait {
        seconds: u64,
    },
    /// Пользовательская команда из commands.toml по имени. Каталог команд с
    /// параметрами приходит в системном промпте; параметры подставляются в
    /// плейсхолдеры `{...}` в значении действия.
    RunCommand {
        name: String,
        args: std::collections::HashMap<String, String>,
    },
    /// Отправить сообщение: через Telegram (бот) или нативное «Сообщения».
    ///
    /// Пустые поля — не ошибка: тогда Джарвис спрашивает недостающее
    /// голосом («Кому писать?» / «Что написать?»).
    SendMessage {
        to: String,
        text: String,
        /// Канал: "telegram" | "messages". None — выбрать автоматически.
        channel: Option<String>,
    },
    /// Прочитать последние посты публичного Telegram-канала: «что нового в
    /// канале <имя>».
    ReadTelegramChannel {
        channel: String,
        /// Что именно нужно из постов (вопрос пользователя). None — все подряд.
        query: Option<String>,
    },
    /// Новая заметка в нативном приложении «Заметки».
    AddNote {
        title: String,
        body: String,
    },
    /// Событие в нативном приложении «Календарь».
    CreateEvent {
        title: String,
        date: String,
        time: String,
    },
    /// Управление музыкой: `play`, `pause`, `stop`, `next`, `previous`.
    /// Цель выбирается на месте: нативная «Музыка» или играющая вкладка
    /// браузера (Яндекс Музыка, YouTube) — управление идёт туда, где звук.
    MusicControl {
        action: String,
        /// Браузер, в котором играет: цель выбиралась автоматически, и
        /// команда уходила не туда, где пользователь слушает.
        app: Option<String>,
    },
    /// Прочитать экран текстом через Accessibility: активное приложение,
    /// окна, кнопки, поля, меню. Без скриншотов и модели зрения.
    UiRead,
    /// Нажать элемент экрана по имени (кнопку, флажок, ссылку, пункт меню).
    UiClick {
        app: Option<String>,
        role: String,
        name: String,
        window: Option<String>,
    },
    /// Вписать текст в поле экрана по имени. `submit` — нажать Enter после.
    UiType {
        app: Option<String>,
        name: String,
        text: String,
        submit: bool,
        window: Option<String>,
    },
    /// Выбрать пункт меню приложения: путь из 1–3 пунктов.
    UiMenu {
        app: Option<String>,
        path: Vec<String>,
    },
    /// Выполнить JavaScript на активной вкладке браузера: «консоль» сайта.
    ///
    /// Через него агент видит страницу изнутри: вызывает функцию сайта,
    /// достаёт данные из DOM, жмёт кнопку, которую не нашёл по имени.
    BrowserJs {
        code: String,
        app: Option<String>,
        /// Необязательная проверка состояния после кода: её результат —
        /// доказательство («клик сработал»), а не текст скрипта.
        expect: Option<String>,
        /// Чего пользователь хотел от плеера: клик, который выключает уже
        /// включённое, не выполняется.
        goal: crate::platform::PlaybackGoal,
    },
    /// Считать текст с экрана: скриншот + системный OCR (Windows Media.Ocr /
    /// macOS Vision / Linux tesseract). Каждая строка приходит с
    /// координатами — клик по любой надписи через desktop_input click.
    /// Путь Computer Use без VL-модели там, где дерево доступности
    /// недоступно (canvas, игры, удалённые сессии).
    ScreenRead,
    /// Запомнить факт о пользователе насовсем (долговременная память,
    /// логика OpenJarvis: устойчивые предпочтения, проекты, ограничения).
    Remember {
        text: String,
    },
    /// Задача по расписанию: каждый день в HH:MM или каждые N минут;
    /// промпт выполняется сам, ответ проговаривается.
    ScheduleAdd {
        prompt: String,
        daily_at: Option<String>,
        every_minutes: Option<u64>,
    },
    ScheduleList,
    ScheduleRemove {
        id: u64,
    },
    /// Внешний инструмент MCP-сервера (серверы — в settings.toml).
    McpCall {
        server: String,
        tool: String,
        args: Value,
    },
    /// Плагин-автоматизация на Spark (`plugin_<имя>`): внешний .sk-файл,
    /// скомпилированный в бинарник. Аргументы — как пришли от модели.
    PluginRun {
        tool: String,
        args: Value,
    },
}

/// Результат инструмента с честным статусом. `speech` — фраза для
/// пользователя, `detail` — данные для модели (вывод команды, список файлов).
/// Никаких «Открываю X» без факта выполнения: не получилось — `ok: false`.
pub struct ToolOutcome {
    pub ok: bool,
    pub speech: String,
    pub detail: String,
    /// Единый контракт результата: статус ставится конструктором и
    /// уточняется верификацией постусловия. Успех (`Succeeded`) присваивает
    /// только проверка — запуск без ошибки остаётся `Unknown`.
    pub status: crate::agent::ExecutionStatus,
    /// Чем подтверждён итог: процесс, значение настройки, файл-доказательство.
    pub evidence: Option<String>,
    /// Результат пустой: инструмент отработал, но ничего не вернул.
    /// Детектор застревания считает такую серию: девять разных слепых проб
    /// подряд с одинаковым «undefined» — это застревание, а не работа.
    pub blank: bool,
    /// Результат проверки состояния (expect): Some(true) — подтверждено,
    /// Some(false) — не подтверждено. Для инструментов без такой проверки —
    /// None.
    pub verified: Option<bool>,
    /// Играет ли музыка на странице после действия.
    pub media_playing: Option<bool>,
    /// Музыка заработала только что — задача выполнена, крутить дальше не
    /// нужно: агент иначе «думает» и выключает обратно.
    pub started_playing: bool,
}

impl ToolOutcome {
    pub fn ok(speech: impl Into<String>) -> Self {
        let speech = speech.into();
        Self {
            ok: true,
            speech: speech.clone(),
            detail: speech,
            status: crate::agent::ExecutionStatus::Unknown,
            evidence: None,
            blank: false,
            verified: None,
            media_playing: None,
            started_playing: false,
        }
    }

    pub fn with_detail(speech: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            ok: true,
            speech: speech.into(),
            detail: detail.into(),
            status: crate::agent::ExecutionStatus::Unknown,
            evidence: None,
            blank: false,
            verified: None,
            media_playing: None,
            started_playing: false,
        }
    }

    pub fn fail(speech: impl Into<String>) -> Self {
        let speech = speech.into();
        Self {
            ok: false,
            speech: speech.clone(),
            detail: speech,
            status: crate::agent::ExecutionStatus::Failed,
            evidence: None,
            blank: false,
            verified: None,
            media_playing: None,
            started_playing: false,
        }
    }

    pub fn fail_with_detail(speech: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            ok: false,
            speech: speech.into(),
            detail: detail.into(),
            status: crate::agent::ExecutionStatus::Failed,
            evidence: None,
            blank: false,
            verified: None,
            media_playing: None,
            started_playing: false,
        }
    }

    /// Операция не поддерживается на этой платформе: отдельный статус,
    /// не маскирующийся под провал или успех.
    pub fn unsupported(speech: impl Into<String>) -> Self {
        let speech = speech.into();
        Self {
            ok: false,
            speech: speech.clone(),
            detail: speech,
            status: crate::agent::ExecutionStatus::Unsupported,
            evidence: None,
            blank: false,
            verified: None,
            media_playing: None,
            started_playing: false,
        }
    }
}

/// Результат разбора ответа модели.
#[derive(Debug, Clone)]
pub enum ToolParse {
    /// Tool-блока нет — это обычный текст.
    None,
    /// Валидный вызов инструмента.
    Call(ToolCall),
    /// Tool-блок есть, но разобрать не удалось. Несёт причину для лога.
    Failed(String),
}

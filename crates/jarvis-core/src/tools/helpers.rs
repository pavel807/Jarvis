//! Мелкие исполнители действий и вкладки утилит.
use crate::tools::tool_call::ToolOutcome;

// =========================================================================
// Нативные приложения: Сообщения, Заметки, Календарь, Музыка
//
// Реализация — в platform: на macOS это iMessage, «Заметки», «Календарь»
// и «Музыка»/вкладки браузеров; на Linux и Windows — системные аналоги там,
// где они есть (музыка — playerctl/SMTC), и честные отказы там, где нет.
// =========================================================================
pub(super) fn add_note_impl(title: &str, body: &str) -> ToolOutcome {
    match crate::platform::add_note(title, body) {
        Ok(speech) => ToolOutcome::ok(speech),
        Err(reason) => ToolOutcome::fail(reason),
    }
}

pub(super) fn create_event_impl(title: &str, date: &str, time: &str) -> ToolOutcome {
    match crate::platform::create_event(title, date, time) {
        Ok(speech) => ToolOutcome::ok(speech),
        Err(reason) => ToolOutcome::fail(reason),
    }
}

pub(super) fn music_control_impl(action: &str, app: Option<&str>) -> ToolOutcome {
    match crate::platform::music_control(action, app) {
        Ok(speech) => ToolOutcome::ok(speech),
        Err(reason) => ToolOutcome::fail(reason),
    }
}

/// Вкладка окна утилит Джарвиса. Фронтенд понимает ровно эти три имени,
/// поэтому всё, что придумала модель, приводится сюда.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UtilsTab {
    Timer,
    Stopwatch,
    Calendar,
}

/// Вкладка, которую показываем, если пользователь сказал просто «утилиты».
pub const UTILS_DEFAULT_TAB: UtilsTab = UtilsTab::Timer;

impl UtilsTab {
    pub fn parse(raw: &str) -> Self {
        let t = raw.to_lowercase();
        if t.contains("секундомер") || t.contains("stopwatch") {
            Self::Stopwatch
        } else if t.contains("календар") || t.contains("calendar") || t.contains("date") {
            Self::Calendar
        } else {
            Self::Timer
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Timer => "timer",
            Self::Stopwatch => "stopwatch",
            Self::Calendar => "calendar",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Timer => "Таймер",
            Self::Stopwatch => "Секундомер",
            Self::Calendar => "Календарь",
        }
    }
}

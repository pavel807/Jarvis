//! Фоновая сцена панели: небо и дек, выбираемые по разделу.

/// Раздел приложения — у него своя сцена.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    Reactor,
    Tasks,
    Utils,
    Journal,
    Settings,
}

impl Scene {
    /// Все разделы в порядке task bar.
    pub const ALL: [Scene; 5] = [
        Scene::Reactor,
        Scene::Tasks,
        Scene::Utils,
        Scene::Journal,
        Scene::Settings,
    ];

    /// Небо раздела.
    pub fn sky(self) -> &'static str {
        match self {
            Scene::Reactor => "backgrounds/scene-sky-reactor.svg",
            Scene::Tasks => "backgrounds/scene-sky-tasks.svg",
            Scene::Utils => "backgrounds/scene-sky-utils.svg",
            Scene::Journal => "backgrounds/scene-sky-journal.svg",
            Scene::Settings => "backgrounds/scene-sky-settings.svg",
        }
    }

    /// Дек комнаты: нижняя полоса, общая для всех разделов.
    pub fn deck(self) -> &'static str {
        "backgrounds/scene-deck-room.svg"
    }
}

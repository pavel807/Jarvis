//! Фоновая сцена панели: небо и дек, выбираемые по разделу.
//!
//! Раньше сцена указывала путь к SVG-файлу. Теперь небо рисует WGSL-шейдер,
//! а сцена задаёт параметры: какая палитра и какой рисунок звёзд.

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

    /// Имя сцены — по нему ищется блок данных неба в `sky_data`.
    pub fn name(self) -> &'static str {
        match self {
            Scene::Reactor => "reactor",
            Scene::Tasks => "tasks",
            Scene::Utils => "utils",
            Scene::Journal => "journal",
            Scene::Settings => "settings",
        }
    }
}

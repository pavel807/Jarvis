//! Каталог локальных моделей мозга: все, что приложение умеет ставить.
//!
//! Два рантайма:
//! - burn — safetensors из `models/` (Qwen3.5 0.8B): GPU через wgpu
//!   (Metal на macOS, Vulkan/DX12 на Windows и Linux), иначе CPU;
//! - uzu (движок Mirai) — модели из каталога Mirai: Qwen3.5 0.8B/2B/4B/9B
//!   в 4 битах (mirai-m) и 8 битах (mirai-l). Metal на macOS, CPU/Vulkan
//!   на Windows и Linux.
//!
//! Каталог — единственный источник правды: по нему строятся карточки в
//! листе «Модели», диалог загрузки и выбор бэкенда в настройках.

/// Рантайм, на котором считает модель.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Runtime {
    /// burn: safetensors, считает сам крейт (GPU через CubeCL или CPU).
    Burn,
    /// uzu: движок Mirai, модели из каталога Mirai (wasm-веса).
    Uzu,
}

impl Runtime {
    /// Имя рантайма как в настройках (`llm_backend`).
    pub fn id(self) -> &'static str {
        match self {
            Runtime::Burn => "burn",
            Runtime::Uzu => "uzu",
        }
    }

    /// Пояснение для интерфейса: где считает и что нужно.
    pub fn note(self) -> &'static str {
        match (self, cfg!(target_os = "macos")) {
            (Runtime::Burn, true) => "burn · GPU (Metal)",
            (Runtime::Burn, false) => "burn · GPU/CPU",
            (Runtime::Uzu, true) => "uzu · Metal (GPU)",
            (Runtime::Uzu, false) => "uzu · CPU/Vulkan",
        }
    }
}

/// Локальная модель мозга.
#[derive(Clone, Copy, Debug)]
pub struct LocalModel {
    /// Имя в настройках (`llm_model`).
    pub name: &'static str,
    /// Название для интерфейса.
    pub title: &'static str,
    /// Рантайм.
    pub runtime: Runtime,
    /// Примерный размер весов, МБ.
    pub size_mb: u64,
    /// Идентификатор в каталоге Mirai (для uzu).
    pub registry_id: Option<&'static str>,
}

/// Все модели, доступные приложению.
pub const MODELS: &[LocalModel] = &[
    LocalModel {
        name: "qwen3.5-0.8b",
        title: "Qwen3.5 0.8B",
        runtime: Runtime::Burn,
        size_mb: 1328,
        // Это НЕ модель Mirai: веса лежат в models/qwen3.5-0.8b и грузятся
        // движком burn. Раньше здесь стоял registry_id 4-битного двойника —
        // имя→каталог переставал быть однозначным, и одна карточка в
        // интерфейсе описывала два разных набора весов.
        registry_id: None,
    },
    LocalModel {
        name: "qwen3.5-0.8b-mirai-m",
        title: "Qwen3.5 0.8B · 4 бита",
        runtime: Runtime::Uzu,
        size_mb: 520,
        registry_id: Some("alibaba:qwen3.5:0.8b:mirai:mirai-m:4"),
    },
    LocalModel {
        name: "qwen3.5-0.8b-mirai-l",
        title: "Qwen3.5 0.8B · 8 бит",
        runtime: Runtime::Uzu,
        size_mb: 940,
        registry_id: Some("alibaba:qwen3.5:0.8b:mirai:mirai-l:8"),
    },
    LocalModel {
        name: "qwen3.5-2b-mirai-m",
        title: "Qwen3.5 2B · 4 бита",
        runtime: Runtime::Uzu,
        size_mb: 1300,
        registry_id: Some("alibaba:qwen3.5:2b:mirai:mirai-m:4"),
    },
    LocalModel {
        name: "qwen3.5-2b-mirai-l",
        title: "Qwen3.5 2B · 8 бит",
        runtime: Runtime::Uzu,
        size_mb: 2300,
        registry_id: Some("alibaba:qwen3.5:2b:mirai:mirai-l:8"),
    },
    LocalModel {
        name: "qwen3.5-4b-mirai-m",
        title: "Qwen3.5 4B · 4 бита",
        runtime: Runtime::Uzu,
        size_mb: 2500,
        registry_id: Some("alibaba:qwen3.5:4b:mirai:mirai-m:4"),
    },
    LocalModel {
        name: "qwen3.5-4b-mirai-l",
        title: "Qwen3.5 4B · 8 бит",
        runtime: Runtime::Uzu,
        size_mb: 4400,
        registry_id: Some("alibaba:qwen3.5:4b:mirai:mirai-l:8"),
    },
    LocalModel {
        name: "qwen3.5-9b-mirai-m",
        title: "Qwen3.5 9B · 4 бита",
        runtime: Runtime::Uzu,
        size_mb: 5400,
        registry_id: Some("alibaba:qwen3.5:9b:mirai:mirai-m:4"),
    },
    LocalModel {
        name: "qwen3.5-9b-mirai-l",
        title: "Qwen3.5 9B · 8 бит",
        runtime: Runtime::Uzu,
        size_mb: 9500,
        registry_id: Some("alibaba:qwen3.5:9b:mirai:mirai-l:8"),
    },
];

/// Модель по имени из настроек.
pub fn model_by_name(name: &str) -> Option<&'static LocalModel> {
    MODELS.iter().find(|m| m.name == name)
}

/// Все модели рантайма.
pub fn models_of(runtime: Runtime) -> impl Iterator<Item = &'static LocalModel> {
    MODELS.iter().filter(move |m| m.runtime == runtime)
}

/// Рантайм по умолчанию для платформы: macOS — uzu (Metal), Windows и
/// Linux — burn (GPU через wgpu, иначе CPU).
pub fn default_runtime() -> Runtime {
    if cfg!(target_os = "macos") {
        Runtime::Uzu
    } else {
        Runtime::Burn
    }
}

/// Идентификатор модели в каталоге Mirai (по имени из настроек).
pub fn registry_id(model_name: &str) -> Option<&'static str> {
    model_by_name(model_name).and_then(|m| m.registry_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_unique_and_complete() {
        let mut names: Vec<&str> = MODELS.iter().map(|m| m.name).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "в каталоге есть повторяющиеся имена");
        // Все модели uzu обязаны иметь идентификатор каталога Mirai.
        for m in MODELS.iter().filter(|m| m.runtime == Runtime::Uzu) {
            assert!(m.registry_id.is_some(), "{} без registry_id", m.name);
        }
    }

    #[test]
    fn registry_mapping_is_injective() {
        // Каждое имя из каталога должно вести в свой каталог Mirai:
        // два разных имени на один и тот же вес дают две карточки об одном
        // файле, удаление одной не убирает другую, а «установлено» считается
        // по разным папкам.
        let mut ids: Vec<&str> = MODELS
            .iter()
            .filter_map(|m| m.registry_id)
            .collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "два имени ведут в один каталог Mirai");
    }

    #[test]
    fn registry_id_resolves_mirai_models() {
        // Burn-модель — НЕ модель Mirai: её веса лежат в models/, а каталог
        // Mirai о ней не знает. Раньше здесь стоял id 4-битного двойника, и
        // два разных имени вели в один и тот же каталог.
        assert_eq!(registry_id("qwen3.5-0.8b"), None);
        assert_eq!(
            registry_id("qwen3.5-0.8b-mirai-m"),
            Some("alibaba:qwen3.5:0.8b:mirai:mirai-m:4")
        );
        assert_eq!(
            registry_id("qwen3.5-9b-mirai-l"),
            Some("alibaba:qwen3.5:9b:mirai:mirai-l:8")
        );
        assert_eq!(registry_id("какая-то-другая"), None);
    }

    #[test]
    fn default_runtime_follows_platform() {
        let expected = if cfg!(target_os = "macos") {
            Runtime::Uzu
        } else {
            Runtime::Burn
        };
        assert_eq!(default_runtime(), expected);
    }
}

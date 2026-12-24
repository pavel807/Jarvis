//! События ОС: клавиши, мышь, скролл.

pub use crate::types::OSEvent;

/// Состояние удерживаемых клавиш / кнопок мыши.
#[derive(Debug, Clone, Default)]
pub struct HeldState {
    pub keys: std::collections::HashSet<String>,
    pub mouse: Option<String>,
}

impl HeldState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_held(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    pub fn press(&mut self, key: &str) {
        self.keys.insert(key.to_string());
    }

    pub fn release(&mut self, key: &str) {
        self.keys.remove(key);
    }

    pub fn release_all(&mut self) {
        self.keys.clear();
        self.mouse = None;
    }
}

/// Модификаторы, которые считаются «аккордными».
pub const CHORD_MODIFIERS: &[&str] = &["cmd", "control", "option", "shift"];

/// Клавиши фокуса (Space, Return).
pub const FOCUS_KEYS: &[&str] = &["space", "return"];

/// Модификаторные клавиши.
pub const MODIFIER_KEYS: &[&str] = &["cmd", "control", "option", "shift", "fn", "globe"];

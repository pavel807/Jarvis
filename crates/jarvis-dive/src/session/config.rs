//! Конфигурация Freefall-агента.
//!
//! Читается из `settings.toml` (секция `[freefall]`) и из `BrainConfig`.

use serde::{Deserialize, Serialize};

/// Конфигурация планировщика (brain).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainConfig {
    pub max_turns: i32,
    pub max_seconds: f64,
    pub max_tokens: i32,
    pub frames_per_turn: i32,
    pub app_response_timeout_s: f64,
    pub dry_run: bool,
    pub verify_done: bool,
    pub done_threshold: f64,
    pub early_done_threshold: Option<f64>,
    pub replan_check: Option<bool>,
    pub replan_min_area: f64,
    pub show_events: bool,
    pub coordinate_space: String,
    pub language: String,
    pub guide: bool,
    pub platform: Option<String>,
    pub draw: bool,
    pub draw_visible: bool,
    pub app_client: bool,
    pub background: bool,
    pub frames_held_max_s: f64,
    pub private_drive: bool,
}

impl Default for BrainConfig {
    fn default() -> Self {
        Self {
            max_turns: 6,
            max_seconds: 120.0,
            max_tokens: 600,
            frames_per_turn: 1,
            app_response_timeout_s: 1.5,
            dry_run: true,
            verify_done: true,
            done_threshold: 0.5,
            early_done_threshold: Some(0.8),
            replan_check: None,
            replan_min_area: 0.02,
            show_events: true,
            coordinate_space: "auto".into(),
            language: String::new(),
            guide: false,
            platform: None,
            draw: true,
            draw_visible: false,
            app_client: false,
            background: false,
            frames_held_max_s: 30.0,
            private_drive: false,
        }
    }
}

/// Секция `[freefall]` в settings.toml.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreefallConfig {
    pub enabled: bool,
    pub model: Option<String>,
    pub max_turns: Option<i32>,
    pub dry_run: Option<bool>,
    pub coordinate_space: Option<String>,
    pub language: Option<String>,
    pub guide: Option<bool>,
    pub draw: Option<bool>,
    pub background: Option<bool>,
}

impl Default for FreefallConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: None,
            max_turns: None,
            dry_run: Some(true),
            coordinate_space: None,
            language: None,
            guide: None,
            draw: Some(true),
            background: None,
        }
    }
}

impl FreefallConfig {
    /// Слияние с `BrainConfig::default()` — настройки из файла перекрывают
    /// дефолты.
    pub fn to_brain_config(&self) -> BrainConfig {
        let mut cfg = BrainConfig::default();
        if let Some(v) = self.max_turns {
            cfg.max_turns = v;
        }
        if let Some(v) = self.dry_run {
            cfg.dry_run = v;
        }
        if let Some(ref v) = self.coordinate_space {
            cfg.coordinate_space = v.clone();
        }
        if let Some(ref v) = self.language {
            cfg.language = v.clone();
        }
        if let Some(v) = self.guide {
            cfg.guide = v;
        }
        if let Some(v) = self.draw {
            cfg.draw = v;
        }
        if let Some(v) = self.background {
            cfg.background = v;
        }
        cfg
    }
}

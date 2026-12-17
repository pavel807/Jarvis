//! Общие типы, используемые провайдерами, decider'ом, capture и brain.
//!
//! Без зависимостей — каждый модуль может импортировать.

use base64::engine::Engine as _;
use serde::{Deserialize, Serialize};

/// Одно сообщение чата. `content` — обычный текст; изображения передаются
/// отдельно через [`Frame`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    System,
    User,
    Assistant,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// Где захваченный дисплей находится в глобальном экранном пространстве.
///
/// Главный дисплей начинается с (0, 0), Y растёт вниз. Геометрия в
/// Quartz-пунктах на macOS и в физических пикселях на Windows (scale 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayGeometry {
    pub display_id: i64,
    pub x: f64,
    pub y: f64,
    pub width_pt: f64,
    pub height_pt: f64,
    pub scale: f64,
    pub is_main: bool,
}

impl Default for DisplayGeometry {
    fn default() -> Self {
        Self {
            display_id: 0,
            x: 0.0,
            y: 0.0,
            width_pt: 0.0,
            height_pt: 0.0,
            scale: 2.0,
            is_main: true,
        }
    }
}

/// Один захваченный, уменьшенный, JPEG-закодированный кадр экрана.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    pub width: i32,   // screenshot pixel space the model sees (<= 1280 long edge)
    pub height: i32,
    pub t: f64,       // session clock seconds at capture
    pub seq: i64,
    pub display: Option<DisplayGeometry>,
    pub changed: bool,
    pub diff: f64,
    pub label: String,
    pub meta: serde_json::Value,
}

impl Frame {
    pub fn new(jpeg: Vec<u8>, width: i32, height: i32, t: f64) -> Self {
        Self {
            jpeg,
            width,
            height,
            t,
            seq: 0,
            display: None,
            changed: true,
            diff: 0.0,
            label: String::new(),
            meta: serde_json::Value::Null,
        }
    }

    pub fn mime() -> &'static str {
        "image/jpeg"
    }

    pub fn b64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.jpeg)
    }

    pub fn data_url(&self) -> String {
        format!("data:image/jpeg;base64,{}", self.b64())
    }
}

/// Опциональное описание функции/инструмента. MVP управляет моделями через
/// грамматику строк-команд, поэтому большинство адаптеров игнорируют tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// Результат выполнения команды.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecResult {
    pub ok: bool,
    pub message: String,
}

/// Состояние удерживаемых клавиш/кнопок.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldState {
    pub keys: Vec<String>,
    pub mouse: Option<String>,
}

/// Событие ОС (для логов / стриминга).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OSEvent {
    KeyDown { key: String, code: i64 },
    KeyUp { key: String, code: i64 },
    MouseMove { x: i32, y: i32 },
    MouseDown { button: String, x: i32, y: i32 },
    MouseUp { button: String, x: i32, y: i32 },
    Scroll { dx: i32, dy: i32, x: i32, y: i32 },
}

/// Строка-команда, распарсенная из вывода модели.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub verb: String,
    pub args: serde_json::Value,
    pub raw: String,
    pub index: i32,
    pub as_written: String,
}
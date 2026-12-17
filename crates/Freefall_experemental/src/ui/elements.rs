//! Accessibility element tables from the client (`ax.elements()`, PROTOCOL.md).
//!
//! Ported from `freefall/elements.py`. The client reads the target app's
//! accessibility tree into a numbered table (id, role, name, value, enabled,
//! rect in the frame's pixels) and pushes it when it changes. The planner
//! gets it next to the screenshot and may act on an element by id
//! (`press #12`, `type #7 "Jev"`, `focus #3`) instead of guessing pixels.
//!
//! Privacy: tables are accepted only from a client that limits capture and
//! input to one target app. Elements whose centre is outside the frame are
//! dropped here, so nothing the screenshot does not show reaches a model.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};


/// What the prompt may carry; the client sends at most this many.
pub const MAX_ELEMENTS: usize = 150;
/// A table longer than this is refused outright.
pub const MAX_WIRE_ELEMENTS: usize = 300;
/// Maximum text field length kept from the client.
pub const MAX_TEXT: usize = 200;
/// Value shown in prompt lines.
pub const PROMPT_VALUE_CHARS: usize = 60;

/// The AX help text (tooltip); ancestor: nearest named ancestor; dialog: the
/// title and text of the dialog/sheet/alert around it. The safety gate reads
/// all three.
pub const TEXT_KEYS: &[&str] = &[
    "title", "label", "placeholder", "id", "value", "help", "ancestor", "dialog",
];

/// The open menu, popover, sheet or dialog an element sits in.
pub const LAYERS: &[&str] = &["menu", "popover", "sheet", "dialog"];

/// Roles the model may click/type into.
pub const ACTIONABLE: &[&str] = &[
    "AXButton",
    "AXCheckBox",
    "AXRadioButton",
    "AXMenuItem",
    "AXMenuButton",
    "AXPopUpButton",
    "AXLink",
    "AXDisclosureTriangle",
    "AXTab",
    "AXTextField",
    "AXTextArea",
    "AXSearchField",
    "AXComboBox",
    "AXCell",
    "AXRow",
    "AXSlider",
    "AXIncrementor",
    "AXColorWell",
];

/// True when `c` is a Unicode format character (category Cf): zero-width
/// spaces/joiners, soft hyphen, bidi controls. Those are dropped rather than
/// spaced, so "Se\u{200b}nd" reads as Send for the safety gate.
pub fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061C}'
            | '\u{06DD}'
            | '\u{070F}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

fn is_printable(c: char) -> bool {
    !c.is_control()
        && !is_format_char(c)
        && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{FFFC}' | '\u{FFFD}')
}

/// One line of printable text, capped; None when empty or not a string.
pub fn clean_text(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    let mut out = String::with_capacity(s.len().min(MAX_TEXT * 4));
    let mut chars = 0usize;
    let mut pending_space = false;
    for ch in s.chars() {
        if is_format_char(ch) {
            continue;
        }
        if !is_printable(ch) || ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if chars == MAX_TEXT {
                break;
            }
            out.push(' ');
            chars += 1;
            pending_space = false;
        }
        if chars == MAX_TEXT {
            break;
        }
        out.push(ch);
        chars += 1;
    }
    if out.is_empty() { None } else { Some(out) }
}

fn int32(v: &Value) -> Option<i32> {
    let n = v.as_i64()?;
    i32::try_from(n).ok()
}

/// One element from the accessibility table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Element {
    pub role: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// The element's accessibility id attribute (wire key `"id"`).
    #[serde(rename = "id", skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ancestor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<String>,
    /// `Some(false)` when the wire explicitly marked the element disabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
}

impl Element {
    /// The element's visible name: title, label, placeholder, help, then id.
    pub fn name(&self) -> String {
        for s in [
            &self.title,
            &self.label,
            &self.placeholder,
            &self.help,
            &self.identifier,
        ]
        .into_iter()
        .flatten()
        {
            let t = s.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        String::new()
    }

    /// Every name the element goes by, for the safety gate's name floor.
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(5);
        for s in [
            &self.title,
            &self.label,
            &self.placeholder,
            &self.help,
            &self.identifier,
        ]
        .into_iter()
        .flatten()
        {
            let t = s.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        if out.is_empty()
            && let Some(a) = &self.ancestor
        {
            let t = a.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        out
    }

    /// `AXButton` → `button`, `AXTextField` → `textfield`.
    pub fn role_short(&self) -> String {
        let r = self.role.trim();
        let base = r.strip_prefix("AX").unwrap_or(r);
        if base.is_empty() {
            "element".into()
        } else {
            base.to_lowercase()
        }
    }

    /// Kept for compatibility with the earlier API.
    pub fn role(&self) -> String {
        self.role_short()
    }

    pub fn is_disabled(&self) -> bool {
        self.enabled == Some(false)
    }

    pub fn dialog_text(&self) -> String {
        self.dialog
            .as_ref()
            .map(|d| d.trim().to_string())
            .unwrap_or_default()
    }

    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    /// JSON object with the same keys as the Python element dict (used in
    /// `Command.args["element"]` for the safety gate and routines).
    pub fn to_value(&self) -> Value {
        let mut map = Map::with_capacity(14);
        map.insert("role".into(), Value::String(self.role.clone()));
        map.insert("x".into(), Value::from(self.x));
        map.insert("y".into(), Value::from(self.y));
        map.insert("w".into(), Value::from(self.w));
        map.insert("h".into(), Value::from(self.h));
        for (key, val) in [
            ("title", &self.title),
            ("label", &self.label),
            ("placeholder", &self.placeholder),
            ("id", &self.identifier),
            ("value", &self.value),
            ("help", &self.help),
            ("ancestor", &self.ancestor),
            ("dialog", &self.dialog),
        ] {
            if let Some(s) = val {
                map.insert(key.into(), Value::String(s.clone()));
            }
        }
        if self.enabled == Some(false) {
            map.insert("enabled".into(), Value::Bool(false));
        }
        if let Some(layer) = &self.layer {
            map.insert("layer".into(), Value::String(layer.clone()));
        }
        Value::Object(map)
    }
}

/// A validated table of elements for one frame size.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementTable {
    /// The client's id for this table; element commands carry it back.
    pub table: String,
    pub frame_seq: i64,
    pub width: i32,
    pub height: i32,
    pub elements: Vec<(i64, Element)>,
    pub truncated: bool,
    pub t: f64,
}

impl ElementTable {
    pub fn get(&self, n: i64) -> Option<&Element> {
        self.elements
            .iter()
            .find(|(id, _)| *id == n)
            .map(|(_, el)| el)
    }

    pub fn len(&self) -> usize {
        self.elements.len()
    }

    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    pub fn fits(&self, width: i32, height: i32) -> bool {
        self.width == width && self.height == height
    }

    fn push_line(&self, n: i64, el: &Element, space: &str, line: &mut String) {
        let (mut cx, mut cy) = el.center();
        if space == "norm1000" {
            // Centers are within the frame, so the rounded scaled value fits i32.
            cx = (f64::from(cx) * 1000.0 / f64::from(self.width.max(1))).round() as i32;
            cy = (f64::from(cy) * 1000.0 / f64::from(self.height.max(1))).round() as i32;
        }
        let name = el.name();
        let role = el.role_short();
        line.reserve(role.len() + name.len() + 24);
        let _ = write!(line, "#{n} {role}");
        if !name.is_empty() {
            let short: String = name.chars().take(PROMPT_VALUE_CHARS).collect();
            line.push(' ');
            line.push_str(&quote(&short));
        }
        if let Some(value) = &el.value
            && !value.is_empty()
            && value != &name
        {
            let short: String = value.chars().take(PROMPT_VALUE_CHARS).collect();
            line.push_str(" = ");
            line.push_str(&quote(&short));
        }
        if el.enabled == Some(false) {
            line.push_str(" (disabled)");
        }
        if let Some(layer) = &el.layer {
            let _ = write!(line, " (in open {layer})");
        }
        let _ = write!(line, " @{cx},{cy}");
    }

    /// Compact prompt lines: `#2 button "Search" @734,144`.
    pub fn lines(&self, space: &str, limit: usize) -> Vec<String> {
        let mut out = Vec::new();
        for (n, el) in self.elements.iter().take(limit) {
            let mut line = String::new();
            self.push_line(*n, el, space, &mut line);
            out.push(line);
        }
        out
    }

    /// Append the compact prompt lines to `out`, separated by newlines.
    pub fn append_lines(&self, space: &str, limit: usize, out: &mut String) {
        if limit == 0 {
            return;
        }
        for (i, (n, el)) in self.elements.iter().take(limit).enumerate() {
            if i > 0 {
                out.push('\n');
            }
            self.push_line(*n, el, space, out);
        }
    }

    /// Names and values for a decision question ("App state ...").
    pub fn state_text(&self, limit: usize) -> String {
        let mut out = String::new();
        for (_, el) in self.elements.iter().take(limit) {
            let name = el.name();
            let value = el.value.as_deref().unwrap_or("");
            if name.is_empty() && value.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push_str("; ");
            }
            let role = el.role_short();
            if !name.is_empty() {
                let short: String = name.chars().take(40).collect();
                let _ = write!(out, "{role} {}", quote(&short));
            } else {
                out.push_str(&role);
            }
            if !value.is_empty() && value != name {
                let short: String = value.chars().take(PROMPT_VALUE_CHARS).collect();
                out.push_str(" = ");
                out.push_str(&quote(&short));
            }
        }
        out
    }
}

/// Validate an `ax.elements()` payload.
pub fn parse_table(data: &Value) -> Result<ElementTable, String> {
    let obj = data.as_object().ok_or("invalid element table payload")?;
    let table = obj
        .get("table")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty() && s.chars().count() <= 64 && s.chars().all(is_printable))
        .ok_or("invalid element table id")?;
    let seq = obj
        .get("frame_seq")
        .and_then(|v| v.as_i64())
        .filter(|v| *v >= 0)
        .ok_or("invalid element table frame_seq")?;
    let frame = obj
        .get("frame")
        .and_then(|v| v.as_array())
        .ok_or("invalid element table frame size")?;
    let [fw_v, fh_v] = frame.as_slice() else {
        return Err("invalid element table frame size".into());
    };
    let fw = int32(fw_v)
        .filter(|v| *v > 0)
        .ok_or("invalid element table frame size")?;
    let fh = int32(fh_v)
        .filter(|v| *v > 0)
        .ok_or("invalid element table frame size")?;
    let els = obj
        .get("elements")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() <= MAX_WIRE_ELEMENTS)
        .ok_or("invalid or oversized element list")?;

    let mut out: Vec<(i64, Element)> = Vec::with_capacity(els.len().min(MAX_ELEMENTS));
    let mut seen: HashSet<i64> = HashSet::with_capacity(els.len().min(MAX_ELEMENTS));
    for e in els {
        let eo = e.as_object().ok_or("invalid element")?;
        let n = eo
            .get("n")
            .and_then(|v| v.as_i64())
            .filter(|n| *n >= 1 && i32::try_from(*n).is_ok())
            .ok_or("invalid element")?;
        let role = clean_text(eo.get("role").unwrap_or(&Value::Null)).ok_or("invalid element")?;
        let x = eo
            .get("x")
            .and_then(int32)
            .ok_or("invalid element")?;
        let y = eo
            .get("y")
            .and_then(int32)
            .ok_or("invalid element")?;
        let ew = eo
            .get("w")
            .and_then(int32)
            .ok_or("invalid element")?;
        let eh = eo
            .get("h")
            .and_then(int32)
            .ok_or("invalid element")?;
        if !seen.insert(n) {
            return Err("invalid element".into());
        }
        let cx = x + ew.div_euclid(2);
        let cy = y + eh.div_euclid(2);
        if ew <= 0 || eh <= 0 || cx < 0 || cy < 0 || cx >= fw || cy >= fh {
            continue; // not on the frame: the model cannot see it
        }
        let mut role = role;
        if let Some((idx, _)) = role.char_indices().nth(64) {
            role.truncate(idx);
        }
        let text = |k: &str| eo.get(k).and_then(clean_text);
        let enabled = if eo.get("enabled") == Some(&Value::Bool(false)) {
            Some(false)
        } else {
            None
        };
        let layer = eo
            .get("layer")
            .and_then(|v| v.as_str())
            .filter(|l| LAYERS.contains(l))
            .map(|l| l.to_string());
        out.push((
            n,
            Element {
                role,
                x,
                y,
                w: ew,
                h: eh,
                title: text("title"),
                label: text("label"),
                placeholder: text("placeholder"),
                identifier: text("id"),
                value: text("value"),
                help: text("help"),
                ancestor: text("ancestor"),
                dialog: text("dialog"),
                enabled,
                layer,
            },
        ));
        if out.len() >= MAX_ELEMENTS {
            break;
        }
    }
    let capped = out.len() >= MAX_ELEMENTS && els.len() > out.len();
    Ok(ElementTable {
        table: table.to_string(),
        frame_seq: seq,
        width: fw,
        height: fh,
        elements: out,
        truncated: obj.get("truncated") == Some(&Value::Bool(true)) || capped,
        t: now_secs(),
    })
}

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

struct StoreInner {
    latest: Option<ElementTable>,
    received: u64,
    changed_gen: u64,
    replaced_gen: u64,
}

/// The newest table from the client, with bounded waits for a table that
/// matches a frame.
pub struct ElementStore {
    inner: Mutex<StoreInner>,
    changed: Condvar,
}

impl Default for ElementStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ElementStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(StoreInner {
                latest: None,
                received: 0,
                changed_gen: 0,
                replaced_gen: 0,
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, StoreInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn latest(&self) -> Option<ElementTable> {
        self.lock().latest.clone()
    }

    pub fn received(&self) -> u64 {
        self.lock().received
    }

    pub fn put(&self, table: ElementTable) {
        let mut g = self.lock();
        g.latest = Some(table);
        g.received += 1;
        g.changed_gen += 1;
        g.replaced_gen += 1;
        self.changed.notify_all();
    }

    /// An `ax.elements()` payload: a full table, or `unchanged: true` saying
    /// the table it names still holds for a newer frame.
    pub fn receive(&self, data: &Value) -> Result<(), String> {
        if data.get("unchanged") == Some(&Value::Bool(true)) {
            let mut g = self.lock();
            let seq = data.get("frame_seq").and_then(|v| v.as_i64());
            let frame = data.get("frame").and_then(|v| v.as_array());
            let table = data.get("table").and_then(|v| v.as_str());
            let ok = match (&g.latest, seq, frame, table) {
                (Some(t), Some(seq), Some(frame), Some(table)) => seq >= 0
                    && table == t.table
                    && match frame.as_slice() {
                        [a, b] => {
                            a.as_i64() == Some(i64::from(t.width))
                                && b.as_i64() == Some(i64::from(t.height))
                        }
                        _ => false,
                    },
                _ => false,
            };
            if ok {
                let seq = seq.unwrap_or(0);
                if let Some(t) = g.latest.as_mut()
                    && seq > t.frame_seq
                {
                    t.frame_seq = seq;
                }
                g.received += 1;
                g.changed_gen += 1;
                self.changed.notify_all();
            }
            return Ok(());
        }
        let table = parse_table(data)?;
        self.put(table);
        Ok(())
    }

    pub fn clear(&self) {
        let mut g = self.lock();
        g.latest = None;
    }

    pub fn for_frame(&self, width: i32, height: i32) -> Option<ElementTable> {
        let g = self.lock();
        g.latest
            .as_ref()
            .filter(|t| t.fits(width, height))
            .cloned()
    }

    /// Wait (bounded) for a table newer than `previous`, counting only real
    /// replacements (an `unchanged` update does not count).
    pub fn next_table_timeout(
        &self,
        previous: Option<&ElementTable>,
        timeout: Duration,
        ) -> Option<ElementTable> {
        let base = {
            let g = self.lock();
            if previous.is_some() && g.latest.as_ref() != previous {
                return g.latest.clone();
            }
            if previous.is_none() && g.latest.is_some() {
                return g.latest.clone();
            }
            g.replaced_gen
        };
        let deadline = Instant::now() + timeout;
        let mut g = self.lock();
        loop {
            if let Some(latest) = &g.latest {
                let same = previous.is_some_and(|p| p == latest);
                if !same && g.replaced_gen > base {
                    return Some(latest.clone());
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (ng, _) = self
                .changed
                .wait_timeout(g, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
    }

    /// The newest table for this frame size, waiting (bounded) for one read
    /// at or after frame `seq` when the newest is older.
    pub fn wait_for(
        &self,
        seq: i64,
        width: i32,
        height: i32,
        timeout: Duration,
        ) -> Option<ElementTable> {
        let deadline = Instant::now() + timeout;
        let mut g = self.lock();
        loop {
            if let Some(t) = &g.latest
                && t.frame_seq >= seq
            {
                break;
            }
            if g.received == 0 {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (ng, _) = self
                .changed
                .wait_timeout(g, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
        g.latest
            .as_ref()
            .filter(|t| t.fits(width, height))
            .cloned()
    }
}

/// Helper: convert a JSON element dict to a typed [`Element`] (for tests /
/// host adapters). The numeric table id is not part of the dict.
pub fn element_from_value(v: &Value) -> Option<Element> {
    let o = v.as_object()?;
    let s = |k: &str| o.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
    Some(Element {
        role: s("role")?,
        x: int32(o.get("x")?)?,
        y: int32(o.get("y")?)?,
        w: int32(o.get("w")?)?,
        h: int32(o.get("h")?)?,
        title: s("title"),
        label: s("label"),
        placeholder: s("placeholder"),
        identifier: s("id"),
        value: s("value"),
        help: s("help"),
        ancestor: s("ancestor"),
        dialog: s("dialog"),
        enabled: if o.get("enabled") == Some(&Value::Bool(false)) {
            Some(false)
        } else {
            None
        },
        layer: s("layer"),
    })
}

/// Helpers re-exported for callers that used the earlier stub API.
pub fn element_name_of(el: &Value) -> String {
    element_name(el)
}

pub fn element_role_of(el: &Value) -> String {
    element_role(el)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clean_text_drops_format_chars() {
        let v = json!("Se\u{200b}nd");
        assert_eq!(clean_text(&v).as_deref(), Some("Send"));
    }

    #[test]
    fn parse_table_filters_and_caps() {
        let data = json!({
            "table": "t1",
            "frame_seq": 3,
            "frame": [1000, 500],
            "elements": [
                {"n": 1, "role": "AXButton", "x": 10, "y": 20, "w": 30, "h": 10, "title": "Save"},
                {"n": 2, "role": "AXButton", "x": 2000, "y": 20, "w": 10, "h": 10, "title": "Offscreen"},
                {"n": 3, "role": "AXCheckBox", "x": 0, "y": 0, "w": 10, "h": 10, "title": "On", "enabled": false, "layer": "dialog"}
            ]
        });
        let t = parse_table(&data).unwrap();
        assert_eq!(t.len(), 2);
        assert!(t.get(1).is_some());
        assert!(t.get(2).is_none());
        let on = t.get(3).unwrap();
        assert!(on.is_disabled());
        assert_eq!(on.layer.as_deref(), Some("dialog"));
        let lines = t.lines("pixels", 10);
        assert_eq!(lines[0], "#1 button \"Save\" @25,25");
        assert!(lines[1].contains("(disabled)"));
    }

    #[test]
    fn parse_table_rejects_bad_payloads() {
        let bad = json!({"table": "", "frame_seq": 0, "frame": [1,1], "elements": []});
        assert!(parse_table(&bad).is_err());
        let bad = json!({"table": "t", "frame_seq": -1, "frame": [1,1], "elements": []});
        assert!(parse_table(&bad).is_err());
        let bad = json!({"table": "t", "frame_seq": 0, "frame": [0,1], "elements": []});
        assert!(parse_table(&bad).is_err());
        let dup = json!({"table": "t", "frame_seq": 0, "frame": [100,100], "elements": [
            {"n": 1, "role": "AXButton", "x": 1, "y": 1, "w": 5, "h": 5},
            {"n": 1, "role": "AXButton", "x": 2, "y": 2, "w": 5, "h": 5}
        ]});
        assert!(parse_table(&dup).is_err());
    }

    #[test]
    fn store_handles_unchanged_entries() {
        let store = ElementStore::new();
        let data = json!({
            "table": "t1", "frame_seq": 1, "frame": [100, 100],
            "elements": [{"n": 1, "role": "AXButton", "x": 10, "y": 10, "w": 10, "h": 10, "title": "OK"}]
        });
        store.receive(&data).unwrap();
        assert_eq!(store.latest().unwrap().frame_seq, 1);
        let unchanged = json!({"unchanged": true, "table": "t1", "frame_seq": 5, "frame": [100, 100]});
        store.receive(&unchanged).unwrap();
        assert_eq!(store.latest().unwrap().frame_seq, 5);
        assert_eq!(store.received(), 2);
        assert!(store.for_frame(100, 100).is_some());
        assert!(store.for_frame(200, 100).is_none());
    }

    #[test]
    fn state_text_formats_names_and_values() {
        let data = json!({
            "table": "t1", "frame_seq": 0, "frame": [100, 100],
            "elements": [
                {"n": 1, "role": "AXTextField", "x": 1, "y": 1, "w": 10, "h": 10, "title": "Name", "value": "Jev"},
                {"n": 2, "role": "AXButton", "x": 1, "y": 1, "w": 10, "h": 10, "title": "Go"}
            ]
        });
        let t = parse_table(&data).unwrap();
        assert_eq!(t.state_text(40), "textfield \"Name\" = \"Jev\"; button \"Go\"");
    }
}

pub fn element_name(el: &Value) -> String {
    for k in NAME_KEYS {
        if let Some(v) = el_str(el, k) {
            let t = v.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    String::new()
}

pub fn element_role(el: &Value) -> String {
    let r = el_str(el, "role").unwrap_or("");
    let short = r.strip_prefix("AX").unwrap_or(r).to_lowercase();
    if short.is_empty() {
        "element".into()
    } else {
        short
    }
}

pub fn quote(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

pub const NAME_KEYS: &[&str] = &["title", "label", "placeholder", "help", "id"];

pub(crate) fn el_str<'a>(el: &'a Value, key: &str) -> Option<&'a str> {
    el.get(key).and_then(|v| v.as_str())
}

//! Command grammar, incremental streaming parser and validation.
//!
//! Ported from `freefall/commands.py`. One command per line; a line is
//! executed as soon as its newline arrives. Coordinates are pixels in the
//! attached screenshot (or a 0-1000 grid when `space == NORM1000`).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::types::Command;
use crate::ui::elements::ElementTable;
use crate::ui::elements::el_str;

/// All command verbs.
pub const VERBS: &[&str] = &[
    "move", "click", "double", "drag", "scroll", "type", "press", "hold", "release", "wait",
    "inspect", "say", "done", "task", "note", "point", "focus", "open", "ink", "copy",
];

/// Verb aliases (e.g. `doubleclick` → `double`).
pub const VERB_ALIASES: &[(&str, &str)] = &[
    ("doubleclick", "double"),
    ("double_click", "double"),
    ("dblclick", "double"),
    ("rightclick", "click"),
    ("right_click", "click"),
    ("mouse_move", "move"),
    ("hover", "move"),
    ("key", "press"),
    ("hotkey", "press"),
    ("keypress", "press"),
    ("sleep", "wait"),
    ("finish", "done"),
    ("write", "type"),
];

/// Verbs that mutate the outside world (including element commands).
pub const MUTATING: &[&str] = &[
    "click", "double", "drag", "type", "press", "hold", "scroll", "open", "copy", "el_press",
    "el_type", "el_focus",
];

/// Maximum strokes (drag / hold mouse) per turn.
pub const MAX_STROKES_PER_TURN: usize = 6;
/// Maximum move points per stroke.
pub const MAX_STROKE_POINTS: usize = 40;
/// Maximum wait in milliseconds.
pub const MAX_WAIT_MS: i64 = 10_000;
/// Minimum copy size (px).
pub const MIN_COPY_PX: i32 = 8;
/// Maximum characters in `type`.
pub const MAX_TYPE_CHARS: usize = 2_000;
/// Maximum characters in a `point` label.
pub const MAX_POINT_CHARS: usize = 200;
/// Maximum characters in `open`.
pub const MAX_OPEN_CHARS: usize = 200;
/// Maximum characters in a label.
pub const MAX_LABEL_CHARS: usize = 120;

/// Coordinate space: screenshot pixels.
pub const COORDINATE_SPACE_AUTO: &str = "auto";
pub const COORDINATE_SPACE_PIXELS: &str = "pixels";
pub const COORDINATE_SPACE_NORM1000: &str = "norm1000";
pub const COORDINATE_SPACES: &[&str] = &[COORDINATE_SPACE_PIXELS, COORDINATE_SPACE_NORM1000];
pub const GRID: i32 = 1000;

/// Verbs that take one quoted string (`type`, `say`, `done`, `note`, `point`, `open`).
const STRING_VERBS: &[&str] = &["type", "say", "done", "note", "point", "open"];

/// Internal verbs for element commands (wire lines `press #N`, `type #N "..."`,
/// `focus #N`, `point #N`).
pub const ELEMENT_VERBS: &[&str] = &["el_press", "el_type", "el_focus"];
pub const ELEMENT_REF_VERBS: &[&str] = &["el_press", "el_type", "el_focus", "el_point"];
pub const MAX_ELEMENT_ID: i64 = 100_000;

/// Verbs that move/point the pointer (used by grounders and coordinate checks).
pub const POINTER: &[&str] = &["move", "click", "double", "drag", "scroll", "inspect"];
/// Verbs with screenshot coordinates.
pub const COORD_VERBS: &[&str] = &[
    "move",
    "click",
    "double",
    "drag",
    "scroll",
    "inspect",
    "point",
    "highlight",
    "copy",
];

/// Element name keys in priority order.
pub use crate::ui::elements::NAME_KEYS;

/// The element's visible name: title, label, placeholder, help (tooltip),
/// then id.
pub use crate::ui::elements::element_name;

/// `AXButton` → `button`, `AXTextField` → `textfield`.
pub use crate::ui::elements::element_role;

/// `button "Send"`; an unnamed element by its nearest named ancestor.
pub fn element_describe(el: &Value) -> String {
    let name = element_name(el);
    if !name.is_empty() {
        let short: String = name.chars().take(80).collect();
        return format!("{} {}", element_role(el), quote(&short));
    }
    if let Some(a) = el_str(el, "ancestor") {
        let t = a.trim();
        if !t.is_empty() {
            let short: String = t.chars().take(80).collect();
            return format!("{} in {}", element_role(el), quote(&short));
        }
    }
    element_role(el)
}

/// True when the element has a non-empty direct name (title, label,
/// placeholder, help or id), without allocating.
pub fn element_named(el: &Value) -> bool {
    NAME_KEYS
        .iter()
        .any(|k| el_str(el, k).is_some_and(|s| !s.trim().is_empty()))
}

/// Every name the element goes by, for the safety gate's name floor.
pub fn element_names(el: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(NAME_KEYS.len() + 1);
    for k in NAME_KEYS {
        if let Some(s) = el_str(el, k) {
            let t = s.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
    }
    if out.is_empty()
        && let Some(a) = el_str(el, "ancestor")
    {
        let t = a.trim();
        if !t.is_empty() {
            out.push(t.to_string());
        }
    }
    out
}

/// True when the element has at least one name (falling back to the ancestor
/// name) and `pred` holds for every name; allocates nothing.
pub fn element_names_all(el: &Value, mut pred: impl FnMut(&str) -> bool) -> bool {
    let mut any = false;
    for k in NAME_KEYS {
        if let Some(s) = el_str(el, k) {
            let t = s.trim();
            if !t.is_empty() {
                any = true;
                if !pred(t) {
                    return false;
                }
            }
        }
    }
    if any {
        return true;
    }
    match el_str(el, "ancestor").map(str::trim) {
        Some(t) if !t.is_empty() => pred(t),
        _ => false,
    }
}

/// The title and text of the dialog, sheet or alert the element sits in.
pub fn element_dialog(el: &Value) -> String {
    el_str(el, "dialog").unwrap_or("").trim().to_string()
}

/// The accessibility element attached to an element command.
pub fn command_element(cmd: &Command) -> Option<&Value> {
    if ELEMENT_REF_VERBS.contains(&cmd.verb.as_str()) {
        cmd.args.get("element")
    } else {
        None
    }
}

/// What an element id stands for: `button "Send"`, or "" for other commands.
pub fn element_text(cmd: &Command) -> String {
    command_element(cmd)
        .map(element_describe)
        .unwrap_or_default()
}

/// The line plus what an element id stands for: `press #12 (button "Send")`.
pub fn describe_command(cmd: &Command) -> String {
    let what = element_text(cmd);
    if what.is_empty() {
        cmd.raw.clone()
    } else {
        format!("{} ({what})", cmd.raw)
    }
}

/// Parsed-line result: command, rejected line with a reason, or prose.
#[derive(Debug, Clone)]
pub enum Parsed {
    Command(Command),
    Rejected(Rejected),
}

/// A line that looked like a command but was invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub raw: String,
    pub reason: String,
    pub index: i32,
}

// ------------------------------------------------------------------ keys

/// Canonical key names (macOS virtual key codes are kept for the host).
pub const KEY_CODES: &[(&str, i64)] = &[
    ("a", 0),
    ("s", 1),
    ("d", 2),
    ("f", 3),
    ("h", 4),
    ("g", 5),
    ("z", 6),
    ("x", 7),
    ("c", 8),
    ("v", 9),
    ("b", 11),
    ("q", 12),
    ("w", 13),
    ("e", 14),
    ("r", 15),
    ("y", 16),
    ("t", 17),
    ("o", 31),
    ("u", 32),
    ("i", 34),
    ("p", 35),
    ("l", 37),
    ("j", 38),
    ("k", 40),
    ("n", 45),
    ("m", 46),
    ("1", 18),
    ("2", 19),
    ("3", 20),
    ("4", 21),
    ("6", 22),
    ("5", 23),
    ("9", 25),
    ("7", 26),
    ("8", 28),
    ("0", 29),
    ("=", 24),
    ("+", 24),
    ("-", 27),
    ("]", 30),
    ("[", 33),
    ("'", 39),
    (";", 41),
    ("\\", 42),
    (",", 43),
    ("/", 44),
    (".", 47),
    ("`", 50),
    ("return", 36),
    ("tab", 48),
    ("space", 49),
    ("delete", 51),
    ("escape", 53),
    ("forwarddelete", 117),
    ("home", 115),
    ("end", 119),
    ("pageup", 116),
    ("pagedown", 121),
    ("left", 123),
    ("right", 124),
    ("down", 125),
    ("up", 126),
    ("help", 114),
    ("capslock", 57),
    ("f1", 122),
    ("f2", 120),
    ("f3", 99),
    ("f4", 118),
    ("f5", 96),
    ("f6", 97),
    ("f7", 98),
    ("f8", 100),
    ("f9", 101),
    ("f10", 109),
    ("f11", 103),
    ("f12", 111),
    ("volumeup", 72),
    ("volumedown", 73),
    ("mute", 74),
    ("cmd", 55),
    ("shift", 56),
    ("option", 58),
    ("control", 59),
    ("fn", 63),
    ("rightcmd", 54),
    ("rightshift", 60),
    ("rightoption", 61),
    ("rightcontrol", 62),
];

/// Key aliases.
pub const KEY_ALIASES: &[(&str, &str)] = &[
    ("command", "cmd"),
    ("meta", "cmd"),
    ("super", "cmd"),
    ("win", "cmd"),
    ("⌘", "cmd"),
    ("rightwin", "rightcmd"),
    ("rightalt", "rightoption"),
    ("rightctrl", "rightcontrol"),
    ("alt", "option"),
    ("opt", "option"),
    ("⌥", "option"),
    ("ctrl", "control"),
    ("ctl", "control"),
    ("⌃", "control"),
    ("⇧", "shift"),
    ("enter", "return"),
    ("ret", "return"),
    ("↩", "return"),
    ("esc", "escape"),
    ("backspace", "delete"),
    ("bksp", "delete"),
    ("del", "forwarddelete"),
    ("pgup", "pageup"),
    ("pgdn", "pagedown"),
    ("page_up", "pageup"),
    ("page_down", "pagedown"),
    ("arrowleft", "left"),
    ("arrowright", "right"),
    ("arrowup", "up"),
    ("arrowdown", "down"),
    ("spacebar", "space"),
    ("minus", "-"),
    ("equal", "="),
    ("equals", "="),
    ("comma", ","),
    ("period", "."),
    ("slash", "/"),
    ("backslash", "\\"),
    ("semicolon", ";"),
    ("quote", "'"),
    ("backtick", "`"),
    ("grave", "`"),
    ("plus", "+"),
];

/// Modifier key names.
pub const MODIFIERS: &[&str] = &[
    "shift",
    "control",
    "option",
    "cmd",
    "fn",
    "rightshift",
    "rightcontrol",
    "rightoption",
    "rightcmd",
];

/// Return the canonical key name, or `None` when unknown.
pub fn normalize_key(name: &str) -> Option<String> {
    let k = name.trim().to_lowercase();
    if k.is_empty() {
        return None;
    }
    if KEY_CODES.iter().any(|(n, _)| *n == k) {
        return Some(k);
    }
    if cfg!(target_os = "windows") && k == "delete" {
        return Some("forwarddelete".into());
    }
    let alias = KEY_ALIASES
        .iter()
        .find(|(a, _)| *a == k)
        .map(|(_, c)| *c)
        .unwrap_or(k.as_str());
    if KEY_CODES.iter().any(|(n, _)| *n == alias) {
        Some(alias.to_string())
    } else {
        None
    }
}

/// `"cmd+shift+t"` → `["cmd", "shift", "t"]`; `None` if any key is unknown.
pub fn parse_combo(combo: &str) -> Option<Vec<String>> {
    let text = combo.trim();
    if text == "+" {
        return None;
    }
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut parts: Vec<&str> = compact.split('+').collect();
    // "cmd++" means cmd and "+"; treat the empty trailing part as "+".
    if parts.last() == Some(&"") && text.ends_with("++") && parts.len() >= 2 {
        parts.truncate(parts.len() - 2);
        parts.push("+");
    }
    let mut keys = Vec::with_capacity(parts.len());
    for p in parts {
        if p.is_empty() {
            return None;
        }
        keys.push(normalize_key(p)?);
    }
    if keys.is_empty() { None } else { Some(keys) }
}

// ------------------------------------------------------------------ helpers

static PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-*•>]+\s*|\d+[.)]\s+|`+)?").expect("PREFIX"));
static CALL_SYNTAX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z_]+)\((.*)\)\s*;?$").expect("CALL_SYNTAX"));
static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?\d+(?:\.\d+)?$").expect("NUM"));
static NUM_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-?\d+(?:\.\d+)?").expect("NUM_PREFIX"));
static VERB_HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z_]+)\b(.*)$").expect("VERB_HEAD"));
static CLICK_COUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^x([1-3])$").expect("CLICK_COUNT"));
static ELEMENT_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#(\d{1,6})\b(.*)$").expect("ELEMENT_REF"));
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]{1,18}$").expect("DIGITS"));
static POINT_XY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(-?\d+(?:\.\d+)?)[\s,]+(-?\d+(?:\.\d+)?)(.*)$").expect("POINT_XY")
});
static SEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s,]+").expect("SEP"));

/// Replace smart quotes with ASCII quotes.
fn de_smart(line: &str) -> String {
    line.chars()
        .map(|c| match c {
            '“' | '”' | '„' => '"',
            '‘' | '’' => '\'',
            _ => c,
        })
        .collect()
}

/// Strip bullets, numbering, code ticks and call syntax: ``- `click(10, 20)` `` → `click 10 20`.
pub fn clean(line: &str) -> String {
    let s = de_smart(line).trim().to_string();
    let s = PREFIX.replace(&s, "").into_owned();
    let s = s.trim_matches('`').trim().to_string();
    if let Some(caps) = CALL_SYNTAX.captures(&s) {
        return format!("{} {}", &caps[1], &caps[2]);
    }
    s
}

/// True when `s` is wrapped in matching `"` or `'` quotes.
fn is_quoted(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(q @ ('"' | '\'')) => chars.next_back() == Some(q),
        _ => false,
    }
}

/// Remove surrounding quotes and process backslash escapes.
pub fn unquote(text: &str) -> String {
    let s = text.trim();
    if !is_quoted(s) {
        return s.to_string();
    }
    let Some(q) = s.chars().next() else {
        return s.to_string();
    };
    let inner = &s[q.len_utf8()..s.len() - q.len_utf8()];
    let mut out = String::with_capacity(inner.len());
    let mut it = inner.chars().peekable();
    while let Some(ch) = it.next() {
        if ch == '\\'
            && let Some(&nxt) = it.peek()
        {
            it.next();
            match nxt {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                '\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

/// True when `text` opens a quote that never closes (a cut-off line).
pub fn unterminated_quote(text: &str) -> bool {
    let s = text.trim();
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first != '"' && first != '\'' {
        return false;
    }
    let mut escaped = false;
    for c in chars {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == first {
            return false;
        }
    }
    true
}

/// Rounded f64 -> i32 after clamping into range (numbers outside i32 saturate).
fn round_clamped_i32(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    // Range verified by clamp before the cast.
    v.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

/// Truncating f64 -> i32 after clamping into range.
fn trunc_clamped_i32(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    // Range verified by clamp before the cast.
    v.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

/// Parse `n` leading numeric tokens; rounded to integers.
fn nums(tokens: &[&str], n: usize) -> Option<Vec<i32>> {
    if tokens.len() < n {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for t in &tokens[..n] {
        if !NUM.is_match(t) {
            return None;
        }
        let v: f64 = t.parse().ok()?;
        if !(-(2f64.powi(31))..=2f64.powi(31) - 1.0).contains(&v) {
            return None;
        }
        out.push(round_clamped_i32(v));
    }
    Some(out)
}

/// An optional quoted label after `point X Y`: `Ok("")` when absent.
fn label(tail: &str) -> Option<String> {
    let mut tail = tail.trim();
    if let Some(rest) = tail.strip_prefix(':') {
        tail = rest.trim();
    }
    if tail.is_empty() {
        return Some(String::new());
    }
    if !is_quoted(tail) {
        return None;
    }
    let raw = unquote(tail);
    let mut text = String::with_capacity(raw.len());
    let mut chars = 0usize;
    for word in raw.split_whitespace() {
        if !text.is_empty() {
            text.push(' ');
            chars += 1;
        }
        chars += word.chars().count();
        if chars > MAX_LABEL_CHARS || word.chars().any(char::is_control) {
            return None;
        }
        text.push_str(word);
    }
    Some(text)
}

fn in_bounds(x: i32, y: i32, width: Option<i32>, height: Option<i32>) -> bool {
    match (width, height) {
        (Some(w), Some(h)) => x >= 0 && y >= 0 && x < w && y < h,
        _ => x >= 0 && y >= 0,
    }
}

fn is_prose_like(verb_word: &str, rest: &str) -> bool {
    // A capitalised prose sentence like "Move the mouse to..." has no numbers;
    // treat verb lines that clearly aren't commands as prose, not errors.
    let first = verb_word
        .chars()
        .next()
        .map(|c| c.is_uppercase())
        .unwrap_or(false);
    first
        && !rest
            .chars()
            .next()
            .map(|c| c.is_ascii_digit() || c == '-' || c == '#')
            .unwrap_or(false)
}

// ------------------------------------------------------------------ parse_line

/// Parse one line. Returns `None` for blank lines and prose.
///
/// Without an element table, element lines (`press #N`, `type #N "..."`) are
/// rejected so the model falls back to coordinates.
pub fn parse_line(
    line: &str,
    index: i32,
    width: Option<i32>,
    height: Option<i32>,
) -> Option<Parsed> {
    parse_line_with_elements(line, index, width, height, None)
}

/// Parse one line with the accessibility table the model was shown this turn.
pub fn parse_line_with_elements(
    line: &str,
    index: i32,
    width: Option<i32>,
    height: Option<i32>,
    elements: Option<&ElementTable>,
) -> Option<Parsed> {
    let s = clean(line);
    if s.is_empty() || s.starts_with('#') || s.starts_with("//") {
        return None;
    }
    let caps = VERB_HEAD.captures(&s)?;
    let verb_word = caps.get(1)?.as_str();
    let rest = caps.get(2)?.as_str().trim();
    let verb_raw = verb_word.to_lowercase();
    let verb = VERB_ALIASES
        .iter()
        .find(|(k, _)| *k == verb_raw)
        .map(|(_, v)| *v)
        .unwrap_or(verb_raw.as_str());
    if !VERBS.contains(&verb) {
        return None;
    }

    let bad = |reason: String| -> Option<Parsed> {
        Some(Parsed::Rejected(Rejected {
            raw: s.clone(),
            reason,
            index,
        }))
    };
    let command = |verb: &str, args: Value| -> Option<Parsed> {
        Some(Parsed::Command(Command {
            verb: verb.to_string(),
            args,
            raw: s.clone(),
            index,
            as_written: s.clone(),
        }))
    };

    // Element reference lines: press #N, click #N, type #N "text", point #N, focus #N.
    if verb == "focus"
        || (matches!(verb, "press" | "click" | "type" | "point") && rest.starts_with('#'))
    {
        let Some(ec) = ELEMENT_REF.captures(rest) else {
            if verb_word
                .chars()
                .next()
                .map(|c| c.is_uppercase())
                .unwrap_or(false)
            {
                return None;
            }
            return bad(format!("{verb} needs #N (an element id from the table)"));
        };
        let id: i64 = ec[1].parse().ok()?;
        let tail = ec[2].trim();
        if !(1..=MAX_ELEMENT_ID).contains(&id) {
            return bad(format!("no element #{id} in the table"));
        }
        let mut text: Option<String> = None;
        let mut point_label: Option<String> = None;
        let kind: &str;
        if verb == "point" {
            let Some(lbl) = label(tail) else {
                return bad("point #N takes an optional quoted label: point #N \"label\"".into());
            };
            point_label = Some(lbl);
            kind = "el_point";
        } else if matches!(verb, "press" | "click") {
            if matches!(verb_raw.as_str(), "rightclick" | "right_click") || !tail.is_empty() {
                return bad(
                    "press #N takes no options; use coordinates for right or multiple clicks"
                        .into(),
                );
            }
            kind = "el_press";
        } else if verb == "focus" {
            if !tail.is_empty() {
                return bad("focus #N takes no options".into());
            }
            kind = "el_focus";
        } else {
            let mut body = tail;
            if let Some(stripped) = body.strip_prefix(':') {
                body = stripped.trim();
            }
            let quoted = is_quoted(body);
            if !quoted {
                return bad("type #N needs quoted text: type #N \"text\"".into());
            }
            if unterminated_quote(body) {
                return bad("unterminated quoted string".into());
            }
            let t = unquote(body);
            if t.is_empty() {
                return bad("type needs text".into());
            }
            if t.chars().count() > MAX_TYPE_CHARS {
                return bad(format!("type text longer than {MAX_TYPE_CHARS} chars"));
            }
            text = Some(t);
            kind = "el_type";
        }
        let Some(table) = elements else {
            return bad("no element table this turn; use coordinates".into());
        };
        let Some(el) = table.get(id) else {
            return bad(format!("no element #{id} in the table"));
        };
        if !matches!(kind, "el_focus" | "el_point") && el.is_disabled() {
            return bad(format!("element #{id} is disabled"));
        }
        let mut args = json!({
            "el": id,
            "element": el.to_value(),
            "table": table.table,
        });
        let line = match kind {
            "el_point" => {
                let explicit = point_label.unwrap_or_default();
                let label_text = if explicit.is_empty() {
                    el.name().chars().take(MAX_LABEL_CHARS).collect::<String>()
                } else {
                    explicit.clone()
                };
                args["label"] = json!(label_text);
                if explicit.is_empty() {
                    format!("point #{id}")
                } else {
                    format!("point #{id} {}", quote(&explicit))
                }
            }
            "el_type" => {
                let t = text.unwrap_or_default();
                args["text"] = json!(t);
                format!("type #{id} {}", quote(&t))
            }
            "el_focus" => format!("focus #{id}"),
            _ => format!("press #{id}"),
        };
        return Some(Parsed::Command(Command {
            verb: kind.to_string(),
            args,
            raw: line,
            index,
            as_written: s.clone(),
        }));
    }

    if verb == "point" && NUM_PREFIX.is_match(rest) {
        // Guide mode: show a place (the pointer overlay flies there with a label).
        let Some(caps) = POINT_XY.captures(rest) else {
            return bad("point needs X Y: point X Y \"label\"".into());
        };
        let (Some(x), Some(y)) = (caps[1].parse::<f64>().ok(), caps[2].parse::<f64>().ok()) else {
            return bad("point needs X Y: point X Y \"label\"".into());
        };
        let (x, y) = (round_clamped_i32(x), round_clamped_i32(y));
        if !in_bounds(x, y, width, height) {
            return bad(format!("point {x},{y} outside screenshot"));
        }
        let Some(lbl) = label(caps.get(3).map(|m| m.as_str()).unwrap_or("")) else {
            return bad("point X Y takes an optional quoted label: point X Y \"label\"".into());
        };
        return command("point", json!({"x": x, "y": y, "label": lbl}));
    }

    if STRING_VERBS.contains(&verb) {
        let quoted = is_quoted(rest);
        if !quoted && is_prose_like(verb_word, rest) {
            return None;
        }
        let mut body = rest;
        if let Some(stripped) = body.strip_prefix(':') {
            body = stripped.trim();
        }
        if unterminated_quote(body) {
            return bad("unterminated quoted string".into());
        }
        let text = unquote(body);
        if verb == "type" && text.is_empty() {
            return bad("type needs text".into());
        }
        if verb == "type" && text.chars().count() > MAX_TYPE_CHARS {
            return bad(format!("type text longer than {MAX_TYPE_CHARS} chars"));
        }
        if verb == "point"
            && (text.trim().is_empty()
                || text.chars().count() > MAX_POINT_CHARS
                || text.chars().any(|c| c.is_control()))
        {
            return bad(format!(
                "point needs one short instruction (1-{MAX_POINT_CHARS} printable chars)"
            ));
        }
        if verb == "open"
            && (text.trim().is_empty()
                || text.chars().count() > MAX_OPEN_CHARS
                || text.chars().any(|c| c.is_control()))
        {
            return bad(format!(
                "open needs an app, folder or link (1-{MAX_OPEN_CHARS} printable chars)"
            ));
        }
        return command(verb, json!({"text": text}));
    }

    let tokens: Vec<&str> = SEP.split(rest).filter(|t| !t.is_empty()).collect();

    match verb {
        "move" | "double" => {
            let Some(xy) = nums(&tokens, 2) else {
                return if tokens
                    .first()
                    .map(|t| NUM_PREFIX.is_match(t))
                    .unwrap_or(false)
                {
                    bad(format!("{verb} needs X Y"))
                } else {
                    None
                };
            };
            if !in_bounds(xy[0], xy[1], width, height) {
                return bad(format!("point {},{} outside screenshot", xy[0], xy[1]));
            }
            command(verb, json!({"x": xy[0], "y": xy[1]}))
        }
        "click" => {
            let Some(xy) = nums(&tokens, 2) else {
                return if tokens
                    .first()
                    .map(|t| NUM_PREFIX.is_match(t))
                    .unwrap_or(false)
                {
                    bad("click needs X Y".into())
                } else {
                    None
                };
            };
            if !in_bounds(xy[0], xy[1], width, height) {
                return bad(format!("point {},{} outside screenshot", xy[0], xy[1]));
            }
            let mut button = if matches!(verb_raw.as_str(), "rightclick" | "right_click") {
                "right"
            } else {
                "left"
            };
            let mut count = 1i64;
            for t in &tokens[2..] {
                let tl = t.to_lowercase();
                if matches!(tl.as_str(), "left" | "right" | "middle") {
                    button = match tl.as_str() {
                        "right" => "right",
                        "middle" => "middle",
                        _ => "left",
                    };
                } else if let Some(c) = CLICK_COUNT.captures(&tl) {
                    count = c[1].parse().unwrap_or(1);
                } else {
                    return bad(format!("unknown click option {t:?}"));
                }
            }
            command(
                "click",
                json!({"x": xy[0], "y": xy[1], "button": button, "count": count}),
            )
        }
        "drag" => {
            let Some(v) = nums(&tokens, 4) else {
                return bad("drag needs X1 Y1 X2 Y2".into());
            };
            if !in_bounds(v[0], v[1], width, height) || !in_bounds(v[2], v[3], width, height) {
                return bad("drag point outside screenshot".into());
            }
            command(
                "drag",
                json!({"x1": v[0], "y1": v[1], "x2": v[2], "y2": v[3]}),
            )
        }
        "scroll" => {
            let Some(v) = nums(&tokens, 4) else {
                return bad("scroll needs X Y DX DY".into());
            };
            if !in_bounds(v[0], v[1], width, height) {
                return bad("scroll point outside screenshot".into());
            }
            command(
                "scroll",
                json!({"x": v[0], "y": v[1], "dx": v[2], "dy": v[3]}),
            )
        }
        "inspect" => {
            let Some(v) = nums(&tokens, 4) else {
                return bad("inspect needs X Y W H".into());
            };
            if v[2] <= 0 || v[3] <= 0 {
                return bad("inspect needs positive W H".into());
            }
            command(
                "inspect",
                json!({"x": v[0], "y": v[1], "w": v[2], "h": v[3]}),
            )
        }
        "copy" => {
            let Some(v) = nums(&tokens, 4) else {
                return bad("copy needs X Y W H".into());
            };
            if v[2] < MIN_COPY_PX || v[3] < MIN_COPY_PX {
                return bad(format!("copy needs W and H of at least {MIN_COPY_PX}"));
            }
            if !in_bounds(v[0], v[1], width, height) {
                return bad("copy region starts outside screenshot".into());
            }
            command("copy", json!({"x": v[0], "y": v[1], "w": v[2], "h": v[3]}))
        }
        "press" => {
            if tokens.is_empty() {
                return bad("press needs KEY[+KEY]".into());
            }
            let combo = if rest.contains('+') {
                parse_combo(&rest.replace(' ', ""))
            } else {
                parse_combo(tokens[0])
            };
            let Some(keys) = combo else {
                return bad(format!("unknown key in {rest:?}"));
            };
            command("press", json!({"keys": keys}))
        }
        "hold" | "release" => {
            if tokens.is_empty() {
                return bad(format!("{verb} needs KEY"));
            }
            if tokens[0].eq_ignore_ascii_case("mouse") {
                let button = tokens
                    .get(1)
                    .map(|b| b.to_lowercase())
                    .unwrap_or_else(|| "left".to_string());
                if !matches!(button.as_str(), "left" | "right" | "middle") {
                    return bad(format!("unknown mouse button {:?}", tokens.get(1)));
                }
                return command(
                    verb,
                    json!({"key": "mouse", "button": button, "modifier": false}),
                );
            }
            match normalize_key(tokens[0]) {
                Some(key) => {
                    let modifier = MODIFIERS.contains(&key.as_str());
                    command(verb, json!({"key": key, "modifier": modifier}))
                }
                None if verb == "release" && tokens[0].eq_ignore_ascii_case("all") => {
                    command("release", json!({"key": "all"}))
                }
                None => bad(format!("unknown key {:?}", tokens[0])),
            }
        }
        "wait" => {
            let Some(v) = nums(&tokens, 1) else {
                return bad("wait needs MS".into());
            };
            let Some(&ms) = v.first() else {
                return bad("wait needs MS".into());
            };
            if !(0..=MAX_WAIT_MS).contains(&i64::from(ms)) {
                return bad(format!("wait must be 0-{MAX_WAIT_MS} ms"));
            }
            command("wait", json!({"ms": ms}))
        }
        "task" => {
            let (sub, tail) = match rest.split_once(' ') {
                Some((a, b)) => (a.to_lowercase(), b),
                None => (rest.to_lowercase(), ""),
            };
            match sub.as_str() {
                "add" => {
                    if unterminated_quote(tail) {
                        return bad("unterminated quoted string".into());
                    }
                    let text = unquote(tail);
                    if text.is_empty() {
                        return bad("task add needs text".into());
                    }
                    command("task", json!({"op": "add", "text": text}))
                }
                "activate" | "done" => {
                    let tid = tail.trim().trim_matches('"');
                    if !DIGITS.is_match(tid) {
                        return bad(format!("task {sub} needs a numeric ID"));
                    }
                    let id: i64 = tid.parse().ok()?;
                    command("task", json!({"op": sub, "id": id}))
                }
                _ => bad("task needs add|activate|done".into()),
            }
        }
        _ => None,
    }
}

/// Canonical line for a parsed command.
pub fn format_command(cmd: &Command) -> String {
    let a = &cmd.args;
    let i = |k: &str| a.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
    let text = |k: &str| a.get(k).and_then(|v| v.as_str()).unwrap_or("");
    match cmd.verb.as_str() {
        "move" | "double" => format!("{} {} {}", cmd.verb, i("x"), i("y")),
        "click" => {
            let button = a.get("button").and_then(|v| v.as_str()).unwrap_or("left");
            let count = i("count").max(1);
            let tail = if count > 1 {
                format!(" {button} x{count}")
            } else {
                format!(" {button}")
            };
            format!("click {} {}{tail}", i("x"), i("y"))
        }
        "drag" => format!("drag {} {} {} {}", i("x1"), i("y1"), i("x2"), i("y2")),
        "scroll" => format!("scroll {} {} {} {}", i("x"), i("y"), i("dx"), i("dy")),
        "inspect" | "copy" => format!("{} {} {} {} {}", cmd.verb, i("x"), i("y"), i("w"), i("h")),
        "point" => {
            if let Some(lbl) = a.get("label").and_then(|v| v.as_str()) {
                if lbl.is_empty() {
                    format!("point {} {}", i("x"), i("y"))
                } else {
                    format!("point {} {} {}", i("x"), i("y"), quote(lbl))
                }
            } else {
                cmd.raw.clone()
            }
        }
        "el_point" => {
            let id = i("el");
            let lbl = text("label");
            if lbl.is_empty() {
                format!("point #{id}")
            } else {
                format!("point #{id} {}", quote(lbl))
            }
        }
        "el_focus" => format!("focus #{}", i("el")),
        "el_press" => format!("press #{}", i("el")),
        "el_type" => format!("type #{} {}", i("el"), quote(text("text"))),
        "type" | "say" | "done" | "note" | "open" => {
            format!("{} {}", cmd.verb, quote(text("text")))
        }
        "press" => {
            if let Some(eid) = a.get("el").and_then(|v| v.as_i64()) {
                format!("press #{eid}")
            } else if let Some(keys) = a.get("keys").and_then(|v| v.as_array()) {
                let joined = keys
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join("+");
                format!("press {joined}")
            } else {
                format!("press {}", text("keys"))
            }
        }
        "hold" | "release" => {
            if text("key") == "mouse" {
                format!("{} mouse {}", cmd.verb, text("button"))
            } else {
                format!("{} {}", cmd.verb, text("key"))
            }
        }
        "wait" => format!("wait {}", i("ms")),
        "task" => match text("op") {
            "add" => format!("task add {}", quote(text("text"))),
            op => format!("task {op} {}", i("id")),
        },
        _ => cmd.raw.clone(),
    }
}

// ------------------------------------------------------------------ coordinates

/// 0-1000 grid → `0..size-1` pixels (same rule as Gemini computer use).
pub fn grid_to_px(value: i32, size: i32) -> i32 {
    let v = value.clamp(0, GRID - 1);
    let scaled = (f64::from(v) / f64::from(GRID)) * f64::from(size);
    trunc_clamped_i32(scaled)
}

/// A width/height on the grid → pixels, at least 1.
pub fn grid_len_to_px(value: i32, size: i32) -> i32 {
    let v = f64::from(value.clamp(0, GRID));
    let scaled = ((v / f64::from(GRID)) * f64::from(size)).round().max(1.0);
    round_clamped_i32(scaled)
}

/// Convert a command written on the 0-1000 grid to frame pixels.
pub fn grid_to_frame(mut cmd: Command, width: i32, height: i32) -> Command {
    fn sat_i32(v: i64) -> i32 {
        i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
    }
    let mut a = cmd.args.clone();
    for (kx, ky) in [("x", "y"), ("x1", "y1"), ("x2", "y2")] {
        if let (Some(x), Some(y)) = (
            a.get(kx).and_then(|v| v.as_i64()),
            a.get(ky).and_then(|v| v.as_i64()),
        ) {
            if let Some(slot) = a.get_mut(kx) {
                *slot = json!(grid_to_px(sat_i32(x), width));
            }
            if let Some(slot) = a.get_mut(ky) {
                *slot = json!(grid_to_px(sat_i32(y), height));
            }
        }
    }
    if matches!(cmd.verb.as_str(), "inspect" | "highlight" | "copy")
        && let (Some(w), Some(h)) = (
            a.get("w").and_then(|v| v.as_i64()),
            a.get("h").and_then(|v| v.as_i64()),
        )
    {
        if let Some(slot) = a.get_mut("w") {
            *slot = json!(grid_len_to_px(sat_i32(w), width));
        }
        if let Some(slot) = a.get_mut("h") {
            *slot = json!(grid_len_to_px(sat_i32(h), height));
        }
    }
    cmd.args = a;
    cmd.raw = format_command(&cmd);
    cmd
}

/// Convert coordinates from norm1000 to frame pixels (helper for tests).
pub fn norm1000_to_pixels(x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
    (grad_to_px_alias(x, width), grad_to_px_alias(y, height))
}

fn grad_to_px_alias(v: i32, size: i32) -> i32 {
    grid_to_px(v, size)
}

/// Escaping text into double quotes.
pub use crate::ui::elements::quote;

// ------------------------------------------------------------------ streaming parser

/// Feed streamed model text; get complete, validated commands immediately.
///
/// Mirrors the Python `LineParser`: code fences are handled, prose is
/// collected, and `space == norm1000` converts coordinates after validation.
pub struct LineParser {
    width: Option<i32>,
    height: Option<i32>,
    pub buffer: String,
    pub count: i32,
    pub in_fence: bool,
    pub prose: Vec<String>,
    pub space: &'static str,
    /// Element table the model was shown this turn (for `#N` lines).
    elements: Option<ElementTable>,
}

impl LineParser {
    pub(crate) fn elements(&self) -> &Option<ElementTable> {
        &self.elements
    }
    pub(crate) fn width(&self) -> &Option<i32> {
        &self.width
    }
    pub(crate) fn height(&self) -> &Option<i32> {
        &self.height
    }
    pub fn new() -> Self {
        Self {
            width: None,
            height: None,
            buffer: String::new(),
            count: 0,
            in_fence: false,
            prose: Vec::new(),
            space: COORDINATE_SPACE_PIXELS,
            elements: None,
        }
    }

    /// Build a parser for one planner turn with its frame size and elements.
    pub fn for_turn(
        space: &'static str,
        width: Option<i32>,
        height: Option<i32>,
        elements: Option<ElementTable>,
    ) -> Self {
        Self {
            width,
            height,
            buffer: String::new(),
            count: 0,
            in_fence: false,
            prose: Vec::new(),
            space,
            elements,
        }
    }

    /// Hand the element table back after the turn.
    pub fn into_elements(mut self) -> Option<ElementTable> {
        if self.elements.is_some() {
            self.elements.take()
        } else {
            None
        }
    }

    /// Attach the accessibility element table for this turn.
    pub fn with_elements(mut self, elements: Option<ElementTable>) -> Self {
        self.elements = elements;
        self
    }

    /// A parser bound to a frame size.
    pub fn for_frame(width: i32, height: i32) -> Self {
        Self {
            width: Some(width),
            height: Some(height),
            ..Self::new()
        }
    }

    /// Set the coordinate space (`pixels` or `norm1000`).
    pub fn with_space(mut self, space: &'static str) -> Self {
        self.space = space;
        self
    }

    /// Feed streamed text and return every completed line's parse.
    pub fn feed(&mut self, chunk: &str) -> Vec<Parsed> {
        self.buffer.push_str(chunk);
        if !self.buffer.contains('\n') {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut start = 0usize;
        let mut line = String::new();
        while let Some(rel) = self.buffer[start..].find('\n') {
            let end = start + rel;
            line.clear();
            line.push_str(&self.buffer[start..end]);
            start = end + 1;
            if let Some(parsed) = self.line(&line) {
                out.push(parsed);
            }
        }
        if start > 0 {
            self.buffer.drain(..start);
        }
        out
    }

    /// Flush the trailing partial line.
    pub fn flush(&mut self) -> Vec<Parsed> {
        let line = std::mem::take(&mut self.buffer);
        if line.trim().is_empty() {
            Vec::new()
        } else {
            self.line(&line).into_iter().collect()
        }
    }

    fn line(&mut self, line: &str) -> Option<Parsed> {
        let stripped = line.trim();
        let mut owned: Option<String> = None;
        if stripped.starts_with("```") {
            self.in_fence = !self.in_fence;
            let rest = stripped.trim_start_matches('`').trim();
            if rest.is_empty()
                || (rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    && !VERBS.iter().any(|v| v.eq_ignore_ascii_case(rest)))
            {
                return None;
            }
            owned = Some(rest.to_string());
        }
        let line: &str = owned.as_deref().unwrap_or(line);
        let parsed = if self.space == COORDINATE_SPACE_NORM1000 {
            match parse_line_with_elements(
                line,
                self.count,
                Some(GRID + 1),
                Some(GRID + 1),
                self.elements.as_ref(),
            ) {
                Some(Parsed::Command(cmd)) => Some(Parsed::Command(grid_to_frame(
                    cmd,
                    self.width.unwrap_or(1),
                    self.height.unwrap_or(1),
                ))),
                other => other,
            }
        } else {
            parse_line_with_elements(
                line,
                self.count,
                self.width,
                self.height,
                self.elements.as_ref(),
            )
        };
        match parsed {
            None => {
                if !stripped.is_empty() {
                    self.prose.push(stripped.to_string());
                }
                None
            }
            Some(p) => {
                self.count += 1;
                Some(p)
            }
        }
    }

    /// Parse one complete line into a [`Command`] (prose/rejected are logged).
    pub fn parse_line(&mut self, line: &str, _index: i32) -> Option<Command> {
        match self.line(line) {
            Some(Parsed::Command(c)) => Some(c),
            Some(Parsed::Rejected(r)) => {
                self.prose.push(format!("rejected: {}", r.reason));
                None
            }
            None => None,
        }
    }
}

impl Default for LineParser {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(line: &str) -> Command {
        match parse_line(line, 0, None, None) {
            Some(Parsed::Command(c)) => c,
            other => panic!("expected command for {line:?}, got {other:?}"),
        }
    }

    #[test]
    fn parses_type_with_quotes() {
        let c = cmd(r#"type "hello world""#);
        assert_eq!(c.verb, "type");
        assert_eq!(c.args["text"], "hello world");
    }

    #[test]
    fn parses_click_options() {
        let c = cmd("click 100 200 right x2");
        assert_eq!(c.args["x"], 100);
        assert_eq!(c.args["y"], 200);
        assert_eq!(c.args["button"], "right");
        assert_eq!(c.args["count"], 2);
    }

    #[test]
    fn parses_press_combo() {
        let c = cmd("press cmd+shift+t");
        assert_eq!(c.verb, "press");
        assert_eq!(c.args["keys"], json!(["cmd", "shift", "t"]));
    }

    #[test]
    fn parses_hold_mouse() {
        let c = cmd("hold mouse right");
        assert_eq!(c.verb, "hold");
        assert_eq!(c.args["key"], "mouse");
        assert_eq!(c.args["button"], "right");
    }

    #[test]
    fn rejects_bad_click() {
        match parse_line("click 10", 0, None, None) {
            Some(Parsed::Rejected(r)) => assert_eq!(r.reason, "click needs X Y"),
            other => panic!("expected rejected, got {other:?}"),
        }
    }

    #[test]
    fn capitalised_prose_is_none() {
        assert!(parse_line("Type the query into the box", 0, None, None).is_none());
    }

    #[test]
    fn streaming_handles_fences() {
        let mut p = LineParser::for_frame(1000, 500);
        let out = p.feed("```\nclick 10 20\n```\n");
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0], Parsed::Command(c) if c.verb == "click"));
    }

    #[test]
    fn norm1000_converts_to_pixels() {
        let mut p = LineParser::for_frame(1000, 500).with_space(COORDINATE_SPACE_NORM1000);
        let out = p.feed("click 500 500\n");
        match &out[0] {
            Parsed::Command(c) => {
                assert_eq!(c.args["x"], 500);
                assert_eq!(c.args["y"], 250);
            }
            other => panic!("expected command, got {other:?}"),
        }
    }

    #[test]
    fn clean_strips_bullets_and_call_syntax() {
        assert_eq!(clean("- `click(10, 20)`"), "click 10, 20");
    }
}

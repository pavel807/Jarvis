//! Portable steps from an acknowledged task. Never serialize a raw command
//! or AX value.
//!
//! Ported from `freefall/tasks/routines.py`.

use serde_json::{json, Map, Value};

use crate::commands::{
    command_element, element_dialog, element_name, parse_line_with_elements, quote, Parsed,
    ELEMENT_REF_VERBS,
};
use crate::decide::local::readings;
use crate::redact::redact;
use crate::safety::gate::{fast_name_ok, plain_line, sensitive_field, SafetyGate};
use crate::types::Command;
use crate::ui::elements::{ElementTable, ACTIONABLE};

/// Maximum steps in a recorded routine.
pub const MAX_STEPS: usize = 40;

fn public_line(value: &str, limit: usize) -> bool {
    let n = value.chars().count();
    n > 0
        && n <= limit
        && !value.trim().is_empty()
        && plain_line(value)
        && redact(value, &[]) == value
}

/// ASCII/Unicode case-insensitive substring test without building a
/// lowercased copy of the whole haystack.
fn contains_ci(haystack: &str, needle: &str) -> bool {
    let needle: Vec<char> = needle.to_lowercase().chars().collect();
    if needle.is_empty() || haystack.chars().count() < needle.len() {
        return false;
    }
    let lowered: Vec<char> = haystack
        .chars()
        .flat_map(char::to_lowercase)
        .collect();
    lowered
        .windows(needle.len())
        .any(|w| w == needle.as_slice())
}

fn search_field(el: &Value) -> bool {
    // Unknown focus, a dialog, or a credential-like alias rules out recording
    // the whole task, including its request.
    let role = el.get("role").and_then(|v| v.as_str()).unwrap_or("");
    SafetyGate::fast_field(el)
        && (role == "AXSearchField" || contains_ci(&element_name(el), "search"))
}

fn word(request: &str, index: Option<i64>) -> Result<String, String> {
    let Some(index) = index.filter(|i| *i >= 1) else {
        return Err("invalid routine word".into());
    };
    let Ok(idx) = usize::try_from(index) else {
        return Err("invalid routine word".into());
    };
    let Some(w) = idx
        .checked_sub(1)
        .and_then(|n| request.split_whitespace().nth(n))
    else {
        return Err("invalid routine word".into());
    };
    if w.chars().count() > 40 || !w.chars().all(|c| c.is_alphabetic()) || !fast_name_ok(w) {
        return Err("not a plain search term".into());
    }
    Ok(w.to_string())
}

fn valid_goal(request: &str, target: &str) -> bool {
    public_line(request, 512)
        && public_line(target, 256)
        && !readings(request).iter().any(|r| sensitive_field(r))
}

/// One portable step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub action: String,
    pub role: String,
    pub label: String,
    pub word: Option<i64>,
}

impl Step {
    pub fn plan() -> Self {
        Self {
            action: "plan".into(),
            role: String::new(),
            label: String::new(),
            word: None,
        }
    }

    pub fn payload(&self) -> Value {
        if self.action == "plan" && self.role.is_empty() {
            return json!({"action": "plan"});
        }
        let mut m = Map::new();
        m.insert("action".into(), Value::String(self.action.clone()));
        m.insert("role".into(), Value::String(self.role.clone()));
        m.insert("label".into(), Value::String(self.label.clone()));
        if let Some(w) = self.word {
            m.insert("word".into(), Value::from(w));
        }
        Value::Object(m)
    }

    pub fn read(data: &Value, request: &str) -> Result<Self, String> {
        if data == &json!({"action": "plan"}) {
            return Ok(Self::plan());
        }
        let obj = data.as_object().ok_or("invalid routine step")?;
        let action = obj
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or("invalid routine action or role")?;
        let role = obj
            .get("role")
            .and_then(|v| v.as_str())
            .ok_or("invalid routine action or role")?;
        if !matches!(action, "press" | "focus" | "type" | "plan")
            || !ACTIONABLE.contains(&role)
        {
            return Err("invalid routine action or role".into());
        }
        let label = obj
            .get("label")
            .and_then(|v| v.as_str())
            .filter(|l| public_line(l, 200))
            .ok_or("invalid routine label")?;
        let has_word = obj.contains_key("word");
        let word_index = obj.get("word").and_then(|v| v.as_i64());
        let step = Self {
            action: action.into(),
            role: role.into(),
            label: label.into(),
            word: word_index,
        };
        if action == "type" {
            if !search_field(&json!({"role": role, "title": label})) {
                return Err("not a search field".into());
            }
            word(request, step.word)?;
        } else if has_word {
            return Err("unexpected routine word".into());
        }
        if data != &step.payload() {
            return Err("unexpected routine field".into());
        }
        Ok(step)
    }

    /// Rebuild an element command for exactly one enabled target in this frame.
    pub fn resolve(&self, table: &ElementTable, request: &str) -> Option<Command> {
        if self.action == "plan" || table.truncated {
            return None;
        }
        let matches: Vec<(i64, &crate::ui::elements::Element)> = table
            .elements
            .iter()
            .filter(|(_, el)| el.role == self.role && el.name() == self.label)
            .map(|(n, el)| (*n, el))
            .collect();
        if matches.len() != 1 {
            return None;
        }
        let (n, el) = matches[0];
        if el.is_disabled() || !el.dialog_text().is_empty() {
            return None;
        }
        let mut line = format!("{} #{n}", self.action);
        if self.action == "type" {
            if !search_field(&el.to_value()) {
                return None;
            }
            let w = word(request, self.word).ok()?;
            line.push(' ');
            line.push_str(&quote(&w));
        }
        match parse_line_with_elements(
            &line,
            0,
            Some(table.width),
            Some(table.height),
            Some(table),
         ) {
            Some(Parsed::Command(cmd)) => Some(cmd),
            _ => None,
        }
    }
}

/// A recorded portable routine.
#[derive(Debug, Clone, PartialEq)]
pub struct Routine {
    pub request: String,
    pub target: String,
    pub steps: Vec<Step>,
}

impl Routine {
    pub fn payload(&self) -> Value {
        json!({
            "request": self.request,
            "target": self.target,
            "steps": self.steps.iter().map(Step::payload).collect::<Vec<_>>(),
        })
    }

    pub fn read(data: &Value) -> Result<Self, String> {
        let obj = data.as_object().ok_or("invalid routine")?;
        if obj.len() != 3
            || !obj.contains_key("request")
            || !obj.contains_key("target")
            || !obj.contains_key("steps")
        {
            return Err("invalid routine".into());
        }
        let request = obj
            .get("request")
            .and_then(|v| v.as_str())
            .ok_or("invalid routine")?;
        let target = obj
            .get("target")
            .and_then(|v| v.as_str())
            .ok_or("invalid routine")?;
        let steps = obj
            .get("steps")
            .and_then(|v| v.as_array())
            .filter(|a| !a.is_empty() && a.len() <= MAX_STEPS)
            .ok_or("invalid routine")?;
        if !valid_goal(request, target) {
            return Err("invalid routine".into());
        }
        let mut out = Vec::with_capacity(steps.len());
        for s in steps {
            out.push(Step::read(s, request)?);
        }
        Ok(Self {
            request: request.into(),
            target: target.into(),
            steps: out,
        })
    }
}

/// Records a portable routine from commands the user acknowledged.
#[derive(Debug, Clone)]
pub struct Recording {
    pub request: String,
    pub target: String,
    pub steps: Vec<Step>,
    pub eligible: bool,
}

impl Recording {
    pub fn new(request: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            request: request.into(),
            target: target.into(),
            steps: Vec::new(),
            eligible: true,
        }
    }

    /// Feed an acknowledged command (and, for a pixel click, the element
    /// under the pointer). Unsafe/opaque steps collapse to `plan`.
    pub fn acknowledge(&mut self, cmd: &Command, hit: Option<&Value>) {
        if !self.eligible || !crate::commands::MUTATING.contains(&cmd.verb.as_str()) {
            return;
        }
        if self.steps.len() >= MAX_STEPS
            || cmd.verb == "type"
            || cmd.args.get("dictation_id").is_some()
        {
            // Do not save a partial task or typing into unknown focus.
            self.eligible = false;
            return;
        }
        let mut el: Option<Value> = command_element(cmd).cloned();
        let mut action = if el.is_some() {
            cmd.verb.strip_prefix("el_").unwrap_or(&cmd.verb).to_string()
        } else {
            "plan".to_string()
        };
        if let Some(hit) = hit {
            el = Some(hit.clone());
        }
        let left_single = cmd.verb == "click"
            && cmd.args.get("button").and_then(|v| v.as_str()).unwrap_or("left") == "left"
            && cmd.args.get("count").and_then(|v| v.as_i64()).unwrap_or(1) == 1;
        if left_single {
            el = hit.cloned();
            action = "press".into();
        }
        let mut word_idx: Option<i64> = None;
        if cmd.verb == "el_type" {
            // Refer to a word the user supplied. Never copy the model's
            // typed text.
            let text = cmd.args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let Some(el_ref) = el.as_ref() else {
                self.eligible = false;
                return;
            };
            if !search_field(el_ref) {
                self.eligible = false;
                return;
            }
            let found = self
                .request
                .split_whitespace()
                .position(|w| w == text)
                .and_then(|i| i64::try_from(i).ok())
                .and_then(|i| i.checked_add(1));
            match found {
                Some(idx) => {
                    if word(&self.request, Some(idx)).is_err() {
                        self.eligible = false;
                        return;
                    }
                    word_idx = Some(idx);
                }
                None => {
                    self.eligible = false;
                    return;
                }
            }
        }
        let valid = el.as_ref().filter(|e| {
            let role = e.get("role").and_then(|v| v.as_str()).unwrap_or("");
            ACTIONABLE.contains(&role)
                && !element_name(e).is_empty()
                && element_dialog(e).is_empty()
        });
        let Some(e) = valid else {
            self.steps.push(Step::plan());
            return;
        };
        let role = e
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        self.steps.push(Step {
            action,
            role,
            label: element_name(e),
            word: word_idx,
        });
    }

    /// The finished routine if the task succeeded and every step is safe to
    /// reuse.
    pub fn candidate(&self, status: &str) -> Option<Routine> {
        if status != "done"
            || !self.eligible
            || self.steps.is_empty()
            || !valid_goal(&self.request, &self.target)
        {
            return None;
        }
        if !self
            .steps
            .iter()
            .filter(|s| !s.role.is_empty())
            .all(|s| public_line(&s.label, 200))
        {
            return None;
        }
        Some(Routine {
            request: self.request.clone(),
            target: self.target.clone(),
            steps: self.steps.clone(),
        })
    }
}

/// Kept internal helper for callers that need the element-command list.
pub fn is_element_verb(verb: &str) -> bool {
    ELEMENT_REF_VERBS.contains(&verb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::elements::parse_table;

    fn table() -> ElementTable {
        let data = json!({
            "table": "t1", "frame_seq": 1, "frame": [1000, 600],
            "elements": [
                {"n": 1, "role": "AXSearchField", "x": 10, "y": 10, "w": 200, "h": 20, "title": "Search"},
                {"n": 2, "role": "AXButton", "x": 300, "y": 10, "w": 80, "h": 20, "title": "Go"}
            ]
        });
        parse_table(&data).unwrap()
    }

    #[test]
    fn routine_roundtrip_and_resolve() {
        let data = json!({
            "request": "search cats",
            "target": "Open the search results for cats",
            "steps": [
                {"action": "press", "role": "AXSearchField", "label": "Search"},
                {"action": "type", "role": "AXSearchField", "label": "Search", "word": 2},
                {"action": "press", "role": "AXButton", "label": "Go"},
                {"action": "plan"}
            ]
        });
        let r = Routine::read(&data).unwrap();
        assert_eq!(r.payload(), data);
        let t = table();
        let cmd = r.steps[1].resolve(&t, &r.request).unwrap();
        assert_eq!(cmd.verb, "el_type");
        assert_eq!(cmd.args["el"], 1);
        assert_eq!(cmd.args["text"], "cats");
        let press = r.steps[2].resolve(&t, &r.request).unwrap();
        assert_eq!(press.verb, "el_press");
        assert_eq!(press.args["el"], 2);
    }

    #[test]
    fn routine_rejects_unknown_fields_and_credentials() {
        let data = json!({
            "request": "type my password",
            "target": "x",
            "steps": [{"action": "plan"}]
        });
        assert!(Routine::read(&data).is_err());
        let data = json!({
            "request": "search cats",
            "target": "results",
            "steps": [{"action": "plan", "extra": 1}]
        });
        assert!(Routine::read(&data).is_err());
    }

    #[test]
    fn recording_builds_portable_steps() {
        let t = table();
        let el = t.get(2).unwrap().to_value();
        let mut rec = Recording::new("search cats", "results");
        let parsed = parse_line_with_elements(
            "click 340 20",
            0,
            Some(1000),
            Some(600),
            Some(&t),
        );
        let cmd = match parsed {
            Some(Parsed::Command(c)) => c,
            _ => panic!("expected click"),
        };
        rec.acknowledge(&cmd, Some(&el));
        let routine = rec.candidate("done").unwrap();
        assert_eq!(routine.steps[0].action, "press");
        assert_eq!(routine.steps[0].label, "Go");
    }
}

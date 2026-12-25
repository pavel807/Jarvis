//! Drawing on the overlay: circle, arrow, highlight, clear, ...
//!
//! Ported from `freefall/draw.py` (verbs, aliases, budget, feedback).

use std::collections::HashSet;

/// All draw verbs.
pub const DRAW_VERBS: &[&str] = &[
    "circle",
    "arrow",
    "highlight",
    "clear",
    "box",
    "ellipse",
    "line",
    "stroke",
    "step",
    "label",
    "card",
    "text",
    "pen",
    "marker",
    "erase",
    "answer",
];

/// Draw aliases.
pub const DRAW_ALIASES: &[(&str, &str)] = &[];

/// All draw verbs (including the `ink_` prefix).
pub const ALL_DRAW_VERBS: &[&str] = DRAW_VERBS;

/// Draw verbs that work with an element id.
pub const ELEMENT_DRAW_VERBS: &[&str] = &[];

/// Base verb without the element prefix.
pub fn base_verb(verb: &str) -> &str {
    if ELEMENT_DRAW_VERBS.contains(&verb) {
        verb.get(3..).unwrap_or(verb)
    } else {
        verb
    }
}

/// What the brain lets a model draw, before any line reaches the client.
///
/// - `per_turn` draw lines in one model turn,
/// - `per_window` in any `window_s` seconds (a stuck model cannot flood),
/// - `max_kept` kept drawings at once (`clear` and `erase` free them).
#[derive(Debug, Clone)]
pub struct DrawBudget {
    pub per_turn: usize,
    pub per_window: usize,
    pub window_s: f64,
    pub max_kept: usize,
    pub answers_per_turn: usize,
    times: Vec<f64>,
    turn_count: usize,
    turn_answers: usize,
    kept: HashSet<String>,
    kept_anonymous: usize,
}

impl Default for DrawBudget {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawBudget {
    pub fn new() -> Self {
        Self {
            per_turn: 12,
            per_window: 24,
            window_s: 10.0,
            max_kept: 8,
            answers_per_turn: 2,
            times: Vec::new(),
            turn_count: 0,
            turn_answers: 0,
            kept: HashSet::new(),
            kept_anonymous: 0,
        }
    }

    /// A new model turn: reset per-turn counters.
    pub fn new_turn(&mut self) {
        self.turn_count = 0;
        self.turn_answers = 0;
    }

    /// `None` when the line may go out (and it is counted), else why not.
    pub fn check(&mut self, cmd: &crate::types::Command, now: f64) -> Option<String> {
        let verb = base_verb(&cmd.verb);
        if verb == "clear" {
            self.kept.clear();
            self.kept_anonymous = 0;
            return None;
        }
        if verb == "erase" {
            if let Some(id) = cmd.args.get("id").and_then(|v| v.as_str()) {
                self.kept.remove(id);
            }
            return None;
        }
        let window = self.window_s;
        self.times.retain(|t| now - *t < window);
        if self.turn_count >= self.per_turn {
            return Some(format!(
                "too many drawings this turn (at most {}); clear or erase first",
                self.per_turn
            ));
        }
        if self.times.len() >= self.per_window {
            return Some(format!(
                "drawing too fast (at most {} in {:.0} s)",
                self.per_window, self.window_s
            ));
        }
        if verb == "answer" && self.turn_answers >= self.answers_per_turn {
            return Some(format!(
                "at most {} answer cards per turn",
                self.answers_per_turn
            ));
        }
        let keep = cmd
            .args
            .get("keep")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let id = cmd.args.get("id").and_then(|v| v.as_str());
        if keep {
            let already = id.map(|n| self.kept.contains(n)).unwrap_or(false);
            if !already && self.kept.len() + self.kept_anonymous >= self.max_kept {
                return Some(format!(
                    "at most {} kept drawings; erase or clear first",
                    self.max_kept
                ));
            }
            match id {
                Some(name) => {
                    self.kept.insert(name.to_string());
                }
                None => self.kept_anonymous += 1,
            }
        } else if let Some(name) = id {
            // Redrawn without keep: it fades now.
            self.kept.remove(name);
        }
        self.turn_count += 1;
        if verb == "answer" {
            self.turn_answers += 1;
        }
        self.times.push(now);
        None
    }

    /// The user wiped the drawings (Esc, menu): nothing is kept any more.
    pub fn cleared(&mut self) {
        self.kept.clear();
        self.kept_anonymous = 0;
    }

    /// A kept line counted by `check` never stayed on screen (the gate or
    /// the client refused it): its kept slot is free again.
    pub fn release(&mut self, cmd: &crate::types::Command) {
        let keep = cmd
            .args
            .get("keep")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !keep || matches!(base_verb(&cmd.verb), "clear" | "erase") {
            return;
        }
        match cmd.args.get("id").and_then(|v| v.as_str()) {
            Some(id) => {
                self.kept.remove(id);
            }
            None => {
                if self.kept_anonymous > 0 {
                    self.kept_anonymous -= 1;
                }
            }
        }
    }

    /// The user dismissed drawings (click, menu): named ones free their kept
    /// slot; an unnamed one frees one unnamed slot.
    pub fn dismissed(&mut self, ids: &[String]) {
        if ids.is_empty() {
            if self.kept_anonymous > 0 {
                self.kept_anonymous -= 1;
            }
        } else {
            for id in ids {
                self.kept.remove(id);
            }
        }
    }

    pub fn kept_count(&self) -> usize {
        self.kept.len() + self.kept_anonymous
    }
}

/// The words a draw line shows (labels, cards, answers).
pub fn text_of(cmd: &crate::types::Command) -> String {
    cmd.args
        .get("text")
        .or_else(|| cmd.args.get("label"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// Is the command a legacy draw line (point / circle / arrow / highlight / clear)?
pub fn is_legacy(cmd: &crate::types::Command) -> bool {
    matches!(
        cmd.verb.as_str(),
        "point_at" | "circle" | "arrow" | "highlight" | "clear"
    )
}

/// One planner feedback line for a `draw.event` from the client.
pub fn feedback_line(kind: &str, ids: Option<&[String]>, by: &str) -> String {
    let names = ids
        .map(|ids| {
            ids.iter()
                .map(|i| format!("@{i}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "a drawing".to_string());
    match kind {
        "cleared" => {
            if by == "user" {
                "The user cleared your drawings. Do not draw them again unless asked.".into()
            } else {
                "Your drawings were cleared.".into()
            }
        }
        "dismissed" => {
            if by == "client" {
                format!("The client removed {names}.")
            } else {
                format!("The user dismissed {names}. Do not draw it again unless asked.")
            }
        }
        "moved" => format!(
            "{names} moved with its window or element: the screen changed, look again before clicking."
        ),
        "paused" => "The overlay was paused.".into(),
        "resumed" => "The overlay resumed.".into(),
        _ => format!("draw {kind}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Command;
    use serde_json::json;

    fn cmd(verb: &str, args: serde_json::Value) -> Command {
        Command {
            verb: verb.into(),
            args,
            raw: verb.into(),
            index: 0,
            as_written: String::new(),
        }
    }

    #[test]
    fn budget_limits_turn() {
        let mut b = DrawBudget::new();
        b.per_turn = 2;
        assert!(b.check(&cmd("circle", json!({})), 1.0).is_none());
        assert!(b.check(&cmd("circle", json!({})), 1.1).is_none());
        assert!(b.check(&cmd("circle", json!({})), 1.2).is_some());
    }

    #[test]
    fn budget_limits_kept() {
        let mut b = DrawBudget::new();
        b.max_kept = 1;
        assert!(
            b.check(&cmd("circle", json!({"keep": true, "id": "a"})), 1.0)
                .is_none()
        );
        assert!(
            b.check(&cmd("circle", json!({"keep": true, "id": "b"})), 2.0)
                .is_some()
        );
        b.cleared();
        assert!(
            b.check(&cmd("circle", json!({"keep": true, "id": "b"})), 3.0)
                .is_none()
        );
    }
}

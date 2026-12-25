//! Resolve a spoken target ("the search field", "the second result") to a
//! point.
//!
//! Ported from `freefall/live/resolve.py`. Order, cheapest first:
//! 1. the accessibility tree from the client (zero model cost, a few ms);
//! 2. a choice question over the numbered AX table (text only);
//! 3. a grounding model on the newest frame.
//!
//! The live model never sends raw coordinates it is unsure of: it names the
//! target and this module finds it.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};

use crate::commands::{GRID, POINTER, Parsed, grid_to_frame, parse_line};
use crate::decide::{Answer, Decider, Question};
use crate::providers::ModelProvider;
use crate::types::{Frame, Message, Role};

pub const AX_POLL_S: f64 = 0.25;

pub const TEXT_ROLES: &[&str] = &["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox"];
pub const BUTTON_ROLES: &[&str] = &[
    "AXButton",
    "AXMenuButton",
    "AXPopUpButton",
    "AXLink",
    "AXCheckBox",
    "AXRadioButton",
    "AXTab",
    "AXMenuItem",
];

fn role_words(role: &str, out: &mut Vec<&'static str>) {
    let map: &[(&str, &[&str])] = &[
        ("field", TEXT_ROLES),
        ("box", TEXT_ROLES),
        ("input", TEXT_ROLES),
        ("textbox", TEXT_ROLES),
        ("searchbox", TEXT_ROLES),
        ("bar", TEXT_ROLES),
        ("button", BUTTON_ROLES),
        ("link", &["AXLink"]),
        ("checkbox", &["AXCheckBox"]),
        ("tab", &["AXTab", "AXRadioButton"]),
        (
            "menu",
            &[
                "AXMenuItem",
                "AXMenuButton",
                "AXPopUpButton",
                "AXMenuBarItem",
            ],
        ),
    ];
    for (word, roles) in map {
        if roles.contains(&role) && !out.contains(word) {
            out.push(*word);
        }
    }
}

fn role_set_for(word: &str) -> Option<&'static [&'static str]> {
    Some(match word {
        "field" | "box" | "input" | "textbox" | "searchbox" | "bar" => TEXT_ROLES,
        "button" => BUTTON_ROLES,
        "link" => &["AXLink"],
        "checkbox" => &["AXCheckBox"],
        "tab" => &["AXTab", "AXRadioButton"],
        "menu" => &[
            "AXMenuItem",
            "AXMenuButton",
            "AXPopUpButton",
            "AXMenuBarItem",
        ],
        _ => return None,
    })
}

fn ordinal(word: &str) -> Option<i64> {
    Some(match word {
        "first" | "1st" => 1,
        "second" | "2nd" => 2,
        "third" | "3rd" => 3,
        "fourth" | "4th" => 4,
        "fifth" | "5th" => 5,
        "sixth" | "6th" => 6,
        "seventh" => 7,
        "eighth" => 8,
        "ninth" => 9,
        "tenth" => 10,
        "last" => -1,
        _ => return None,
    })
}

const STOP: &[&str] = &[
    "the", "a", "an", "on", "in", "of", "to", "at", "for", "please", "that", "this", "it", "one",
    "item", "element", "named", "called", "labeled", "with", "list", "page", "screen", "window",
    "click", "open", "press", "tap",
];

fn interactive(role: &str) -> bool {
    TEXT_ROLES.contains(&role)
        || BUTTON_ROLES.contains(&role)
        || matches!(
            role,
            "AXCell"
                | "AXRow"
                | "AXMenuBarItem"
                | "AXDisclosureTriangle"
                | "AXImage"
                | "AXStaticText"
        )
}

/// A located element on screen.
#[derive(Debug, Clone)]
pub struct Found {
    pub x: i32,
    pub y: i32,
    pub label: String,
    pub via: String,
    pub ms: f64,
    pub score: f64,
    pub role: String,
}

impl Found {
    pub fn new(x: i32, y: i32, label: impl Into<String>) -> Self {
        Self {
            x,
            y,
            label: label.into(),
            via: "noop".into(),
            ms: 0.0,
            score: 1.0,
            role: String::new(),
        }
    }

    pub fn as_value(&self) -> Value {
        json!({
            "x": self.x,
            "y": self.y,
            "label": self.label,
            "via": self.via,
            "ms": (self.ms * 10.0).round() / 10.0,
        })
    }
}

static RE_WORD: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"(?i)[a-z0-9]+").expect("word regex"));

fn push_words(text: &str, out: &mut Vec<String>) {
    for m in RE_WORD.find_iter(text) {
        let mut lower = m.as_str().to_ascii_lowercase();
        if lower.len() > 3 && lower.ends_with('s') && !lower.ends_with("ss") {
            lower.pop();
        }
        out.push(lower);
    }
}

/// Split text into lower-case words, singularizing simple plurals.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    push_words(text, &mut out);
    out
}

/// Words of every identifying field of an AX candidate, without building an
/// intermediate concatenated string.
fn candidate_words(c: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["title", "label", "placeholder", "id", "value"] {
        push_words(s(c, key), &mut out);
    }
    out
}

fn s<'a>(c: &'a Value, key: &str) -> &'a str {
    c.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

fn num(c: &Value, key: &str, default: i64) -> i64 {
    c.get(key).and_then(|v| v.as_i64()).unwrap_or(default)
}

/// `title label placeholder id value` joined by spaces.
pub fn candidate_text(c: &Value) -> String {
    const KEYS: &[&str] = &["title", "label", "placeholder", "id", "value"];
    let mut out = String::new();
    for (i, k) in KEYS.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(s(c, k));
    }
    out
}

/// `AXButton 'Send'`.
pub fn describe(c: &Value) -> String {
    let role = s(c, "role");
    let name = ["title", "label", "placeholder", "id"]
        .iter()
        .map(|k| s(c, k))
        .find(|v| !v.is_empty())
        .unwrap_or("");
    let mut out = String::with_capacity(role.len() + name.len() + 3);
    if !role.is_empty() {
        out.push_str(role);
        out.push(' ');
    }
    out.push('\'');
    out.push_str(name);
    out.push('\'');
    out
}

/// Score one candidate against the target words and optional role set.
pub fn score_candidate(
    target_words: &[String],
    roles: Option<&HashSet<&'static str>>,
    c: &Value,
) -> f64 {
    let cw = candidate_words(c);
    let mut score = if target_words.is_empty() {
        if roles.is_some() { 0.6 } else { 0.0 }
    } else {
        let hit = target_words
            .iter()
            .filter(|w| {
                cw.iter().any(|x| {
                    x == *w
                        || (x.len() > 2 && (x.starts_with(w.as_str()) || w.starts_with(x.as_str())))
                })
            })
            .count();
        hit as f64 / target_words.len() as f64
    };
    let role = s(c, "role");
    if let Some(roles) = roles {
        if roles.contains(role) {
            score += 0.3;
        } else {
            score *= 0.5;
        }
    }
    if role == "AXStaticText" {
        score *= 0.8;
    } else if !interactive(role) {
        score *= 0.6;
    }
    if num(c, "w", 1) <= 0 || num(c, "h", 1) <= 0 {
        score = 0.0;
    }
    score.min(1.0)
}

/// Best AX candidate for a description, with ordinals ("second result").
pub fn match_ax(target: &str, candidates: &[Value], threshold: f64) -> Option<(Value, f64)> {
    let toks = words(target);
    let ord = toks.iter().find_map(|t| ordinal(t));
    let mut role_set: HashSet<&'static str> = HashSet::new();
    let mut any_role = false;
    for t in &toks {
        if let Some(roles) = role_set_for(t) {
            any_role = true;
            for r in roles {
                role_set.insert(r);
            }
        }
    }
    let roles = if any_role { Some(&role_set) } else { None };
    let content: Vec<String> = toks
        .iter()
        .filter(|t| {
            !STOP.contains(&t.as_str()) && ordinal(t).is_none() && role_set_for(t).is_none()
        })
        .cloned()
        .collect();
    let mut scored: Vec<(f64, &Value)> = candidates
        .iter()
        .map(|c| (score_candidate(&content, roles, c), c))
        .filter(|(sc, _)| *sc > 0.0)
        .collect();
    if scored.is_empty() {
        return None;
    }
    let best = scored
        .iter()
        .map(|(sc, _)| *sc)
        .fold(f64::NEG_INFINITY, f64::max);
    if best < threshold {
        return None;
    }
    if ord.is_none() {
        // Equal matches: what sits in an open menu, popover, sheet or dialog
        // wins (it is on top; the one behind may be covered), then the higher.
        scored.sort_by(|(sa, ca), (sb, cb)| {
            sa.total_cmp(sb)
                .then_with(|| (!s(ca, "layer").is_empty()).cmp(&(!s(cb, "layer").is_empty())))
                .then_with(|| num(cb, "y", 0).cmp(&num(ca, "y", 0)))
        });
        let (sc, c) = scored.last().copied()?;
        return Some((c.clone(), sc));
    }
    let ordinal_v = ord.unwrap_or(1);
    // Ordinals: among good matches, keep the most common role (rows of
    // results rather than the heading that also says "results"), then count
    // in reading order.
    let group: Vec<(f64, &Value)> = scored
        .into_iter()
        .filter(|(sc, _)| *sc >= best - 0.15)
        .collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (_, c) in &group {
        *counts.entry(s(c, "role")).or_insert(0) += 1;
    }
    let role = counts
        .iter()
        .max_by(|(ra, ca), (rb, cb)| {
            let ka = (**ca, **ra != "AXStaticText" && interactive(ra));
            let kb = (**cb, **rb != "AXStaticText" && interactive(rb));
            ka.cmp(&kb).then_with(|| rb.cmp(ra))
        })
        .map(|(r, _)| *r)?;
    let mut group: Vec<&Value> = group
        .into_iter()
        .filter(|(_, c)| s(c, "role") == role)
        .map(|(_, c)| c)
        .collect();
    group.sort_by_key(|c| ((num(c, "y", 0) as f64 / 8.0).round() as i64, num(c, "x", 0)));
    if group.is_empty() {
        return None;
    }
    let idx = if ordinal_v == -1 {
        group.len().checked_sub(1)?
    } else {
        usize::try_from(ordinal_v - 1).ok()?
    };
    group.get(idx).map(|c| ((*c).clone(), best))
}

/// A model-based grounder on the newest frame.
pub trait Grounder: Send + Sync {
    fn name(&self) -> &str;
    fn locate(&self, target: &str, frame: &Frame) -> Option<(i32, i32)>;
}

/// Ask a (vision) model for one `click X Y` line on the newest frame.
pub struct ProviderGrounder<'a> {
    pub provider: &'a dyn ModelProvider,
    pub name: String,
    pub calls: u32,
}

impl<'a> ProviderGrounder<'a> {
    pub fn new(provider: &'a dyn ModelProvider) -> Self {
        let name = provider.name().to_string();
        Self {
            provider,
            name,
            calls: 0,
        }
    }

    fn uses_grid(&self) -> bool {
        self.name
            .as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"gemini"))
    }
}

impl Grounder for ProviderGrounder<'_> {
    fn name(&self) -> &str {
        &self.name
    }

    fn locate(&self, target: &str, frame: &Frame) -> Option<(i32, i32)> {
        let grid = self.uses_grid();
        let prompt = if grid {
            format!(
                "Click the center of: {target}.\nReply with exactly one line `click X Y` on a 0-{GRID} grid (0 0 top-left, {GRID} {GRID} bottom-right), or `say \"not found\"` if it is not visible."
            )
        } else {
            format!(
                "Click the center of: {target}.\nReply with exactly one line `click X Y` in screenshot pixels (the screenshot is {}x{}), or `say \"not found\"` if it is not visible.",
                frame.width, frame.height
            )
        };
        let message = Message {
            role: Role::User,
            content: prompt,
        };
        let system = "You are a GUI grounding model. Output one command line only.";
        let text = self
            .provider
            .stream(system, std::slice::from_ref(&message), Some(frame));
        for line in text.lines() {
            let parsed = if grid {
                match parse_line(line, 0, Some(GRID + 1), Some(GRID + 1)) {
                    Some(Parsed::Command(cmd)) => Some(Parsed::Command(grid_to_frame(
                        cmd,
                        frame.width,
                        frame.height,
                    ))),
                    other => other,
                }
            } else {
                parse_line(line, 0, Some(frame.width), Some(frame.height))
            };
            if let Some(Parsed::Command(cmd)) = parsed
                && POINTER.contains(&cmd.verb.as_str())
                && let (Some(x), Some(y)) = (
                    cmd.args.get("x").and_then(Value::as_i64),
                    cmd.args.get("y").and_then(Value::as_i64),
                )
                && let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y))
            {
                return Some((x, y));
            }
        }
        None
    }
}

/// Resolves a target description to a screen position.
///
/// The crate's `NoopResolver` returns `None`; the host may provide a real
/// implementation walking the accessibility tree.
pub trait Resolver: Send + Sync {
    fn find(&self, target: &str) -> Option<Found>;
}

/// No-op resolver — always returns `None`.
pub struct NoopResolver;

impl Resolver for NoopResolver {
    fn find(&self, _target: &str) -> Option<Found> {
        None
    }
}

/// A synchronous accessibility query returning candidate element dicts
/// (`None` when the client cannot answer AX queries).
pub type AxQuery = Box<dyn Fn() -> Option<Vec<Value>> + Send + Sync>;

/// Tiers: AX fuzzy match (free, ms) -> a choice question over the numbered
/// AX table -> pixel grounder on the frame.
pub struct MultiResolver {
    pub ax_query: Option<AxQuery>,
    pub elements: Option<std::sync::Arc<crate::ui::elements::ElementStore>>,
    pub frame: Box<dyn Fn() -> Option<Frame> + Send + Sync>,
    pub chooser: Option<Box<dyn Decider>>,
    pub grounder: Option<Box<dyn Grounder>>,
    pub max_choices: usize,
    pub stats: HashMap<&'static str, u64>,
}

impl MultiResolver {
    pub fn new(frame: Box<dyn Fn() -> Option<Frame> + Send + Sync>) -> Self {
        Self {
            ax_query: None,
            elements: None,
            frame,
            chooser: None,
            grounder: None,
            max_choices: 40,
            stats: HashMap::new(),
        }
    }

    fn bump(&mut self, key: &'static str) {
        *self.stats.entry(key).or_insert(0) += 1;
    }

    fn found(&self, c: &Value, via: &str, t0: Instant, score: f64) -> Found {
        let x = num(c, "x", 0) + num(c, "w", 0) / 2;
        let y = num(c, "y", 0) + num(c, "h", 0) / 2;
        Found {
            x: i32::try_from(x).unwrap_or(i32::MAX),
            y: i32::try_from(y).unwrap_or(i32::MAX),
            label: describe(c),
            via: via.to_string(),
            ms: t0.elapsed().as_secs_f64() * 1000.0,
            score,
            role: s(c, "role").to_string(),
        }
    }

    fn choose(&self, target: &str, cands: &[Value]) -> Option<Value> {
        let chooser = self.chooser.as_ref()?;
        let mut usable: Vec<&Value> = cands
            .iter()
            .filter(|c| num(c, "w", 0) > 0 && num(c, "h", 0) > 0)
            .take(self.max_choices)
            .collect();
        if usable.is_empty() {
            return None;
        }
        usable.sort_by_key(|c| ((num(c, "y", 0) as f64 / 8.0).round() as i64, num(c, "x", 0)));
        let mut options: Vec<String> = usable
            .iter()
            .enumerate()
            .map(|(i, c)| option_text(i, c))
            .collect();
        options.push("none of these".into());
        let q = Question::choice(
            "target",
            format!(
                "Elements of the app on screen, in reading order (top to bottom). Which one does the user mean by: '{target}'?"
            ),
            options,
        );
        let answers = chooser.decide(&[q], "", &[], None).ok()?;
        let a: &Answer = answers.first()?;
        let choice = a.choice.as_deref()?;
        if choice.is_empty() || choice == "none of these" {
            return None;
        }
        let p = a.option_probability(choice);
        if p < 0.4 {
            return None;
        }
        // Re-derive the selected option instead of cloning the whole option
        // list just to look the choice up after the decider consumed it.
        let (idx_part, _) = choice.split_once(". ")?;
        let idx = idx_part.parse::<usize>().ok()?.checked_sub(1)?;
        let c = usable.get(idx)?;
        if option_text(idx, c) != choice {
            return None;
        }
        Some((*c).clone())
    }

    /// AX first (retrying briefly: the element may be about to appear),
    /// then the choice question, then the grounder.
    pub fn resolve(&mut self, target: &str, wait_s: f64) -> Option<Found> {
        let t0 = Instant::now();
        let deadline = t0 + Duration::from_secs_f64(wait_s.max(0.0));
        let mut cands: Option<Vec<Value>> = None;
        while let Some(query) = self.ax_query.as_ref() {
            let previous = self.elements.as_ref().and_then(|e| e.latest());
            let res = query();
            match res {
                None => {
                    cands = None;
                    break;
                }
                Some(list) => {
                    if let Some((c, sc)) = match_ax(target, &list, 0.5) {
                        self.bump("ax");
                        return Some(self.found(&c, "ax", t0, sc));
                    }
                    cands = Some(list);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline - now;
            let delay = remaining.min(Duration::from_secs_f64(AX_POLL_S));
            // A matching push wakes a fresh AX query; never act on the pushed
            // coordinates directly.
            if let Some(store) = &self.elements {
                if let Some(table) = store.next_table_timeout(previous.as_ref(), delay) {
                    let els: Vec<Value> =
                        table.elements.iter().map(|(_, el)| el.to_value()).collect();
                    if match_ax(target, &els, 0.5).is_some() {
                        continue;
                    }
                }
            } else {
                std::thread::sleep(delay);
            }
        }
        if let Some(list) = &cands
            && let Some(c) = self.choose(target, list)
        {
            self.bump("ax_choice");
            return Some(self.found(&c, "ax+choice", t0, 0.8));
        }
        let frame = (self.frame)();
        if let Some(grounder) = &self.grounder {
            let located = frame.as_ref().and_then(|f| {
                grounder
                    .locate(target, f)
                    .map(|pt| (pt, grounder.name().to_string()))
            });
            if let Some(((x, y), grounder_name)) = located {
                self.bump("grounder");
                return Some(Found {
                    x,
                    y,
                    label: target.to_string(),
                    via: format!("grounder:{grounder_name}"),
                    ms: t0.elapsed().as_secs_f64() * 1000.0,
                    score: 0.7,
                    role: String::new(),
                });
            }
        }
        self.bump("miss");
        None
    }
}

fn option_text(i: usize, c: &Value) -> String {
    let value = s(c, "value");
    if value.is_empty() {
        format!("{}. {}", i + 1, describe(c))
    } else {
        let short: String = value.chars().take(40).collect();
        format!("{}. {} = '{short}'", i + 1, describe(c))
    }
}

/// Track role words for an element (used by tests / UI hints).
pub fn element_words(c: &Value) -> Vec<&'static str> {
    let mut out = Vec::new();
    role_words(s(c, "role"), &mut out);
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn el(role: &str, title: &str, x: i64, y: i64, w: i64, h: i64) -> Value {
        json!({"role": role, "title": title, "x": x, "y": y, "w": w, "h": h})
    }

    #[test]
    fn words_singularizes() {
        assert_eq!(
            words("The Search Results, boxes!"),
            vec!["the", "search", "result", "boxe"]
        );
        assert_eq!(words("class"), vec!["class"]);
    }

    #[test]
    fn match_ax_finds_button_and_uses_ordinal() {
        let cands = vec![
            el("AXStaticText", "Results", 10, 0, 100, 20),
            el("AXRow", "Results one", 10, 100, 200, 20),
            el("AXRow", "Results two", 10, 140, 200, 20),
        ];
        let (c, sc) = match_ax("results button", &cands, 0.5).unwrap_or((Value::Null, 0.0));
        assert_eq!(c["title"], "Results one");
        assert!((sc - 0.5).abs() < 1e-9, "score {sc}");
        let (c2, _) = match_ax("second results", &cands, 0.4).unwrap();
        assert_eq!(c2["title"], "Results two");
        let (c3, _) = match_ax(
            "the search field",
            &[el("AXTextField", "Search", 0, 0, 100, 20)],
            0.5,
        )
        .unwrap();
        assert_eq!(c3["role"], "AXTextField");
        assert!(match_ax("nonexistent zebra", &cands, 0.5).is_none());
    }

    #[test]
    fn layer_wins_ties() {
        let a = json!({"role": "AXButton", "title": "Save", "x": 0, "y": 100, "w": 50, "h": 20});
        let b = json!({"role": "AXButton", "title": "Save", "x": 0, "y": 60, "w": 50, "h": 20, "layer": "dialog"});
        let (c, _) = match_ax("save", &[a, b], 0.5).unwrap();
        assert_eq!(c["layer"], "dialog");
    }
}

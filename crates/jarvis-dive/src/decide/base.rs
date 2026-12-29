//! Decider contract: bounded, typed judgments answered by a fast backend.
//!
//! A decider answers small, typed questions — is this addressed to the agent,
//! which element did the user mean, is this action risky, is the step done —
//! without streaming a plan. Backends:
//! - [`crate::decide::local::LocalDecider`]: offline heuristics, instant.
//! - [`crate::decide::structured::StructuredDecider`]: one JSON call to the
//!   local model (burn / uzu / api through `jarvis-core`).
//!
//! The safety gate asks [`risk`] before a mutating command runs.

use std::collections::HashMap;
use std::fmt;

use crate::types::Frame;

/// What kind of answer a question expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Predicate,
    Choice,
    Score,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Predicate => "predicate",
            Kind::Choice => "choice",
            Kind::Score => "score",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A bounded question for the decider.
#[derive(Debug, Clone)]
pub struct Question {
    pub name: String,
    kind: Kind,
    pub instructions: String,
    /// Options for a `choice` question.
    pub options: Option<Vec<String>>,
    /// Number of score levels (2..=10) for a `score` question.
    pub levels: Option<i32>,
}

impl Question {
    /// The kind as a plain copy.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The kind's wire name.
    pub fn kind_name(&self) -> &'static str {
        let k = self.kind;
        if k == Kind::Predicate {
            "predicate"
        } else if k == Kind::Choice {
            "choice"
        } else {
            "score"
        }
    }

    /// Whether this question expects the given kind.
    pub fn is_kind(&self, k: Kind) -> bool {
        self.kind == k
    }

    /// Create an empty answer for this question.
    pub fn answer_for(&self, backend: impl Into<String>) -> Answer {
        Answer::new(self.name.clone(), self.kind, backend)
    }
    /// A yes/no question answered with a probability in `0..=1`.
    pub fn predicate(name: impl Into<String>, instructions: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: Kind::Predicate,
            instructions: instructions.into(),
            options: None,
            levels: None,
        }
    }

    /// A question answered with one of `options`.
    pub fn choice(
        name: impl Into<String>,
        instructions: impl Into<String>,
        options: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            kind: Kind::Choice,
            instructions: instructions.into(),
            options: Some(options),
            levels: None,
        }
    }

    /// A question answered with a number in `0..levels-1`.
    pub fn score(name: impl Into<String>, instructions: impl Into<String>, levels: i32) -> Self {
        Self {
            name: name.into(),
            kind: Kind::Score,
            instructions: instructions.into(),
            options: None,
            levels: Some(levels),
        }
    }

    /// Validate this question's shape (same rules as the Python `validate`).
    pub fn validate(&self) -> Result<(), MalformedDecision> {
        if self.name.is_empty() {
            return Err(MalformedDecision::new("Invalid question"));
        }
        match self.kind {
            Kind::Predicate => {}
            Kind::Choice => {
                let opts = self.options.as_deref().unwrap_or(&[]);
                if opts.len() < 2 {
                    return Err(MalformedDecision::new(
                        "Provide at least two distinct options",
                    ));
                }
                let mut seen = std::collections::HashSet::with_capacity(opts.len());
                for o in opts {
                    if !seen.insert(o.as_str()) {
                        return Err(MalformedDecision::new(
                            "Provide at least two distinct options",
                        ));
                    }
                }
            }
            Kind::Score => {
                if let Some(l) = self.levels
                    && !(2..=10).contains(&l)
                {
                    return Err(MalformedDecision::new("Provide 2 to 10 score levels"));
                }
            }
        }
        Ok(())
    }

    /// Score levels, defaulting to 5.
    pub fn levels_or_default(&self) -> i32 {
        self.levels.unwrap_or(5)
    }
}

/// Answer to one [`Question`].
#[derive(Debug, Clone)]
pub struct Answer {
    pub name: String,
    pub(crate) kind: Kind,
    /// Predicate probability, `0..=1`.
    pub(crate) probability: Option<f64>,
    /// Choice option.
    pub(crate) choice: Option<String>,
    /// Per-option probabilities (choice).
    pub(crate) probabilities: Option<HashMap<String, f64>>,
    /// Score on `0..levels-1` (may be fractional).
    pub(crate) score: Option<f64>,
    pub(crate) latency_ms: f64,
    pub backend: String,
    /// Choice confidence when the backend reports it.
    pub(crate) confidence: Option<f64>,
}

impl Answer {
    /// The question kind this answer was constructed for.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub(crate) fn set_probability(&mut self, p: f64) {
        self.probability = Some(p.clamp(0.0, 1.0));
    }

    pub(crate) fn set_choice(&mut self, c: String) {
        self.choice = if c.is_empty() { None } else { Some(c) };
    }

    pub(crate) fn set_probabilities(&mut self, m: HashMap<String, f64>) {
        self.probabilities = if m.is_empty() { None } else { Some(m) };
    }

    pub(crate) fn set_score(&mut self, s: f64) {
        self.score = Some(s.max(0.0));
    }

    pub(crate) fn set_latency_ms(&mut self, ms: f64) {
        self.latency_ms = ms.max(0.0);
    }

    pub(crate) fn set_confidence(&mut self, c: f64) {
        self.confidence = Some(c.clamp(0.0, 1.0));
    }

    /// Probability assigned to `choice`: per-option map if present, then
    /// backend confidence, then `1.0`.
    pub(crate) fn option_probability(&self, choice: &str) -> f64 {
        self.probabilities
            .as_ref()
            .and_then(|m| m.get(choice).copied())
            .or(self.confidence)
            .unwrap_or(1.0)
    }

    pub fn new(name: impl Into<String>, kind: Kind, backend: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind,
            probability: None,
            choice: None,
            probabilities: None,
            score: None,
            latency_ms: 0.0,
            backend: backend.into(),
            confidence: None,
        }
    }

    /// The top option: the `choice`, or the highest-probability option.
    pub fn top(&self) -> Option<&str> {
        if let Some(c) = &self.choice {
            return Some(c);
        }
        let probs = self.probabilities.as_ref()?;
        probs
            .iter()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(k, _)| k.as_str())
    }
}

/// The backend answered, but with nothing usable: an error status, no JSON,
/// an empty or incomplete answer set, a wrong type or an out-of-range value.
///
/// Unlike a backend that cannot be reached, this fails closed: the safety
/// gate asks instead of falling back to the offline check.
#[derive(Debug, Clone)]
pub struct MalformedDecision {
    pub message: String,
}

impl MalformedDecision {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for MalformedDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MalformedDecision {}

/// A decider backend: bounded, typed judgments.
pub trait Decider: Send + Sync {
    /// Backend name (for logs / UI).
    fn name(&self) -> &str;

    /// Answer every question. `text` and `images` are evidence only.
    fn decide(
        &self,
        questions: &[Question],
        text: &str,
        images: &[Frame],
        state: Option<&serde_json::Value>,
    ) -> Result<Vec<Answer>, MalformedDecision>;
}

// ------------------------------------------------------------------ standard questions
//
// The five standard questions. Builders keep wording in one place so every
// backend sees identical instructions.

/// Is this transcript chunk addressed to the assistant?
pub fn addressed_to_agent() -> Question {
    Question::predicate(
        "addressed_to_agent",
        "Is this transcript chunk a request or instruction addressed to the computer \
         assistant (as opposed to background talk, a phone call, or the user talking \
         to someone else?",
    )
}

/// Which candidate element does the user mean?
pub fn target(options: Vec<String>) -> Question {
    Question::choice(
        "target",
        "The user referred to something on screen (for example 'this' or 'that'). \
         Which candidate element do they most likely mean?",
        options,
    )
}

/// Has the expected effect on screen happened?
pub fn step_done() -> Question {
    Question::predicate(
        "step_done",
        "Looking at the latest screenshot, has the expected effect described in the text happened?",
    )
}

/// Is this action right now irreversible and high-risk?
pub fn risk(levels: i32) -> Question {
    Question::score(
        "risk",
        "Is executing this computer action right now irreversible and high-risk? High \
         only for: sending a message, email or post (pressing Send, or Return in a \
         message box, deleting files or data, purchases and payments, entering a \
         password or other credentials. Everything else is low, even when it changes \
         something: opening, navigating, scrolling, typing into ordinary fields, \
         editing a draft, saving, closing or quitting an app, dragging, copying, pasting.",
        levels,
    )
}

/// Is the plan stale given the latest screenshot?
pub fn needs_replan() -> Question {
    Question::predicate(
        "needs_replan",
        "Given the latest screenshot and the plan in the text, is the plan stale \
         (the screen changed in a way that makes the remaining steps wrong, e.g. a \
         dialog, error, login wall or a different app appeared?",
    )
}

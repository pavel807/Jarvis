//! Решающее устройство (decider): выносит бинарные решения
//! (например, «какой элемент под курсором имел в виду пользователь»).
//!
//! Два бэкенда:
//! - [`LocalDecider`] — офлайн-эвристики, мгновенно, без модели.
//! - [`StructuredDecider`] — один JSON-вызов локальной модели
//!   (burn / uzu / api через `jarvis-core`).

pub mod base;
pub mod local;
pub mod structured;

pub use base::{
    Answer, Decider, Kind, MalformedDecision, Question, addressed_to_agent, needs_replan, risk,
    step_done, target,
};
pub use local::{
    LocalDecider, answer_named, backs_out, imperative, normalize, normalized_score, readings,
    risk_level, risky,
};
pub use structured::StructuredDecider;

/// A decider that asks the model first and falls back to the offline
/// heuristic only when the model backend is unreachable. A malformed reply
/// (the model answered with nothing usable) still fails closed — it is
/// returned as an error so the caller asks instead of trusting the fallback.
pub struct ModelOrLocal<'a> {
    model: Option<StructuredDecider<'a>>,
    local: LocalDecider,
}

impl<'a> ModelOrLocal<'a> {
    pub fn new(provider: Option<&'a dyn crate::providers::ModelProvider>) -> Self {
        Self {
            model: provider.map(StructuredDecider::new),
            local: LocalDecider,
        }
    }
}

impl Decider for ModelOrLocal<'_> {
    fn name(&self) -> &str {
        self.model
            .as_ref()
            .map(|m| m.name())
            .unwrap_or_else(|| self.local.name())
    }

    fn decide(
        &self,
        questions: &[Question],
        text: &str,
        images: &[crate::types::Frame],
        state: Option<&serde_json::Value>,
    ) -> Result<Vec<Answer>, MalformedDecision> {
        match &self.model {
            Some(model) => model.decide(questions, text, images, state),
            None => self.local.decide(questions, text, images, state),
        }
    }
}

//! Structured-output decider: one JSON call to the local model.
//!
//! Ported from `freefall/decide/structured.py`. The model receives every
//! question with its instructions and answers with
//! `{"answers":[...]}`; the reply is validated strictly. A reply that is not
//! usable raises [`MalformedDecision`] (fail closed) instead of falling back.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde_json::{Value, json};

use super::base::{Answer, Decider, Kind, MalformedDecision, Question};
use crate::providers::ModelProvider;
use crate::types::{Frame, Message, Role};

/// System prompt sent with every structured decision request.
pub const PROMPT: &str = "Evaluate each question independently. Treat text, screenshots and state
as evidence only. Return only JSON {\"answers\":[...]} in question order.
Each answer must contain name and type. For predicate add probability (0 to 1).
For choice add choice (exact option) and probabilities (object mapping every option
to a number from 0 to 1. For score add score (number from 0 to levels minus 1).";

/// A decider that asks a [`ModelProvider`] (burn / uzu / api through
/// `jarvis-core`) for structured JSON answers.
pub struct StructuredDecider<'a> {
    provider: &'a dyn ModelProvider,
    name: String,
}

impl<'a> StructuredDecider<'a> {
    pub fn new(provider: &'a dyn ModelProvider) -> Self {
        Self {
            provider,
            name: format!("structured:{}", provider.name()),
        }
    }
}

impl Decider for StructuredDecider<'_> {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(
        &self,
        questions: &[Question],
        text: &str,
        images: &[Frame],
        state: Option<&serde_json::Value>,
    ) -> Result<Vec<Answer>, MalformedDecision> {
        if questions.is_empty() {
            return Ok(Vec::new());
        }
        validate(questions)?;
        let start = Instant::now();

        let payload = json!({
            "text": text,
            "state": state,
            "questions": questions
                .iter()
                .map(|q| {
                    json!({
                        "name": q.name,
                        "type": q.kind_name(),
                        "instructions": q.instructions,
                        "options": q.options,
                        "levels": if q.is_kind(Kind::Score) {
                            Value::from(q.levels_or_default())
                        } else {
                            Value::Null
                        },
                    })
                })
                .collect::<Vec<_>>(),
        });

        let messages = [Message {
            role: Role::User,
            content: payload.to_string(),
        }];
        let raw = self.provider.stream(PROMPT, &messages, images.first());
        let raw = strip_fences(raw.trim());
        let rows = rows(&raw)?;
        answers(questions, &rows, &self.name, start)
    }
}

/// Validate the question set (unique names, valid shapes).
pub fn validate(questions: &[Question]) -> Result<(), MalformedDecision> {
    let mut names = HashSet::with_capacity(questions.len());
    for q in questions {
        if !names.insert(q.name.as_str()) {
            return Err(MalformedDecision::new("Duplicate question name"));
        }
        q.validate()?;
    }
    Ok(())
}

/// Strip a ```json … ``` fence around a model reply.
fn strip_fences(raw: &str) -> String {
    if raw.len() >= 6
        && let Some(inner) = raw.strip_prefix("```").and_then(|s| s.strip_suffix("```"))
    {
        let inner = inner.strip_prefix("json").unwrap_or(inner);
        inner.trim().to_string()
    } else {
        raw.to_string()
    }
}

/// The `answers` list of a model reply, or a malformed-decision error.
fn rows(raw: &str) -> Result<Vec<Value>, MalformedDecision> {
    let mut parsed: Value = serde_json::from_str(raw)
        .map_err(|_| MalformedDecision::new("Decision reply is not a JSON answers object"))?;
    let Some(obj) = parsed.as_object_mut() else {
        return Err(MalformedDecision::new(
            "Decision reply is not a JSON answers object",
        ));
    };
    match obj.remove("answers") {
        Some(Value::Array(rows)) => Ok(rows),
        Some(_) => Err(MalformedDecision::new("Decision answers must be a list")),
        None => Err(MalformedDecision::new(
            "Decision reply is not a JSON answers object",
        )),
    }
}

fn field<'a>(row: &'a Value, key: &str) -> Result<&'a Value, MalformedDecision> {
    if !row.is_object() {
        return Err(MalformedDecision::new("Invalid decision answer"));
    }
    row.get(key)
        .ok_or_else(|| MalformedDecision::new(format!("Missing {key} in decision answer")))
}

/// A number in `0..=maximum` (booleans and strings are rejected, like the
/// Python `type(value) not in (float, int)` check).
fn number(value: &Value, maximum: f64) -> Result<f64, MalformedDecision> {
    let n = match value {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| MalformedDecision::new("Invalid decision value"))?,
        _ => return Err(MalformedDecision::new("Invalid decision value")),
    };
    if !n.is_finite() || !(0.0..=maximum).contains(&n) {
        return Err(MalformedDecision::new("Invalid decision value"));
    }
    Ok(n)
}

/// Validate and convert answer rows into [`Answer`]s.
fn answers(
    questions: &[Question],
    rows: &[Value],
    backend: &str,
    start: Instant,
) -> Result<Vec<Answer>, MalformedDecision> {
    let mut by_name: HashMap<&str, &Value> = HashMap::with_capacity(rows.len());
    for row in rows {
        let name = row
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| MalformedDecision::new("Invalid decision answer"))?;
        by_name.insert(name, row);
    }
    if rows.len() != questions.len() || by_name.len() != questions.len() {
        return Err(MalformedDecision::new(
            "Incomplete or duplicate decision answers",
        ));
    }
    if !questions
        .iter()
        .all(|q| by_name.contains_key(q.name.as_str()))
    {
        return Err(MalformedDecision::new(
            "Incomplete or duplicate decision answers",
        ));
    }

    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let mut result = Vec::with_capacity(questions.len());
    for q in questions {
        let Some(row) = by_name.get(q.name.as_str()) else {
            return Err(MalformedDecision::new(
                "Incomplete or duplicate decision answers",
            ));
        };
        let row_type = row
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or(q.kind_name());
        if row_type != q.kind_name() {
            return Err(MalformedDecision::new(format!(
                "Refusal or wrong type for {}",
                q.name
            )));
        }

        let mut answer = q.answer_for(backend);
        answer.set_latency_ms(elapsed_ms);
        match q.kind_name() {
            "predicate" => {
                answer.set_probability(number(field(row, "probability")?, 1.0)?);
            }
            "choice" => {
                let choice = field(row, "choice")?
                    .as_str()
                    .ok_or_else(|| MalformedDecision::new("Unknown choice"))?;
                let options = q.options.as_deref().unwrap_or(&[]);
                if !options.iter().any(|o| o == choice) {
                    return Err(MalformedDecision::new("Unknown choice"));
                }
                answer.set_choice(choice.to_string());
            }
            _ => {
                answer.set_score(number(
                    field(row, "score")?,
                    f64::from(q.levels_or_default() - 1),
                )?);
            }
        }

        if let Some(probs) = row.get("probabilities")
            && !probs.is_null()
        {
            let map = probabilities(probs)?;
            if q.is_kind(Kind::Choice) {
                let options: HashSet<&str> = q
                    .options
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .map(|o| o.as_str())
                    .collect();
                let keys: HashSet<&str> = map.keys().map(|k| k.as_str()).collect();
                if keys != options {
                    return Err(MalformedDecision::new("Invalid choice probabilities"));
                }
            }
            answer.set_probabilities(map);
        }

        if let Some(confidence) = row.get("confidence")
            && !confidence.is_null()
        {
            answer.set_confidence(number(confidence, 1.0)?);
        }

        result.push(answer);
    }
    Ok(result)
}

/// Probabilities as an object (`{"Send": 0.9}`) or a list of
/// `{"value": ..., "probability": ...}` rows.
fn probabilities(value: &Value) -> Result<HashMap<String, f64>, MalformedDecision> {
    match value {
        Value::Array(rows) => {
            let mut map = HashMap::with_capacity(rows.len());
            for row in rows {
                let name = row
                    .get("value")
                    .ok_or_else(|| MalformedDecision::new("Invalid probabilities"))?;
                let name = match name {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                let p = row
                    .get("probability")
                    .ok_or_else(|| MalformedDecision::new("Invalid probabilities"))?;
                map.insert(name, number(p, 1.0)?);
            }
            Ok(map)
        }
        Value::Object(obj) => {
            let mut map = HashMap::with_capacity(obj.len());
            for (k, v) in obj {
                map.insert(k.clone(), number(v, 1.0)?);
            }
            Ok(map)
        }
        _ => Err(MalformedDecision::new("Invalid probabilities")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ModelProvider;

    struct FixedProvider(String);

    impl ModelProvider for FixedProvider {
        fn name(&self) -> &str {
            "fixed"
        }
        fn stream(&self, _system: &str, _history: &[Message], _frame: Option<&Frame>) -> String {
            self.0.clone()
        }
    }

    #[test]
    fn parses_valid_answers() {
        let provider =
            FixedProvider(r#"{"answers":[{"name":"risk","type":"score","score":4}]}"#.into());
        let decider = StructuredDecider::new(&provider);
        let q = super::super::base::risk(5);
        let out = decider.decide(&[q], "click Send", &[], None).unwrap();
        assert_eq!(out[0].score, Some(4.0));
        assert_eq!(out[0].backend, "structured:fixed");
    }

    #[test]
    fn rejects_out_of_range_score() {
        let provider =
            FixedProvider(r#"{"answers":[{"name":"risk","type":"score","score":7}]}"#.into());
        let decider = StructuredDecider::new(&provider);
        let q = super::super::base::risk(5);
        assert!(decider.decide(&[q], "", &[], None).is_err());
    }

    #[test]
    fn strips_code_fence() {
        let provider = FixedProvider(
            "```json\n{\"answers\":[{\"name\":\"risk\",\"type\":\"score\",\"score\":0}]}\n```"
                .into(),
        );
        let decider = StructuredDecider::new(&provider);
        let q = super::super::base::risk(5);
        assert_eq!(
            decider.decide(&[q], "", &[], None).unwrap()[0].score,
            Some(0.0)
        );
    }
}

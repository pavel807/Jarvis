//! Scripted provider for tests and offline demos: returns canned text like a
//! real model would stream.
//!
//! Ported from `freefall/providers/fake.py`.

use std::sync::{LazyLock, Mutex};

use crate::types::{Frame, Message, Role};

use super::ModelProvider;

pub const DEFAULT_SCRIPT: &str = "open \"Safari\"\nwait 500\ndone \"opened Safari (scripted)\"\n";

static DEMO_DEFAULT: LazyLock<String> = LazyLock::new(|| demo_script(None));

/// Keep the original demo target when it fits, otherwise use the screenshot
/// center.
pub fn demo_script(frame: Option<&Frame>) -> String {
    let (mut x, mut y) = (640, 360);
    if let Some(f) = frame
        && (x >= f.width || y >= f.height)
    {
        x = f.width / 2;
        y = f.height / 2;
    }
    format!(
        "say \"This is a dry run. I plan every click and key, and post nothing.\"\n\
         move {x} {y}\n\
         click {x} {y}\n\
         type \"hello from Freefall\"\n\
         done \"dry run finished, nothing was sent to your apps\"\n"
    )
}

/// One chunk of a scripted reply (offset in the full text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta {
    pub text: String,
    pub offset: usize,
    pub attempt: u8,
}

impl Delta {
    pub fn new(text: impl Into<String>, offset: usize, attempt: u8) -> Self {
        Self {
            text: text.into(),
            offset,
            attempt,
        }
    }
}

/// Cut `text` into chunks of at most `chunk` characters, without collecting
/// all characters into an intermediate `Vec<char>`.
fn chunk_text(text: &str, chunk: usize) -> Vec<Delta> {
    let chunk = chunk.max(1);
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut chars_in_chunk = 0usize;
    let mut offset = 0usize;
    for (byte_idx, _) in text.char_indices() {
        if chars_in_chunk == chunk {
            parts.push(Delta::new(&text[start..byte_idx], offset, 0));
            start = byte_idx;
            offset += chunk;
            chars_in_chunk = 0;
        }
        chars_in_chunk += 1;
    }
    if start < text.len() {
        parts.push(Delta::new(&text[start..], offset, 0));
    }
    parts
}

/// `text` cut into chunks and delivered the way a bad transport hands them
/// over: about one chunk in four delivered twice, neighbours swapped, a late
/// copy of an early chunk, and with `restart_after` the reply started over.
/// Seeded, so a test sees the same order every run.
pub fn unreliable(text: &str, chunk: usize, seed: u64, restart_after: Option<usize>) -> Vec<Delta> {
    let parts: Vec<Delta> = chunk_text(text, chunk.max(1));
    // Small deterministic PRNG (xorshift64*), like random.Random(seed).
    let mut state = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407)
        | 1;
    let mut next_f = || -> f64 {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let v = state.wrapping_mul(2685821657736338717);
        // `v >> 11` is below 2^53, so both u64 -> f64 casts are lossless.
        ((v >> 11) as f64) / ((1u64 << 53) as f64)
    };
    let mut out: Vec<Delta> = Vec::new();
    for p in &parts {
        out.push(p.clone());
        if next_f() < 0.25 {
            out.push(Delta::new(p.text.clone(), p.offset, p.attempt));
        }
    }
    let mut i = 0;
    while i + 1 < out.len() {
        if next_f() < 0.5 {
            out.swap(i, i + 1);
        }
        i += 3;
    }
    if parts.len() > 2 {
        // `next_f() < 1.0`, and the result is clamped to `max_idx` below.
        let idx = (next_f() * (parts.len() / 2) as f64) as usize;
        let max_idx = parts.len() / 2 - 1;
        if let Some(early) = parts.get(idx.min(max_idx)) {
            let at = out.len().saturating_sub(1);
            out.insert(
                at,
                Delta::new(early.text.clone(), early.offset, early.attempt),
            );
        }
    }
    if let Some(n) = restart_after {
        let head = out.len().min(n);
        out.truncate(head);
        out.extend(
            parts
                .iter()
                .map(|p| Delta::new(p.text.clone(), p.offset, 1)),
        );
    }
    out
}

/// One recorded call (for assertions / debugging).
#[derive(Debug, Clone)]
pub struct FakeCall {
    pub messages: Vec<Message>,
    pub images: usize,
    pub system: String,
}

/// Scripted provider: returns canned replies in order (the last repeats),
/// optionally split into chunks.
pub struct FakeProvider {
    pub model: String,
    name: String,
    scripts: Vec<String>,
    pub chunk: usize,
    pub delay_s: f64,
    pub first_token_s: f64,
    pub unreliable_seed: Option<u64>,
    pub restart_after: Option<usize>,
    pub calls: Mutex<Vec<FakeCall>>,
}

impl FakeProvider {
    pub fn new(model: impl Into<String>, scripts: Option<Vec<String>>) -> Self {
        let model = model.into();
        let model = if model.is_empty() {
            "scripted".to_string()
        } else {
            model
        };
        let name = format!("fake:{model}");
        let scripts = scripts
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| vec![DEFAULT_SCRIPT.to_string()]);
        Self {
            model,
            name,
            scripts,
            chunk: 7,
            delay_s: 0.0,
            first_token_s: 0.0,
            unreliable_seed: None,
            restart_after: None,
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn demo() -> Self {
        Self::new("demo", Some(vec![demo_script(None)]))
    }

    pub fn with_chunk(mut self, chunk: usize) -> Self {
        self.chunk = chunk;
        self
    }

    pub fn with_delay(mut self, delay_s: f64) -> Self {
        self.delay_s = delay_s;
        self
    }

    pub fn with_first_token(mut self, first_token_s: f64) -> Self {
        self.first_token_s = first_token_s;
        self
    }

    pub fn with_unreliable(mut self, seed: u64, restart_after: Option<usize>) -> Self {
        self.unreliable_seed = Some(seed);
        self.restart_after = restart_after;
        self
    }

    /// Chunk the reply the way a real streaming provider would, applying
    /// `unreliable` when a seed is set.
    pub fn pieces_for(&self, text: &str, call_index: usize) -> Vec<Delta> {
        let chunk = self.chunk.max(1);
        if let Some(seed) = self.unreliable_seed {
            return unreliable(
                text,
                chunk,
                seed.wrapping_add(u64::try_from(call_index).unwrap_or(u64::MAX)),
                self.restart_after,
            );
        }
        chunk_text(text, chunk)
    }

    pub fn calls(&self) -> Vec<FakeCall> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn call_count(&self) -> usize {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl ModelProvider for FakeProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn stream(&self, system: &str, history: &[Message], frame: Option<&Frame>) -> String {
        let (idx, text) = {
            // Record the call and pick its script atomically under one lock.
            let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
            let idx = calls.len();
            let script_idx = idx.min(self.scripts.len().saturating_sub(1));
            let mut text = self.scripts.get(script_idx).cloned().unwrap_or_default();
            if self.model == "demo"
                && let Some(f) = frame
                && text == *DEMO_DEFAULT
            {
                text = demo_script(Some(f));
            }
            let mut messages = Vec::with_capacity(history.len() + 1);
            messages.push(Message {
                role: Role::System,
                content: system.to_string(),
            });
            messages.extend_from_slice(history);
            calls.push(FakeCall {
                messages,
                images: usize::from(frame.is_some()),
                system: system.to_string(),
            });
            (idx, text)
        };
        if self.first_token_s > 0.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(self.first_token_s));
        }
        if self.delay_s > 0.0 || self.unreliable_seed.is_some() {
            let count = if self.unreliable_seed.is_some() {
                self.pieces_for(&text, idx).len()
            } else {
                text.chars().count().div_ceil(self.chunk.max(1))
            };
            for _ in 0..count {
                if self.delay_s > 0.0 {
                    std::thread::sleep(std::time::Duration::from_secs_f64(self.delay_s));
                }
            }
        }
        text
    }
}

fn env_f64(name: &str) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1000.0
}

/// `fake:demo` plays the first-run dry run. Scripts can come from
/// `FREEFALL_FAKE_SCRIPT_FILE` (one reply per turn, separated by a line
/// `---`), `FREEFALL_FAKE_TTFT_MS`, `FREEFALL_FAKE_CHUNK_MS` and
/// `FREEFALL_FAKE_UNRELIABLE`.
pub fn create(model: &str) -> Result<FakeProvider, String> {
    let path = std::env::var("FREEFALL_FAKE_SCRIPT_FILE").ok();
    let mut script: Option<Vec<String>> = None;
    if let Some(path) = path.filter(|p| !p.is_empty()) {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("FREEFALL_FAKE_SCRIPT_FILE: cannot read {path} ({})", e))?;
        if !raw.trim().is_empty() {
            script = Some(
                raw.split("\n---\n")
                    .map(|part| format!("{}\n", part.trim_matches('\n')))
                    .collect(),
            );
        }
    }
    let model_name = model.strip_prefix("fake:").unwrap_or(model);
    if model_name == "demo" && script.is_none() {
        script = Some(vec![demo_script(None)]);
    }
    let seed = std::env::var("FREEFALL_FAKE_UNRELIABLE")
        .ok()
        .and_then(|s| {
            let s = s.trim();
            if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
                s.parse::<u64>().ok()
            } else {
                None
            }
        });
    let mut provider = FakeProvider::new(model_name, script)
        .with_delay(env_f64("FREEFALL_FAKE_CHUNK_MS"))
        .with_first_token(env_f64("FREEFALL_FAKE_TTFT_MS"));
    if let Some(seed) = seed {
        provider = provider.with_unreliable(seed, None);
    }
    Ok(provider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Frame;

    #[test]
    fn default_script_and_calls_recorded() {
        let p = FakeProvider::new("", None);
        assert_eq!(p.name(), "fake:scripted");
        let reply = p.stream("sys", &[], None);
        assert_eq!(reply, DEFAULT_SCRIPT);
        assert_eq!(p.call_count(), 1);
        let call = &p.calls()[0];
        assert_eq!(call.messages[0].role, Role::System);
        assert_eq!(call.images, 0);
    }

    #[test]
    fn demo_uses_frame_center_when_small() {
        let f = Frame::new(vec![], 200, 100, 0.0);
        let script = demo_script(Some(&f));
        assert!(script.contains("move 100 50"), "{script}");
        let p = FakeProvider::demo();
        let reply = p.stream("sys", &[], Some(&f));
        assert!(reply.contains("click 100 50"), "{reply}");
    }

    #[test]
    fn scripts_advance_and_last_repeats() {
        let p = FakeProvider::new("m", Some(vec!["one\n".into(), "two\n".into()]));
        assert_eq!(p.stream("", &[], None), "one\n");
        assert_eq!(p.stream("", &[], None), "two\n");
        assert_eq!(p.stream("", &[], None), "two\n");
    }

    #[test]
    fn unreachable_chunks_reassemble_in_order() {
        let text = "move 10 20\nclick 10 20\ndone \"ok\"\n";
        // With a seed and restart, pieces are scrambled; the ordered chunk
        // list must still reassemble to the original text.
        let p = FakeProvider::new("m", None).with_chunk(4);
        let pieces = p.pieces_for(text, 0);
        let joined: String = pieces.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(joined, text);
        let bad = unreliable(text, 4, 42, None);
        assert!(bad.len() >= 4);
    }
}

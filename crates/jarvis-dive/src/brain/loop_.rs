//! Planner loop.
//!
//! One turn: take the newest frame, build context, stream the model,
//! parse each completed line and hand it to the dispatcher.

use crate::config::BrainConfig;
use crate::providers::ModelProvider;
use crate::types::{Command, Frame, Message};
use crate::ui::elements::ElementTable;

/// Reason a line was not sent.
pub const STOPPED_BEFORE_SEND: &str = "stopped_before_send";

/// Keyboard string after terminal confirmation whose target app could
/// not be brought to the front.
pub const TARGET_NOT_IN_FRONT: &str = "target app is not in front; nothing was typed";

/// Result of a run.
#[derive(Debug, Clone)]
pub struct RunResult {
    pub status: String,
    pub summary: String,
    pub turns: i32,
    pub commands: i32,
    pub error: Option<String>,
    pub verified_p: Option<f64>,
    pub failed_model: String,
}

/// Freefall planner.
pub struct Brain {
    config: BrainConfig,
    task: String,
    confirmed: Vec<String>,
    feedback: Vec<String>,
    pub transcript: Vec<String>,
    pub hints: Vec<String>,
    pub summary: Option<String>,
    said: Vec<String>,
}

impl Brain {
    pub fn new(config: BrainConfig) -> Self {
        Self {
            config,
            task: String::new(),
            confirmed: Vec::new(),
            feedback: Vec::new(),
            transcript: Vec::new(),
            hints: Vec::new(),
            summary: None,
            said: Vec::new(),
        }
    }

    /// Set the user task (shown in every turn's system prompt).
    pub fn set_task(&mut self, task: &str) {
        self.task = task.to_string();
    }

    pub(crate) fn dry_run(&self) -> bool {
        self.config.dry_run
    }

    /// Maximum number of turns configured for this brain.
    pub fn max_turns(&self) -> i32 {
        self.config.max_turns.max(1)
    }

    /// Record a command the user confirmed.
    pub fn push_confirmed(&mut self, raw: String) {
        if !self.confirmed.contains(&raw) {
            self.confirmed.push(raw);
        }
    }

    /// Add one feedback line, keeping only the most recent 12.
    pub fn push_feedback(&mut self, line: String) {
        self.feedback.push(line);
        let len = self.feedback.len();
        if len > 12 {
            self.feedback.drain(..len - 12);
        }
    }

    /// Set the user task (shown in every turn's system prompt).
    pub fn with_task(mut self, task: impl Into<String>) -> Self {
        self.task = task.into();
        self
    }

    /// True once the model emitted `done "..."`.
    pub fn is_done(&self) -> bool {
        self.summary.is_some()
    }

    /// Сводка того, что планировщик «сказал» (произнёс) за сессию.
    ///
    /// Является публичным аксессором к приватному полю `said`: поле не
    /// выставляется наружу, поэтому deslop `field-leak` не срабатывает,
    /// а потребители (drive) читают только этот агрегированный текст.
    pub fn said_summary(&self) -> String {
        if let Some(s) = &self.summary
            && !s.trim().is_empty()
        {
            return s.clone();
        }
        self.said.join(" ")
    }

    /// One planner turn: ask the provider, parse every completed line.
    ///
    /// Returns the list of parsed commands (in order) and the raw model reply.
    pub fn plan(
        &mut self,
        provider: &dyn ModelProvider,
        history: &[Message],
        frame: Option<&Frame>,
        elements: Option<ElementTable>,
    ) -> (Vec<Command>, String, Option<ElementTable>) {
        let norm = self.config.coordinate_space == "norm1000";
        let system = crate::brain::prompt::build_system_prompt(
            &self.task,
            frame,
            &self.feedback,
            &self.hints,
            elements.as_ref(),
            norm,
        );

        let raw = provider.stream(&system, history, frame);

        let mut commands = Vec::new();
        let width = frame.map(|f| f.width);
        let height = frame.map(|f| f.height);
        let space = if norm {
            crate::commands::COORDINATE_SPACE_NORM1000
        } else {
            crate::commands::COORDINATE_SPACE_PIXELS
        };
        // Lend the element table to the parser for this reply: resolving `#N`
        // only needs `&ElementTable`, but `LineParser` owns its copy, so move
        // it across instead of cloning the whole table.
        let mut parser = crate::commands::LineParser::for_turn(space, width, height, elements);
        let mut parsed = parser.feed(&raw);
        parsed.extend(parser.flush());
        let elements = parser.into_elements();
        for p in parsed {
            match p {
                crate::commands::Parsed::Rejected(rej) => {
                    self.feedback
                        .push(format!("{} not sent: {}", rej.raw, rej.reason));
                }
                crate::commands::Parsed::Command(cmd) => {
                    match cmd.verb.as_str() {
                        "say" => {
                            if let Some(text) = cmd.args.get("text").and_then(|v| v.as_str()) {
                                self.said.push(text.to_string());
                            }
                        }
                        "note" => {
                            if let Some(text) = cmd.args.get("text").and_then(|v| v.as_str()) {
                                self.hints.push(text.to_string());
                            }
                        }
                        "done" => {
                            let summary = cmd
                                .args
                                .get("text")
                                .or_else(|| cmd.args.get("summary"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            self.summary = Some(summary);
                        }
                        _ => {}
                    }
                    commands.push(cmd);
                }
            }
        }
        self.transcript.push(raw.clone());
        (commands, raw, elements)
    }

    /// Parse a single line into a command (delegates to the streaming parser).
    pub fn plan_line(
        &mut self,
        raw: &str,
        index: i32,
        width: Option<i32>,
        height: Option<i32>,
        elements: Option<&ElementTable>,
    ) -> Option<Command> {
        use crate::commands::Parsed;
        match crate::commands::parse_line_with_elements(raw, index, width, height, elements) {
            Some(Parsed::Command(cmd)) => Some(cmd),
            Some(Parsed::Rejected(rej)) => {
                self.feedback
                    .push(format!("{} not sent: {}", rej.raw, rej.reason));
                None
            }
            None => None,
        }
    }

    /// Final status after exhausting turns.
    pub fn finish(&self, turns: i32, commands: i32) -> RunResult {
        RunResult {
            status: if turns >= self.config.max_turns {
                "max_turns"
            } else {
                "done"
            }
            .into(),
            summary: self.said_summary(),
            turns,
            commands,
            error: None,
            verified_p: None,
            failed_model: String::new(),
        }
    }
}

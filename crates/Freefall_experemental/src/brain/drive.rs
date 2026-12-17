//! Drive loop: the agentic cycle that makes the model control the screen.
//!
//! Mirrors `freefall/live/agent.py` (LiveAgent) and `freefall/brain/loop.py`.
//! One turn:
//!   1. capture newest frame (change-gated)
//!   2. build context (system prompt + task + history + feedback + frame)
//!   3. stream the model → parse every completed line into a `Command`
//!   4. safety gate: rules + decider risk score (model or local fallback)
//!   5. dispatch `Command` to a `CommandSink` (real OS events)
//!   6. feed results back and repeat until `done` or `max_turns` is hit.
//!
//! This is the "network model → screen" bridge: the model never touches the
//! OS; it only emits lines, and this loop turns them into actions.

use crate::act::executor::CommandSink;
use crate::brain::loop_::{Brain, STOPPED_BEFORE_SEND};
use crate::capture::screen::FrameSource;
use crate::decide::Decider;
use crate::providers::ModelProvider;
use crate::safety::gate::{SafetyGate, Verdict};
use crate::types::{Command, Frame, Message, Role};

/// Outcome of one drive run.
#[derive(Debug, Clone)]
pub struct DriveResult {
    pub status: String,
    pub turns: i32,
    pub commands: i32,
    pub denied: i32,
    pub summary: String,
}

/// The drive loop.
pub struct Drive<'a> {
    brain: Brain,
    provider: &'a dyn ModelProvider,
    sink: &'a mut dyn CommandSink,
    gate: SafetyGate,
    /// Risk decider; `None` means the gate uses the offline heuristic.
    decider: Option<&'a dyn Decider>,
    history: Vec<Message>,
    task: String,
    /// When false, commands the gate marks as `Ask` are skipped instead of
    /// being auto-confirmed (the experimental default is true).
    auto_confirm: bool,
    denied: i32,
    /// Pause between turns so the screen can settle (milliseconds).
    turn_delay_ms: u64,
    /// Accessibility table for the current turn (if the host has one).
    elements: Option<crate::ui::elements::ElementTable>,
}







impl<'a> Drive<'a> {
    pub fn new(
        brain: Brain,
        provider: &'a dyn ModelProvider,
        sink: &'a mut dyn CommandSink,
    ) -> Self {
        Self {
            brain,
            provider,
            sink,
            gate: SafetyGate::new(),
            decider: None,
            history: Vec::new(),
            task: String::new(),
            auto_confirm: true,
            denied: 0,
            turn_delay_ms: 150,
            elements: None,
        }
    }

    /// Set the accessibility element table for the next turn.

    /// Attach a decider for risk scoring.
    pub fn with_decider(mut self, decider: &'a dyn Decider) -> Self {
        self.decider = Some(decider);
        self
    }

    /// Skip (rather than auto-confirm) commands that need confirmation.
    pub fn with_confirmations_required(mut self) -> Self {
        self.auto_confirm = false;
        self
    }

    /// Run one turn: capture → stream → parse → gate → dispatch.
    pub fn turn(&mut self, frame: Option<&Frame>) -> Vec<Command> {
        // Move the table into the brain for this turn instead of cloning it;
        // `Brain::plan` moves it into the parser and back without copying.
        let elements = self.elements.take();
        let (commands, raw, elements) = self
            .brain
            .plan(self.provider, &self.history, frame, elements);
        self.elements = elements;

        if !raw.trim().is_empty() {
            self.history.push(Message {
                role: Role::Assistant,
                content: raw,
            });
        }

        let mut dispatched = Vec::with_capacity(commands.len());
        let mut results: Vec<String> = Vec::with_capacity(commands.len());
        for cmd in commands {
            let (verdict, report) = self.gate.assess_full(
                &cmd,
                self.decider,
                frame,
                &self.task,
            );
            match verdict {
                Verdict::Deny => {
                    self.denied += 1;
                    results.push(format!(
                        "{}: denied by the safety gate (not sent)",
                        cmd.raw
                    ));
                    self.brain.push_feedback(format!(
                        "{} was denied by the safety gate; it was not sent",
                        cmd.raw
                    ));
                }
                Verdict::Ask if !self.auto_confirm => {
                    self.brain.push_feedback(format!(
                        "{} needs confirmation; it was not sent",
                        cmd.raw
                    ));
                    results.push(format!(
                        "{}: {STOPPED_BEFORE_SEND} (needs confirmation, risk {:.2})",
                        cmd.raw,
                        report.score.unwrap_or(0.0)
                    ));
                }
                Verdict::Ask => {
                    let result = self.sink.execute(&cmd, frame);
                    let risk = report.score.unwrap_or(0.0);
                    self.brain.push_confirmed(cmd.raw.clone());
                    self.brain.push_feedback(format!(
                        "{} (confirmed, risk {risk:.2}): {}",
                        cmd.raw, result.message
                    ));
                    results.push(format!(
                        "{} (ok={}): {}",
                        cmd.raw, result.ok, result.message
                    ));
                    dispatched.push(cmd);
                }
                Verdict::Allow => {
                    let result = self.sink.execute(&cmd, frame);
                    self.brain
                        .push_feedback(format!("{}: {}", cmd.raw, result.message));
                    results.push(format!(
                        "{} (ok={}): {}",
                        cmd.raw, result.ok, result.message
                    ));
                    dispatched.push(cmd);
                }
            }
        }

        if !results.is_empty() {
            self.history.push(Message {
                role: Role::User,
                content: format!("Results:\n{}", results.join("\n")),
            });
        }
        dispatched
    }

    /// Run the full loop until `done` or `max_turns`.
    pub fn run(&mut self, frame_source: &dyn FrameSource) -> DriveResult {
        let max = self.brain.max_turns();
        let mut total_commands: i32 = 0;

        for turn in 0..max {
            let frame = frame_source.newest();
            let commands = self.turn(frame.as_ref());
            total_commands = total_commands.saturating_add(
                i32::try_from(commands.len()).unwrap_or(i32::MAX),
            );

            if self.brain.is_done() {
                return DriveResult {
                    status: "done".into(),
                    turns: turn + 1,
                    commands: total_commands,
                    denied: self.denied,
                    summary: self.brain.said_summary(),
                };
            }

            if turn + 1 < max && self.turn_delay_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(self.turn_delay_ms));
            }
        }

        DriveResult {
            status: "max_turns".into(),
            turns: max,
            commands: total_commands,
            denied: self.denied,
            summary: self.brain.said_summary(),
        }
    }

    /// Set the task and start the conversation with it.
    pub fn start_task(&mut self, task: &str) {
        self.task = task.to_string();
        self.brain.set_task(task);
        self.history.clear();
        self.history.push(Message {
            role: Role::User,
            content: task.to_string(),
        });
    }

    /// Pause between turns (milliseconds), clamped to one minute.
    pub fn set_turn_delay_ms(&mut self, ms: u64) {
        self.turn_delay_ms = ms.min(60_000);
    }

    /// Attach an accessibility element table for the next turn.
    pub fn set_elements(&mut self, table: crate::ui::elements::ElementTable) {
        self.elements = if table.is_empty() { None } else { Some(table) };
    }

    /// Conversation history formatted for printing.
    pub fn history_lines(&self) -> Vec<String> {
        self.history
            .iter()
            .map(|msg| {
                let role = msg.role.as_str();
                format!("  [{role}] {}", msg.content.replace('\n', " ⏎ "))
            })
            .collect()
    }
}

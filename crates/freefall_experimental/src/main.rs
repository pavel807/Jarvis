//! Freefall binary (experimental): offline dry-run demo, parser and icon
//! inspection. Real model runs go through `jarvis-core`'s experimental
//! `freefall_agent` feature, which implements [`ModelProvider`] over the
//! local LLM engine.
//!
//! Run: `cargo run -p freefall --features freefall --bin freefall`

#![cfg(feature = "freefall")]

use std::sync::atomic::{AtomicUsize, Ordering};

use freefall::act::executor::NopSink;
use freefall::brain::drive::Drive;
use freefall::brain::Brain;
use freefall::capture::screen::FrameSource;
use freefall::config::BrainConfig;
use freefall::providers::{FakeProvider, ModelProvider};
use freefall::types::{Frame, Role};
use freefall::ui::elements::parse_table;

struct StaticSource {
    frames: Vec<Frame>,
    calls: AtomicUsize,
}

impl StaticSource {
    fn new(frames: Vec<Frame>) -> Self {
        Self {
            frames,
            calls: AtomicUsize::new(0),
        }
    }
}

impl FrameSource for StaticSource {
    fn latest(&self, n: usize) -> Vec<Frame> {
        let end = self.frames.len();
        let start = end.saturating_sub(n);
        self.frames[start..].to_vec()
    }

    fn newest(&self) -> Option<Frame> {
        let i = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.frames.is_empty() {
            None
        } else {
            Some(self.frames[i.min(self.frames.len() - 1)].clone())
        }
    }
}

fn synthetic_frame(width: i32, height: i32, seq: i64) -> Frame {
    let mut f = Frame::new(Vec::new(), width, height, 0.0);
    f.seq = seq;
    f.label = "synthetic".into();
    f
}

fn run_demo(task: &str, scripts: Option<Vec<String>>) {
    let frame = synthetic_frame(1280, 720, 1);
    let source = StaticSource::new(vec![frame]);
    let provider = match scripts {
        Some(s) => FakeProvider::new("scripted", Some(s)),
        None => FakeProvider::demo(),
    };
    println!("Freefall {} — offline dry run", freefall::VERSION);
    println!("Provider: {}", provider.name());

    let cfg = BrainConfig {
        dry_run: true,
        max_turns: 3,
        ..BrainConfig::default()
    };
    let mut sink = NopSink;
    let mut drive = Drive::new(Brain::new(cfg), &provider, &mut sink);
    drive.set_turn_delay_ms(0);
    drive.start_task(task);

    // Optional element table demo if FREEFALL_DEMO_ELEMENTS is set.
    if let Ok(raw) = std::env::var("FREEFALL_DEMO_ELEMENTS")
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
    {
        match parse_table(&v) {
            Ok(table) => {
                println!("Elements: {}", table.len());
                drive.set_elements(table);
            }
            Err(e) => eprintln!("bad element table: {e}"),
        }
    }

    let result = drive.run(&source);
    println!(
        "Status: {}  turns={}  commands={}  denied={}",
        result.status, result.turns, result.commands, result.denied
    );
    if !result.summary.is_empty() {
        println!("Summary: {}", result.summary);
    }
    println!("History:");
    for line in drive.history_lines() {
        println!("{line}");
    }
}

fn inspect_icons() {
    let icons = freefall::ui::svg::all_icons();
    println!("Icons: {}", icons.len());
    for (name, svg) in &icons {
        println!("  {name}: {} bytes", svg.len());
    }
}

fn parse_line_demo(line: &str) {
    let mut parser = freefall::commands::LineParser::new();
    match parser.parse_line(line, 0) {
        Some(cmd) => {
            println!("verb = {} args={} raw={}", cmd.verb, cmd.args, cmd.raw);
        }
        None => println!("(not a command: prose, comment or rejected — see stdout/stderr)"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("--version") | Some("-V") => {
            println!("freefall {}", freefall::VERSION);
        }
        Some("--icons") => inspect_icons(),
        Some("--parse") => {
            let line = args[1..].join(" ");
            parse_line_demo(&line);
        }
        Some("--task") => {
            let task = args[1..].join(" ");
            run_demo(&task, None);
        }
        Some("--script") => {
            let path = match args.get(1) {
                Some(p) => p,
                None => {
                    eprintln!("usage: freefall --script <file> [task]");
                    std::process::exit(2);
                }
            };
            let raw = match std::fs::read_to_string(path) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("cannot read {path}: {e}");
                    std::process::exit(1);
                }
            };
            let scripts: Vec<String> = raw
                .split("\n---\n")
                .map(|p| format!("{}\n", p.trim_matches('\n')))
                .collect();
            let task = if args.len() > 2 {
                args[2..].join(" ")
            } else {
                "Run the scripted task".into()
            };
            run_demo(&task, Some(scripts));
        }
        Some("--help") | Some("-h") | None => {
            println!("freefall {} — local computer-use agent", freefall::VERSION);
            println!("Usage: freefall [--icons | --parse <line> | --task <text> | --script <file> [task]]");
            println!("Real local-model runs: jarvis-core with feature `freefall_agent`.");
            println!("Set FREEFALL_DEMO_ELEMENTS to an ax.elements() JSON payload to demo #N commands.");
        }
        Some(other) => {
            eprintln!("unknown argument: {other} (try --help)");
            std::process::exit(2);
        }
    }
}

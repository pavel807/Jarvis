//! --run uses native local navigation, --task opens review, --demo and --script simulate.
#![cfg(feature = "freefall")]

use std::sync::atomic::{AtomicUsize, Ordering};

use jarvis_dive_exp::act::executor::NopSink;
use jarvis_dive_exp::brain::Brain;
use jarvis_dive_exp::brain::drive::Drive;
use jarvis_dive_exp::capture::screen::FrameSource;
use jarvis_dive_exp::config::BrainConfig;
use jarvis_dive_exp::providers::{FakeProvider, ModelProvider};
use jarvis_dive_exp::types::Frame;
use jarvis_dive_exp::ui::elements::parse_table;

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
    println!("Dive {} — offline dry run", jarvis_dive_exp::VERSION);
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
    let icons = jarvis_dive_exp::ui::svg::all_icons();
    println!("Icons: {}", icons.len());
    for (name, svg) in &icons {
        println!("  {name}: {} bytes", svg.len());
    }
}

fn parse_line_demo(line: &str) {
    let mut parser = jarvis_dive_exp::commands::LineParser::new();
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
            println!("freefall {}", jarvis_dive_exp::VERSION);
        }
        Some("--icons") => inspect_icons(),
        Some("--plan" | "--run" | "--inspect") => {
            if let Err(message) = navigation(&args) {
                eprintln!("{message}");
                std::process::exit(1)
            }
        }
        Some("--parse") => {
            let line = args[1..].join(" ");
            parse_line_demo(&line);
        }
        Some("--task") => {
            let task = args[1..].join(" ");
            let result = std::env::current_exe().and_then(|path| {
                let mut ui = path.with_file_name("jarvis-ui");
                if cfg!(windows) {
                    ui.set_extension("exe");
                }
                std::process::Command::new(ui)
                    .arg("--dive")
                    .arg(task)
                    .spawn()
            });
            if let Err(e) = result {
                eprintln!(
                    "Не удалось открыть jarvis-ui рядом с Dive. Соберите cargo build -p jarvis-ui. {e}"
                );
                std::process::exit(1)
            }
        }
        Some("--demo") => {
            run_demo(&args[1..].join(" "), None);
        }
        Some("--script") => {
            let path = match args.get(1) {
                Some(p) => p,
                None => {
                    eprintln!("usage: jarvis-dive_exp --script <file> [task]");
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
            println!(
                "jarvis-dive_exp {} — local computer-use agent",
                jarvis_dive_exp::VERSION
            );
            println!(
                "Usage: jarvis_dive_exp [--plan <text> | --run <text> | --inspect | --icons | --parse <line> | --task <text> | --demo <text> | --script <file> [task]]"
            );
            println!(
                "--plan prints the local plan. --run sends real input. --inspect checks the foreground app after 3s. --task opens the Jarvis desktop review panel. --script and --demo do not send input."
            );
            println!(
                "Set FREEFALL_DEMO_ELEMENTS to an ax.elements() JSON payload to demo #N commands."
            );
        }
        Some(other) => {
            eprintln!("unknown argument: {other} (try --help)");
            std::process::exit(2);
        }
    }
}

fn navigation(args: &[String]) -> Result<(), String> {
    use jarvis_dive_exp::drive;
    if args[0] == "--inspect" {
        #[cfg(any(windows, target_os = "macos"))]
        {
            use drive::Desktop;
            println!("Переключитесь в Телефон, Контакты или браузер. Снимок через 3 секунды.");
            std::thread::sleep(std::time::Duration::from_secs(3));
            let s = drive::Native::default().snapshot()?;
            let count = s
                .nodes
                .iter()
                .filter(|n| n.searchable() && (s.window.app != drive::App::Browser || n.web))
                .count();
            println!(
                "Окно {:?}, элементов {}, полей поиска {}, адрес доступен {}",
                s.window.app,
                s.nodes.len(),
                count,
                !s.url.is_empty()
            );
            return Ok(());
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        return Err("Для чтения окна нужна macOS или Windows.".into());
    }
    let plan = drive::parse(&args[1..].join(" "))
        .ok_or("Задача не распознана. Для ручного режима используйте --task.")??;
    if args[0] == "--plan" {
        println!("{plan:#?}");
        return Ok(());
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let result = drive::run(&mut drive::Native::default(), &plan, &|| false, &mut |s| {
            println!("{s}")
        })?;
        println!("{result}");
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err("Для исполнения нужна macOS или Windows.".into())
}

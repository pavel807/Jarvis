//! Exercise the real streaming backend and agent without a cloud account or a desktop session.
use anyhow::{Result, ensure};
use jarvis_core::{agent_loop, events::JarvisEvent, llm};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::Command,
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() != Some("--fixture") {
        let root = std::env::current_dir()?
            .join("target")
            .join(format!("desktop-audit-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let result = Command::new(std::env::current_exe()?)
            .arg("--fixture")
            .current_dir(&root)
            .env("JARVIS_HOME", &root)
            .env("JARVIS_DATA_DIR", &root)
            .env("NO_PROXY", "127.0.0.1")
            .status();
        std::fs::remove_dir_all(root)?;
        ensure!(result?.success(), "fixture failed");
        return Ok(());
    }
    for var in ["JARVIS_HOME", "JARVIS_DATA_DIR"] {
        ensure!(
            std::path::Path::new(&std::env::var(var)?).canonicalize()? == std::env::current_dir()?
        );
    }
    let server = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/v1", server.local_addr()?);
    let (tx, rx) = mpsc::channel::<&str>();
    let (sent, delivered) = mpsc::channel();
    thread::spawn(move || -> Result<()> {
        for stream in server.incoming() {
            let mut socket = stream?;
            socket.set_read_timeout(Some(Duration::from_secs(5)))?;
            let mut reader = BufReader::new(&socket);
            let mut request = String::new();
            reader.read_line(&mut request)?;
            let mut len = 0;
            for header in reader.by_ref().lines() {
                let line = header?;
                if line.is_empty() {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse::<usize>()?;
                }
            }
            ensure!(len < 2_000_000);
            reader.read_exact(&mut vec![0; len])?;
            let (kind, body) = if request.starts_with("GET /v1/models ") {
                (
                    "application/json",
                    r#"{"data":[{"id":"fixture"}]}"#.to_owned(),
                )
            } else {
                ensure!(request.starts_with("POST /v1/chat/completions "));
                let reply = rx.recv_timeout(Duration::from_secs(3))?;
                sent.send(reply)?;
                let chunk = serde_json::json!({"choices":[{"delta":{"content":reply},"finish_reason":"stop"}]});
                (
                    "text/event-stream",
                    format!("data: {chunk}\n\ndata: [DONE]\n\n"),
                )
            };
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )?;
        }
        Ok(())
    });
    llm::config::set_backend("api");
    llm::config::set_api_config("openai", &url, "synthetic", "fixture", "", "")?;
    let (events, log) = mpsc::channel();
    let (audio, _sink) = mpsc::channel();
    let shared = Arc::new(llm::SharedLlmState::new());
    *shared.engine.lock().unwrap() =
        Some(llm::LlmEngine::load(&std::env::current_dir()?, &events)?);
    shared.ready.store(true, Ordering::Release);
    shared.condvar.notify_all();
    for phrase in [
        "В этом окне доберись до разбивки расходов по кварталам",
        "В приложении Spotify, доберись до моих плейлистов",
    ] {
        jarvis_core::dive::start(phrase, audio.clone(), events.clone(), shared.clone())
            .expect("local route")
            .join()
            .unwrap();
        ensure!(log.try_iter().any(|e| matches!(e, JarvisEvent::ActionResult {ok:false,summary} if summary.contains("Всегда видеть экран"))), "local route missed permission gate");
    }
    let goal = "Доберись до сводки расходов по кварталам";
    for (prompt, replies, expected) in [
        (
            goal,
            vec![
                r#"<tool>{"name":"run_command","args":{"name":"absent_fixture"}}</tool>"#,
                r#"<tool>{"name":"ui_task","args":{}}</tool>"#,
            ],
            "выполнить задачу",
        ),
        (
            "Какие варианты здесь видны?",
            vec![r#"<tool>{"name":"ui_read","args":{}}</tool>"#],
            "Просмотр выключен",
        ),
        (
            "Какие варианты здесь видны?",
            vec![r#"<tool>{"name":"screen_read","args":{}}</tool>"#],
            "Просмотр выключен",
        ),
    ] {
        for &reply in &replies {
            tx.send(reply)?;
        }
        let job = agent_loop::ask(
            shared.clone(),
            llm::CHAT_SYSTEM_PROMPT,
            prompt.into(),
            Default::default(),
            audio.clone(),
            events.clone(),
            Default::default(),
        )
        .expect("agent thread");
        let start = Instant::now();
        while !job.is_finished() {
            ensure!(start.elapsed() < Duration::from_secs(15), "agent timeout");
            thread::sleep(Duration::from_millis(10));
        }
        job.join().unwrap();
        ensure!(
            delivered.try_iter().eq(replies),
            "unexpected request sequence"
        );
        let results: Vec<_> = log
            .try_iter()
            .filter_map(|event| match event {
                JarvisEvent::ActionResult { ok, summary } => Some((ok, summary)),
                _ => None,
            })
            .collect();
        ensure!(
            matches!(results.as_slice(), [(false, message)] if message.contains(expected)),
            "missing permission refusal: {expected}"
        );
    }
    for invalid in [
        r#"<tool>{"name":"ui_task","args":{"goal":"другая цель"}}</tool>"#,
        r#"<tool>{"name":"ui_task","args":{},"extra":1}</tool>"#,
        r#"<tool>{"name":"ui_task","args":{}}</tool><tool>{"name":"ui_task","args":{}}</tool>"#,
    ] {
        tx.send(invalid)?;
        tx.send("Уточните задачу.")?;
        let job = agent_loop::ask(
            shared.clone(),
            llm::CHAT_SYSTEM_PROMPT,
            goal.into(),
            Default::default(),
            audio.clone(),
            events.clone(),
            Default::default(),
        )
        .expect("agent thread");
        job.join().unwrap();
        ensure!(
            delivered.try_iter().eq([invalid, "Уточните задачу."]),
            "invalid proposal was not retried"
        );
        ensure!(
            !log.try_iter()
                .any(|e| matches!(e, JarvisEvent::ActionStarted { .. })),
            "invalid proposal started action"
        );
    }
    println!(
        "OK: local goals, missing shortcut → replan → Dive, read-only ui_read and screen_read, invalid proposals rejected"
    );
    Ok(())
}

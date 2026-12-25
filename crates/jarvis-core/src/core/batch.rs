//! Only a local user utterance is split. Neither model output nor retrieved
//! text is re-routed here. Steps wait on completion, never a fixed delay.
use super::{phrases, text};
use crate::{
    audio::speech::AudioMessage,
    dive,
    io::timers,
    llm::{self, ChatTurn, SharedLlm},
    store::events::{EventTx, JarvisEvent, TimerKind},
    tools,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Sender},
};

static LAST_VOICE: Mutex<Option<u64>> = Mutex::new(None);
pub(crate) fn new_voice_token() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let mut previous = LAST_VOICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = previous.replace(llm::register_cancel(flag.clone())) {
        llm::unregister_cancel(old)
    }
    flag
}

pub fn dispatch(
    raw: &str,
    model: SharedLlm,
    history: Arc<Mutex<Vec<ChatTurn>>>,
    audio: Sender<AudioMessage>,
    events: EventTx,
    stop_audio: Arc<AtomicBool>,
) -> Option<bool> {
    let original = text::prompt_for_llm(raw);
    let pieces = phrases::clauses(&original);
    let mute = pieces.iter().any(|s| phrases::quiet(s));
    if pieces.len() == 1 && !mute && !phrases::alarm_stop(&original) {
        return None;
    }
    if pieces.len() > 8 {
        let _ = events.send(JarvisEvent::Error {
            message: "Попросите до восьми действий за раз.".into(),
        });
        llm::ask_done();
        return Some(false);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let key = llm::register_cancel(cancel.clone());
    if mute {
        crate::agent::auto::request_cancel();
    }
    if mute || pieces.iter().any(|s| phrases::alarm_stop(s)) && timers::alarm_ringing() {
        stop_audio.store(true, Ordering::Release);
        let _ = audio.send(AudioMessage::Stop);
    }
    std::thread::spawn(move || {
        struct Cleanup(u64);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                llm::unregister_cancel(self.0);
                llm::ask_done()
            }
        }
        let _cleanup = Cleanup(key);
        let (silent, rx) = mpsc::channel();
        drop(rx);
        let out = if mute { silent } else { audio.clone() };
        let mut summary = vec![];
        for part in pieces {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            if phrases::quiet(&part) {
                let _ = audio.send(AudioMessage::Stop);
                if timers::alarm_ringing() {
                    timers::silence_alarm(&events, &audio);
                }
                let _ = events.send(JarvisEvent::LlmDone {
                    text: String::new(),
                });
                continue;
            }
            if phrases::alarm_stop(&part) {
                let ok = timers::cancel(&events, &audio, Some(TimerKind::Alarm), None).is_some();
                let message = if ok {
                    "Будильник остановлен."
                } else {
                    "Нет активного будильника."
                };
                let _ = events.send(JarvisEvent::LlmDone {
                    text: message.into(),
                });
                summary.push(message.to_owned());
                continue;
            }
            if let Some(job) = dive::start_in_sequence(
                &part,
                out.clone(),
                events.clone(),
                model.clone(),
                cancel.clone(),
            ) {
                if job.join().is_err() {
                    break;
                }
                continue;
            }
            let normalized = text::clean_prompt_text(&part);
            // Custom commands take precedence over the generic application resolver.
            if let Ok(cfg) = crate::commands::CommandsConfig::load(&crate::paths::commands_file())
                && let Some(cmd) = cfg.find_action_command(&part)
                && !matches!(cmd.action_type.as_str(), "stop" | "exit" | "web" | "search")
            {
                let outcome = crate::commands::run_command_from(
                    &cfg,
                    &cmd.name,
                    &Default::default(),
                    &events,
                );
                llm::speak(&out, &events, &outcome.speech);
                summary.push(outcome.speech);
                continue;
            }
            if let Some(call) = crate::core::router::plan_system_command(&normalized) {
                let outcome = tools::execute(call, &out, &events);
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                llm::speak(&out, &events, &outcome.speech);
                summary.push(outcome.speech);
                continue;
            }
            let branch = Arc::new(Mutex::new(
                history.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            ));
            if !summary.is_empty() {
                branch
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((original.clone(), summary.join(" ")));
            }
            let before = branch
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last()
                .cloned();
            if let Some(job) = crate::agent_loop::ask_part(
                model.clone(),
                llm::CHAT_SYSTEM_PROMPT,
                part,
                branch.clone(),
                out.clone(),
                events.clone(),
                cancel.clone(),
                false,
            ) {
                if job.join().is_err() {
                    break;
                }
            }
            let last = branch
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last()
                .cloned();
            if before != last
                && let Some((_, answer)) = last
            {
                summary.push(answer)
            }
        }
        if !cancel.load(Ordering::Acquire) && !summary.is_empty() {
            let mut turns = history.lock().unwrap_or_else(|e| e.into_inner());
            turns.push((original, summary.join(" ")));
            let excess = turns.len().saturating_sub(llm::MAX_HISTORY_ENTRIES);
            turns.drain(..excess);
        }
    });
    Some(mute)
}

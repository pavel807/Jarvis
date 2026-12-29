//! Only a local user utterance is split. Neither model output nor retrieved
//! text is re-routed here. Steps wait on completion, never a fixed delay.
use super::files;
use crate::core::{pc, phrases, text};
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

#[test]
fn cli_does_not_wait_for_a_model_for_local_commands() {
    assert!(local_only("Который час?"));
    assert!(local_only("Новая тема"));
    assert!(local_only("Громче и сделай тише"));
    assert!(!local_only("Громче и объясни теорию относительности"));
}

pub(crate) fn local_only(raw: &str) -> bool {
    let original = text::prompt_for_llm(raw);
    if starts_new_topic(&original) {
        return true;
    }
    let parts = phrases::clauses(&original);
    !parts.is_empty()
        && parts.iter().all(|part| {
            phrases::quiet(part) || phrases::alarm_stop(part) || pc::parse(part).is_some()
        })
}

fn starts_new_topic(text: &str) -> bool {
    matches!(
        text.trim()
            .trim_end_matches(['.', '!', '?'])
            .to_lowercase()
            .as_str(),
        "новая тема" | "начни новую тему" | "новый диалог" | "забудь диалог" | "сбрось контекст"
    )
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
    // One screen goal must keep its full wording, including dependent steps.
    #[cfg(any(windows, target_os = "macos"))]
    if (jarvis_dive::drive::pilot::window_goal(raw, false).is_some()
        || jarvis_dive::drive::pilot::request(raw).is_some())
        && !phrases::clauses(&original)
            .iter()
            .any(|p| phrases::quiet(p) || phrases::alarm_stop(p))
    {
        return None;
    }
    let pieces = phrases::clauses(&original);
    let turn = llm::request_snapshot();
    let file_request = files::begin(
        &history,
        pieces.first().map(String::as_str).unwrap_or(""),
        turn,
    );
    if starts_new_topic(&original) {
        history.lock().unwrap_or_else(|e| e.into_inner()).clear();
        dive::clear_screen_dialog();
        crate::store::topic::clear();
        crate::net::messaging::clear();
        llm::speak(&audio, &events, "Начинаем новую тему.");
        llm::ask_done();
        return Some(false);
    }
    let mute = pieces.iter().any(|s| phrases::quiet(s));
    if pieces.len() > 8 {
        let _ = events.send(JarvisEvent::Error {
            message: "Попросите до восьми действий за раз.".into(),
        });
        llm::ask_done();
        return Some(false);
    }
    // Resolve each phrase once. Never send a failed native command to a model for a retry.
    let plan = pieces
        .into_iter()
        .map(|part| {
            let intent = pc::parse(&part);
            (part, intent)
        })
        .collect::<Vec<_>>();
    if !file_request
        && plan.len() == 1
        && plan[0].1.is_none()
        && !mute
        && !phrases::alarm_stop(&original)
    {
        return None;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let key = llm::register_cancel(cancel.clone());
    if mute {
        crate::agent::auto::request_cancel();
    }
    if mute || plan.iter().any(|(s, _)| phrases::alarm_stop(s)) && timers::alarm_ringing() {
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
        for (part, native) in plan {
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
            if let Some(answer) = files::run(&part, turn, &cancel, &out, &events) {
                if cancel.load(Ordering::Acquire) || !llm::is_current_request(turn) {
                    return;
                }
                llm::speak(&out, &events, &answer);
                summary.push(answer);
                continue;
            }
            if let Some(intent) = native {
                if let Some(result) = pc::run(intent, &out, &events) {
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    if mute || pc::quiet(intent) {
                        let _ = events.send(JarvisEvent::LlmDone {
                            text: result.speech.clone(),
                        });
                    } else {
                        llm::speak(&out, &events, &result.speech);
                    }
                    summary.push(result.speech);
                }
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
            files::branch(&history, &branch);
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
                crate::agent_loop::TurnKind::Batch,
            ) && job.join().is_err()
            {
                break;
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
            if !cancel.load(Ordering::Acquire) && llm::is_current_request(turn) {
                llm::remember_turn(&mut turns, original, summary.join(" "));
            }
        }
    });
    Some(mute)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_requires_a_complete_utterance() {
        assert!(starts_new_topic("Новая тема!"));
        assert!(starts_new_topic("забудь диалог"));
        assert!(!starts_new_topic("Что означает «новая тема»?"));
        assert!(!starts_new_topic("Напиши: забудь диалог"));
    }
}

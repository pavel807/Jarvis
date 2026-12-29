use super::*;

impl JarvisView {
    pub(super) fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.advance_launch(window, cx);
        #[cfg(target_os = "macos")]
        self.access_tick(window, cx);
        #[cfg(feature = "dive")]
        if self.screen == Screen::Dive {
            self.dive.update(cx, |panel, cx| panel.poll(window, cx));
        } else {
            self.dive.update(cx, |panel, _| panel.stop_if_busy());
        }
        if let Some(action) = self.link.take() {
            match action {
                IslandAction::Activate => self.activate_orb(cx),
                IslandAction::Pause => self.toggle_pause(cx),
                IslandAction::Show => self.reveal(Screen::Overview, window, cx),
                IslandAction::Timer if self.timers.is_empty() => self.start_quick_timer(5, cx),
                IslandAction::Timer => self.reveal(Screen::Tasks, window, cx),
            }
        }
        let now = Instant::now();
        let mode = if self.status.paused {
            Mode::Paused
        } else if self.was_speaking {
            Mode::Speaking
        } else if self.ptt_active
            || !self.partial_transcript.is_empty()
            || self.wake_pulse_until.is_some_and(|t| t > now)
        {
            Mode::Listening
        } else if self.voice_processing || !self.streaming_text.is_empty() {
            Mode::Thinking
        } else if !self.status.engine_running || !self.status.mic_granted {
            Mode::Offline
        } else {
            Mode::Idle
        };
        let level = match mode {
            Mode::Speaking => self.visual_tts_level,
            Mode::Listening => self.visual_mic_level,
            _ => 0.,
        };
        self.link.voice().set(Some(Signal { mode, level }));
        self.link
            .timer()
            .set(self.timers.iter().map(|t| t.remaining_secs).min());
        if self.screen == Screen::Tasks && self.stopwatch.is_some() && self.tick.is_multiple_of(3) {
            cx.notify();
        }
    }

    pub(super) fn poll_backend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_player();
        let messages = self.backend.drain();
        let had_messages = !messages.is_empty();
        for message in messages {
            match message {
                UiMessage::VoiceChecked => {
                    self.voice_checked = true;
                    self.status = self.backend.status();
                }
                UiMessage::MicStarted(result) => {
                    self.opening = false;
                    match result {
                        Ok(_) if self.abandon_open || self.status.paused => ptt::cancel(&self.ptt),
                        Ok(_) => {
                            self.ptt_active = true;
                            self.voice_processing = false;
                            self.toast = None;
                        }
                        Err(error) => {
                            self.toast = Some((ToastKind::Error, error));
                        }
                    }
                }
                UiMessage::Event(event) => self.handle_event(event, window, cx),
                UiMessage::Activity(entry) => {
                    self.activity.insert(0, entry);
                    self.activity.truncate(500);
                }
                UiMessage::ModelsLoaded { seq, models } => {
                    if self.backend.is_current_catalog(seq) {
                        self.models = models;
                    }
                }
                UiMessage::ModelProgress { name, percent } => self.downloads.update(&name, percent),
                UiMessage::ModelFinished { name, result } if name == backend::VOICE => {
                    self.status = self.backend.status();
                    if let Err(message) = &result {
                        self.toast = Some((ToastKind::Error, message.clone()));
                    }
                    self.downloads.finish(&name, result);
                }
                UiMessage::ModelFinished { name, result } => {
                    if result.is_ok() {
                        let current = self.backend.settings_dto();
                        if current.llm_local_model == name {
                            self.local_model_choice = name.clone();
                            self.local_picker_open = false;
                            self.settings = current;
                        }
                        if let Some(m) = self.models.iter_mut().find(|m| m.name == name) {
                            m.installed = true;
                        }
                    }
                    self.downloads.finish(&name, result);
                    self.backend.refresh_models();
                }
                UiMessage::CloudModels { seq, result } if seq == self.cloud_models_seq => {
                    self.cloud_models_loading = false;
                    match result {
                        Ok(items) => {
                            let count = items.len();
                            self.cloud_models = items;
                            self.toast = Some((
                                ToastKind::Success,
                                format!("Получено облачных моделей: {count}"),
                            ));
                        }
                        Err(error) => self.toast = Some((ToastKind::Error, error)),
                    }
                }
                UiMessage::CloudModels { .. } => {}
                UiMessage::SettingsSaved(Ok(settings)) => {
                    self.settings = *settings;
                    self.toast = Some((ToastKind::Success, "Настройки сохранены".into()));
                }
                UiMessage::SettingsSaved(Err(error)) => {
                    self.toast = Some((ToastKind::Error, error))
                }
                UiMessage::ActivityCleared => self.activity.clear(),
                UiMessage::PluginsLoaded(plugins) => self.plugins = plugins,
            }
        }

        let mut status_changed = false;
        if self.tick.is_multiple_of(8) {
            let latest = self.backend.status();
            status_changed = self.status.engine_running != latest.engine_running
                || self.status.paused != latest.paused
                || self.status.llm_status != latest.llm_status
                || self.status.tts_ready != latest.tts_ready
                || self.status.llm_model != latest.llm_model
                || self.status.mic_granted != latest.mic_granted;
            self.status = latest;
        }
        let speaking_now = self.backend.speaking();
        let speaking_changed = speaking_now != self.was_speaking;
        self.was_speaking = speaking_now;
        let wake_pulse_visible = self
            .wake_pulse_until
            .is_some_and(|until| Instant::now() < until);

        if self.tick.is_multiple_of(30) && !self.timers.is_empty() {
            self.timers = self.backend.timers_list();
            if self.screen == Screen::Tasks {
                cx.notify();
            }
        }
        if self.tick.is_multiple_of(60) && self.screen == Screen::Tasks {
            cx.notify();
            self.tasks = backend::tasks_list();
            self.schedules = backend::schedule_list();
        }

        if (self.tick.is_multiple_of(18)
            && self.screen == Screen::Overview
            && jarvis_core::dive::screen_status().is_some())
            || had_messages
            || status_changed
            || speaking_changed
            || wake_pulse_visible
            || (self.tick.is_multiple_of(15)
                && self.screen == Screen::Models
                && self.downloads.busy())
        {
            cx.notify();
        }
    }

    fn reveal_caption(&self, window: &Window) {
        let handle = &self.scrolls.pages[Screen::Overview as usize];
        if window.viewport_size().height.as_f32() < 610. {
            handle.scroll_to_top_of_item(1);
        } else {
            handle.set_offset(point(px(0.), px(0.)));
        }
    }

    fn dismiss_echo(&mut self, text: &str) {
        if matches!(self.toast.as_ref(),Some((ToastKind::Error|ToastKind::Warning,msg)) if layout::same_feedback(msg,text))
        {
            self.toast = None;
        }
    }

    fn handle_event(&mut self, event: JarvisEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            JarvisEvent::Transcript { text } => {
                self.last_assistant_caption = None;
                self.reveal_caption(window);
                self.partial_transcript.clear();
                self.last_user_caption = Some((text.clone(), Instant::now()));
                self.chat.push(ChatLine {
                    role: ChatRole::User,
                    text,
                });
            }
            JarvisEvent::PartialTranscript { text } => self.partial_transcript = text,
            JarvisEvent::Reply { text } => {
                self.dismiss_echo(&text);
                self.reveal_caption(window);
                self.voice_processing = false;
                self.last_assistant_caption = Some((text.clone(), Instant::now()));
                if self
                    .chat
                    .last()
                    .is_none_or(|line| line.role != ChatRole::Assistant || line.text != text)
                {
                    self.chat.push(ChatLine {
                        role: ChatRole::Assistant,
                        text,
                    });
                }
            }
            // A stream event is a replaceable draft, never a chat message.
            JarvisEvent::LlmChunk { .. } => {
                self.voice_processing = true;
            }
            JarvisEvent::LlmDone { text } => {
                self.dismiss_echo(&text);
                if matches!(self.toast.as_ref(), Some((ToastKind::Warning|ToastKind::Error,msg))
                    if msg.starts_with("Команда «") && msg.contains("не найдена") && !text.contains("не найдена"))
                {
                    self.toast = None;
                }
                self.partial_transcript.clear();
                self.voice_processing = false;
                let answer = text;
                self.streaming_text.clear();
                if !answer.trim().is_empty() {
                    self.reveal_caption(window);
                    self.last_assistant_caption = Some((answer.clone(), Instant::now()));
                }
                if !answer.trim().is_empty()
                    && self
                        .chat
                        .last()
                        .is_none_or(|line| line.role != ChatRole::Assistant || line.text != answer)
                {
                    self.chat.push(ChatLine {
                        role: ChatRole::Assistant,
                        text: answer,
                    });
                }
            }
            JarvisEvent::Error { message } => {
                self.voice_processing = false;
                self.streaming_text.clear();
                self.partial_transcript.clear();
                self.toast = Some((ToastKind::Error, message.clone()));
                self.chat.push(ChatLine {
                    role: ChatRole::System,
                    text: message,
                });
            }
            JarvisEvent::ChoiceRequested {
                choice_id,
                prompt,
                options,
            } => {
                self.reveal(Screen::Overview, window, cx);
                self.pending_choice = Some(PendingChoice {
                    id: choice_id,
                    prompt,
                    options: options
                        .into_iter()
                        .map(|option| (option.index, option.label))
                        .collect(),
                });
            }
            JarvisEvent::ChoiceResolved { .. } => self.pending_choice = None,
            JarvisEvent::LlmStatus { status } => {
                if status == "thinking" {
                    self.voice_processing = true;
                }
                self.status.llm_status = status;
            }
            JarvisEvent::MicPermission { granted } => {
                if granted {
                    self.toast = Some((ToastKind::Success, "Доступ к микрофону разрешён".into()));
                } else {
                    self.toast = Some((ToastKind::Warning, "Нужен доступ к микрофону".into()));
                }
                #[cfg(not(target_os = "macos"))]
                {
                    self.permissions = backend::permissions_list();
                }
            }
            JarvisEvent::DownloadProgress { what, percent } => {
                self.toast = Some((ToastKind::Info, format!("{what}: {percent}%")));
            }
            JarvisEvent::TimerStarted { .. }
            | JarvisEvent::TimerStopped { .. }
            | JarvisEvent::TimerFired { .. } => {
                self.timers = self.backend.timers_list();
            }
            JarvisEvent::UiAction { action, target } => {
                self.ui_command(&action, target.as_deref(), window, cx);
            }
            JarvisEvent::ActionStarted { tool, summary } => {
                self.toast = Some((ToastKind::Info, format!("{tool}: {summary}")));
            }
            JarvisEvent::ActionResult { ok, summary } => {
                if !ok
                    && self
                        .last_assistant_caption
                        .as_ref()
                        .is_some_and(|(text, when)| {
                            when.elapsed() < Duration::from_secs(2)
                                && layout::same_feedback(&summary, text)
                        })
                {
                    self.dismiss_echo(&summary);
                    return;
                }
                self.toast = Some((
                    if ok {
                        ToastKind::Success
                    } else {
                        ToastKind::Warning
                    },
                    summary,
                ));
            }
            JarvisEvent::WakeWordDetected { .. } => {
                self.wake_pulse_until = Some(Instant::now() + Duration::from_millis(560));
            }
            JarvisEvent::StateChanged { state } => {
                self.toast = Some((ToastKind::Info, state));
            }
            JarvisEvent::CommandNotFound { text } => self.chat.push(ChatLine {
                role: ChatRole::System,
                text: format!("Команда не найдена: {text}"),
            }),
            JarvisEvent::CommandMatched { name } => {
                self.toast = Some((ToastKind::Success, format!("Команда: {name}")))
            }
            JarvisEvent::TopicResumed { topic } => {
                self.toast = Some((ToastKind::Info, format!("Продолжаем: {topic}")))
            }
            JarvisEvent::OpenUtils { tab } => {
                if tab == "calendar" && cfg!(any(target_os = "macos", target_os = "windows")) {
                    self.show_island(1, cx);
                } else {
                    self.reveal(Screen::Tasks, window, cx);
                }
            }
            JarvisEvent::CloseUtils => {
                self.link.request().set(Some(PanelRequest::Collapse));
                self.screen = Screen::Overview;
                self.sheet = None;
            }
            JarvisEvent::ReactorIntro => {
                self.intro = Instant::now();
                self.reveal(Screen::Overview, window, cx);
            }
            JarvisEvent::Log { .. } => {}
            JarvisEvent::RouterVerdict {
                intent, confidence, ..
            } => {
                self.toast = Some((
                    ToastKind::Info,
                    format!("Маршрут: {intent} · уверенность {confidence:.2}"),
                ));
            }
            JarvisEvent::ToolParseFailed { reason, .. } => {
                self.toast = Some((
                    ToastKind::Warning,
                    format!("Не разобран вызов инструмента: {reason}"),
                ))
            }
            JarvisEvent::AudioLevel { level, source } => {
                if !level.is_finite() {
                    return;
                }
                if source == "mic" {
                    self.last_mic = Instant::now();
                }
                if source == "tts" {
                    self.last_tts = Instant::now();
                }
                match source.as_str() {
                    "mic" => {
                        self.mic_level = if level < 0.028 {
                            0.0
                        } else {
                            level.clamp(0.0, 1.0)
                        }
                    }
                    "tts" => {
                        self.tts_level = if level < 0.018 {
                            0.0
                        } else {
                            level.clamp(0.0, 1.0)
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

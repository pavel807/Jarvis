use super::*;

impl JarvisView {
    pub(super) fn reveal(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        if self.pill_mode {
            self.toggle_mini_mode(window, cx);
        }
        self.sheet = None;
        self.screen = screen;
        cx.activate(true);
        window.activate_window();
        cx.notify();
    }
    pub(crate) fn ui_command(
        &mut self,
        action: &str,
        target: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(action, "dive_progress" | "dive_finished") {
            #[cfg(feature = "dive")]
            if self.screen == Screen::Dive {
                self.dive.update(cx, |panel, cx| {
                    panel.report_progress(target.unwrap_or("…"), cx);
                });
            }
            // Moving Jarvis to the front here would steal the target's keyboard focus.
            self.voice_processing = action == "dive_progress";
            let text = target.unwrap_or("…");
            let caption = if self.voice_processing {
                format!("Dive · {text}")
            } else {
                text.to_string()
            };
            self.last_assistant_caption = Some((caption, Instant::now()));
            cx.notify();
            return;
        }
        if matches!(action, "pc_help" | "pc_history" | "pc_models") {
            self.voice_processing = false;
            self.reveal(
                if action == "pc_models" {
                    Screen::Models
                } else {
                    Screen::Overview
                },
                window,
                cx,
            );
            self.sheet = match action {
                "pc_help" => Some(Sheet::PcCommands),
                "pc_history" => Some(Sheet::History),
                _ => None,
            };
            cx.notify();
            return;
        }
        if action == "dive" {
            self.voice_processing = false;
            #[cfg(feature = "dive")]
            self.dive.update(cx, |panel, cx| {
                panel.set(target.unwrap_or(""), window, cx);
                cx.notify();
            });
            self.reveal(Screen::Dive, window, cx);
            return;
        }
        let sound = match action {
            "sound_up" => Some(Change::Step(5)),
            "sound_down" => Some(Change::Step(-5)),
            "sound_mute" => Some(Change::Mute(Some(true))),
            "sound_unmute" => Some(Change::Mute(Some(false))),
            "sound_set" => target
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|n| *n <= 100)
                .map(Change::Set),
            _ => None,
        };
        if sound.is_some() || action == "sound_read" {
            let state = self.link.sound().read();
            self.voice_processing = false;
            let response = match sound {
                Some(change) => {
                    self.link.sound().send(change);
                    "Запрос отправлен на аудиовыход".to_string()
                }
                None if state.muted == Some(true) => "Системный звук выключен".into(),
                None if state.level.is_some() => format!("Громкость системы — {}", state.label()),
                None => "Громкость этого выхода недоступна".into(),
            };
            self.backend.local_answer(
                response,
                action == "sound_read" && self.settings.tts_speak_answers,
            );
            return;
        }
        let transport = match action {
            "player_pause" => Some(Transport::Pause),
            "player_play" => Some(Transport::Play),
            "player_next" => Some(Transport::Next),
            "player_previous" => Some(Transport::Previous),
            "player_forward" => Some(Transport::Skip(10)),
            "player_back" => Some(Transport::Skip(-10)),
            _ => None,
        };
        if let Some(command) = transport {
            self.voice_processing = false;
            if !self.link.visible().get() {
                self.show_island(2, cx);
            }
            self.queue_transport(command);
            return;
        }
        match action {
            "island" | "collapse" | "remote" | "tasks" | "identify" | "focus" | "watch_start"
            | "watch_stop" | "watch_reset" => {
                let reply = match action {
                    "island" => {
                        self.show_island(0, cx);
                        "Открываю остров".into()
                    }
                    "collapse" => {
                        self.link.request().set(Some(PanelRequest::Collapse));
                        "Сворачиваю остров".into()
                    }
                    "remote" => {
                        self.show_island(2, cx);
                        "Открываю пульт".into()
                    }
                    "tasks" => {
                        self.reveal(Screen::Tasks, window, cx);
                        "Ваши задачи".into()
                    }
                    "focus" => {
                        let count = self.timers.len();
                        self.start_quick_timer(25, cx);
                        if self.timers.len() > count {
                            "Таймер на 25 минут запущен".into()
                        } else {
                            "Не удалось запустить таймер".into()
                        }
                    }
                    "identify" => self
                        .link
                        .track()
                        .borrow()
                        .as_ref()
                        .map(|t| {
                            let verb = if t.playing {
                                "Сейчас играет"
                            } else {
                                "На паузе"
                            };
                            format!("{verb} {} — {}", t.title, t.artist)
                                .chars()
                                .take(240)
                                .collect::<String>()
                        })
                        .unwrap_or_else(|| {
                            "Нет данных о треке. Проверьте остров и системный плеер.".into()
                        }),
                    _ => {
                        if action == "watch_start" {
                            self.stopwatch.get_or_insert_with(Instant::now);
                        } else if let Some(t) = self.stopwatch.take() {
                            self.elapsed += t.elapsed();
                        }
                        if action == "watch_reset" {
                            self.elapsed = Duration::ZERO;
                        }
                        self.reveal(Screen::Tasks, window, cx);
                        match action {
                            "watch_start" => "Секундомер запущен".into(),
                            "watch_reset" => "Секундомер сброшен".into(),
                            _ => format!("Прошло {} секунд", self.elapsed.as_secs()),
                        }
                    }
                };
                self.voice_processing = false;
                self.backend
                    .local_answer(reply, self.settings.tts_speak_answers);
            }
            "open_view" | "open_settings" => {
                self.voice_processing = false;
                let screen = match target {
                    Some("activity") => Screen::Activity,
                    Some("models" | "brain") => Screen::Models,
                    Some("integrations") => Screen::Integrations,
                    Some("tasks") => Screen::Tasks,
                    _ if action == "open_settings" => Screen::Settings,
                    _ => Screen::Overview,
                };
                self.reveal(screen, window, cx);
            }
            "close_settings" => self.reveal(Screen::Overview, window, cx),
            "mini_on" | "mini_off" | "toggle_mini" => {
                self.voice_processing = false;
                if action == "toggle_mini" || (action == "mini_on") != self.pill_mode {
                    self.toggle_mini_mode(window, cx);
                }
            }
            "pause" | "resume" | "toggle_pause" => {
                if action == "toggle_pause" || (action == "pause") != self.backend.paused() {
                    self.toggle_pause(cx);
                }
            }
            "tts_on" | "tts_off" | "toggle_tts" => {
                self.voice_processing = false;
                let mut next = self.settings.clone();
                next.tts_speak_answers = if action == "toggle_tts" {
                    !next.tts_speak_answers
                } else {
                    action == "tts_on"
                };
                if !next.tts_speak_answers {
                    self.backend.stop_speech();
                }
                self.persist_settings(next, cx);
            }
            "open_palette" => {
                self.reveal(Screen::Overview, window, cx);
                self.sheet = Some(Sheet::Text);
                self.composer
                    .update(cx, |state, cx| state.focus(window, cx));
            }
            "close_palette" => self.sheet = None,
            _ => {}
        }
    }
}

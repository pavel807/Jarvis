use super::*;

impl JarvisView {
    pub(super) fn notify(
        &mut self,
        kind: ToastKind,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.toast = Some((kind, message.into()));
        cx.notify();
    }

    pub(super) fn send_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.composer.read(cx).value().trim().to_string();
        if prompt.is_empty() {
            return;
        }
        ptt::invalidate(&self.ptt);
        self.voice_processing = true;
        self.backend.send_chat(&prompt);
        self.chat.push(ChatLine {
            role: ChatRole::User,
            text: prompt.clone(),
        });
        self.last_user_caption = Some((prompt, Instant::now()));
        self.last_assistant_caption = None;
        self.composer
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.sheet = None;
        self.screen = Screen::Overview;
        cx.notify();
    }

    fn toggle_ptt(&mut self, cx: &mut Context<Self>) {
        if self.ptt_active {
            match ptt::stop(&self.ptt, self.backend.shared_handle()) {
                Ok(()) => {
                    self.ptt_active = false;
                    self.partial_transcript.clear();
                    self.mic_level = 0.0;
                    self.voice_processing = true;
                    self.toast =
                        Some((ToastKind::Info, "Запись завершена · распознаю речь".into()));
                }
                Err(error) => self.toast = Some((ToastKind::Error, error)),
            }
        } else {
            if self.opening {
                return;
            }
            self.opening = true;
            self.abandon_open = false;
            let state = self.ptt.clone();
            let shared = self.backend.shared_handle();
            let tx = self.backend.sender();
            std::thread::spawn(move || {
                let result = ptt::start(&state, &shared);
                let _ = tx.send(UiMessage::MicStarted(result));
            });
        }
        cx.notify();
    }

    pub(super) fn activate_orb(&mut self, cx: &mut Context<Self>) {
        if self.backend.speaking() {
            self.backend.stop_speech();
            self.notify(ToastKind::Info, "Остановлено", cx);
        } else if self.ptt_active {
            self.toggle_ptt(cx);
        } else if self.voice_processing || !self.streaming_text.is_empty() {
            ptt::invalidate(&self.ptt);
            self.backend.cancel_llm();
            jarvis_core::llm::cancel_all();
            self.voice_processing = false;
            self.streaming_text.clear();
            self.notify(ToastKind::Info, "Запрос отменён", cx);
        } else if self.status.paused {
            self.backend.resume();
            self.status.paused = false;
            self.notify(ToastKind::Info, "Ассистент продолжает работу", cx);
        } else if !self.status.tts_ready && !self.pill_mode {
            self.sheet = None;
            self.screen = Screen::Settings;
            cx.notify();
        } else {
            self.toggle_ptt(cx);
        }
    }

    pub(super) fn toggle_mini_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pill_mode {
            self.pill_mode = false;
            window.resize(size(
                px(self.normal_window_width),
                px(self.normal_window_height),
            ));
            self.notify(ToastKind::Info, "Обычный режим", cx);
        } else {
            let viewport = window.viewport_size();
            self.normal_window_width = viewport.width.as_f32().max(340.);
            self.normal_window_height = viewport.height.as_f32().max(460.);
            self.pill_mode = true;
            self.sheet = None;
            self.screen = Screen::Overview;
            window.resize(size(px(304.0), px(88.0)));
            self.notify(ToastKind::Info, "Мини-режим", cx);
        }
        cx.notify();
    }

    pub(super) fn start_quick_timer(&mut self, minutes: u64, cx: &mut Context<Self>) {
        let label = format!("Таймер · {minutes} мин");
        match self.backend.timer_start(&label, minutes.saturating_mul(60)) {
            Ok(()) => {
                self.timers = self.backend.timers_list();
                self.sheet = None;
                self.notify(
                    ToastKind::Success,
                    format!("Таймер на {minutes} минут запущен"),
                    cx,
                );
            }
            Err(error) => self.notify(ToastKind::Error, error, cx),
        }
    }

    pub(super) fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let paused = self.backend.toggle_pause();
        self.status.paused = paused;
        if paused {
            self.abandon_open = true;
            self.partial_transcript.clear();
            // A pause must leave no live capture or output running behind the UI.
            if self.ptt_active {
                ptt::cancel(&self.ptt);
                self.ptt_active = false;
                self.mic_level = 0.0;
            }
            ptt::invalidate(&self.ptt);
            self.backend.cancel_llm();
            jarvis_core::llm::cancel_all();
            self.backend.stop_speech();
            self.voice_processing = false;
            self.streaming_text.clear();
        }
        self.notify(
            ToastKind::Info,
            if paused {
                "Пауза"
            } else {
                "Ассистент продолжает работу"
            },
            cx,
        );
    }

    pub(super) fn add_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.task_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        match backend::task_add(&text) {
            Ok(task) => {
                self.tasks.insert(0, task);
                self.task_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.notify(ToastKind::Success, "Задача добавлена", cx);
            }
            Err(error) => self.notify(ToastKind::Error, error, cx),
        }
    }

    pub(super) fn add_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seconds = self.timer_input.read(cx).value().trim().parse::<u64>();
        let label = self.timer_label_input.read(cx).value().trim().to_string();
        match seconds {
            Ok(seconds) => match self.backend.timer_start(&label, seconds) {
                Ok(()) => {
                    self.timers = self.backend.timers_list();
                    self.timer_input
                        .update(cx, |state, cx| state.set_value("60", window, cx));
                    self.notify(ToastKind::Success, "Таймер запущен", cx);
                }
                Err(error) => self.notify(ToastKind::Error, error, cx),
            },
            Err(_) => self.notify(ToastKind::Error, "Введи длительность в секундах", cx),
        }
    }

    pub(super) fn add_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .schedule_prompt_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let time = self.schedule_time_input.read(cx).value().trim().to_string();
        match backend::schedule_add(
            &prompt,
            jarvis_core::schedule::Schedule::Daily { hhmm: time },
        ) {
            Ok(_) => {
                self.schedules = backend::schedule_list();
                self.schedule_prompt_input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.notify(ToastKind::Success, "Ежедневная задача создана", cx);
            }
            Err(error) => self.notify(ToastKind::Error, error, cx),
        }
    }
}

use super::*;

impl JarvisView {
    fn save_profile(&mut self, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.user_name = self.profile_name(cx);
        next.assistant_name = self.assistant_input.read(cx).value().trim().to_string();
        next.wake_word = self.wake_input.read(cx).value().trim().to_string();
        backend::save_settings_async(&self.backend, next.clone());
        self.settings = next;
        cx.notify();
    }

    pub(super) fn persist_settings(&mut self, next: SettingsDto, cx: &mut Context<Self>) {
        self.settings = next.clone();
        backend::save_settings_async(&self.backend, next);
        cx.notify();
    }

    fn choose_provider(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        use jarvis_core::llm::endpoints::*;
        if id == self.provider {
            return;
        }
        let (preset, url, model, scope) = match id {
            "yandex" => (id, YANDEX_BASE_URL, YANDEX_DEFAULT_MODEL, ""),
            "evolution" => (id, EVOLUTION_BASE_URL, EVOLUTION_DEFAULT_MODEL, ""),
            "gigachat" => (
                id,
                GIGACHAT_BASE_URL,
                GIGACHAT_DEFAULT_MODEL,
                GIGACHAT_DEFAULT_SCOPE,
            ),
            "openai" => (id, "https://api.openai.com/v1", "", ""),
            "custom" => ("openai", "", "", ""),
            _ => return,
        };
        // Changes to the destination never carry over another provider's credentials.
        let saved = &self.settings;
        let same = preset == saved.llm_preset
            && !url.is_empty()
            && saved.llm_base_url.trim_end_matches('/') == url;
        for (field, value) in [
            (&self.cloud_preset_input, preset),
            (&self.cloud_url_input, url),
            (
                &self.cloud_model_input,
                if same {
                    saved.llm_cloud_model.as_str()
                } else {
                    model
                },
            ),
            (
                &self.cloud_key_input,
                if same { saved.llm_api_key.as_str() } else { "" },
            ),
            (
                &self.cloud_scope_input,
                if same {
                    saved.llm_scope.as_str()
                } else {
                    scope
                },
            ),
            (
                &self.cloud_folder_input,
                if same {
                    saved.llm_folder_id.as_str()
                } else {
                    ""
                },
            ),
        ] {
            field.update(cx, |state, cx| {
                state.set_value(value.to_owned(), window, cx)
            });
        }
        self.provider = id.into();
        self.cloud_models_seq = self.cloud_models_seq.wrapping_add(1);
        self.cloud_models_loading = false;
        self.cloud_models.clear();
        cx.notify();
    }

    fn refresh_cloud_models(&mut self, cx: &mut Context<Self>) {
        self.cloud_models_seq = self.cloud_models_seq.wrapping_add(1);
        self.cloud_models_loading = true;
        let seq = self.cloud_models_seq;
        backend::list_cloud_models_async(
            &self.backend,
            seq,
            self.cloud_preset_input.read(cx).value().trim().to_string(),
            self.cloud_url_input.read(cx).value().trim().to_string(),
            self.cloud_key_input.read(cx).value().to_string(),
            self.cloud_scope_input.read(cx).value().trim().to_string(),
            self.cloud_folder_input.read(cx).value().trim().to_string(),
        );
        self.notify(
            ToastKind::Info,
            "Запрашиваю список моделей у провайдера…",
            cx,
        );
    }

    fn save_model_settings(&mut self, cx: &mut Context<Self>) {
        if self.local_model_choice != self.settings.llm_local_model
            && !self
                .models
                .iter()
                .any(|m| m.role == "llm" && m.installed && m.name == self.local_model_choice)
        {
            self.notify(
                ToastKind::Warning,
                "Выбранная модель больше не установлена. Выберите другую.",
                cx,
            );
            return;
        }
        let mut next = self.settings.clone();
        next.llm_local_model = self.local_model_choice.clone();
        next.llm_cloud_model = self.cloud_model_input.read(cx).value().trim().to_string();
        next.llm_preset = self.cloud_preset_input.read(cx).value().trim().to_string();
        next.llm_base_url = self.cloud_url_input.read(cx).value().trim().to_string();
        next.llm_api_key = self.cloud_key_input.read(cx).value().to_string();
        next.llm_scope = self.cloud_scope_input.read(cx).value().trim().to_string();
        next.llm_folder_id = self.cloud_folder_input.read(cx).value().trim().to_string();
        next.llm_model = if next.llm_source == "cloud" {
            next.llm_cloud_model.clone()
        } else {
            next.llm_local_model.clone()
        };
        self.persist_settings(next, cx);
    }

    fn local_picker(&self, cx: &Context<Self>) -> Div {
        let p = crate::theme::palette();
        let installed = self
            .models
            .iter()
            .filter(|m| m.role == "llm" && m.installed)
            .collect::<Vec<_>>();
        let current = installed.iter().find(|m| m.name == self.local_model_choice);
        let title = current.map(|m| m.title.clone()).unwrap_or_else(|| {
            if self.local_model_choice.is_empty() {
                "Выбрать модель".to_owned()
            } else {
                self.local_model_choice.clone()
            }
        });
        let note = if self.models.is_empty() {
            "Проверяю установленные модели…".to_owned()
        } else if current.is_none() {
            "Выберите установленную модель или откройте каталог".into()
        } else if self.local_model_choice != self.settings.llm_local_model {
            "Нажмите «Сохранить модели», чтобы применить выбор".into()
        } else {
            format!("На устройстве · {}", self.local_model_choice)
        };
        let mut picker = div().w_full().flex_none().flex().flex_col().gap_1().child(
            gpui_kit::base::Button::new("installed-llms")
                .accessibility_label("Выбрать локальную модель")
                .cursor_pointer()
                .flex()
                .w_full()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_xl()
                .border_1()
                .border_color(if self.local_picker_open {
                    p.accent
                } else {
                    p.border
                })
                .bg(p.surface_inset)
                .child(glyph("icons/model.svg", p.accent, 18.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text)
                                .whitespace_normal()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .whitespace_normal()
                                .child(note),
                        ),
                )
                .child(
                    div()
                        .text_color(p.accent)
                        .text_sm()
                        .child(if self.local_picker_open { "▴" } else { "▾" }),
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.local_picker_open = !v.local_picker_open;
                    if v.local_picker_open {
                        v.backend.refresh_models();
                    }
                    cx.notify()
                })),
        );
        if self.local_picker_open {
            for (i, m) in installed.iter().enumerate() {
                let id = m.name.clone();
                let selected = id == self.local_model_choice;
                picker = picker.child(
                    gpui_kit::base::Button::new(("installed-option", i))
                        .cursor_pointer()
                        .w_full()
                        .flex()
                        .gap_2()
                        .items_center()
                        .rounded_lg()
                        .px_3()
                        .py_2()
                        .bg(if selected {
                            p.accent_soft
                        } else {
                            p.surface_raised
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(if selected { p.accent } else { p.text })
                                        .whitespace_normal()
                                        .child(m.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .whitespace_normal()
                                        .text_color(p.text_muted)
                                        .child(format!("{} · {} МБ", m.name, m.size_mb)),
                                ),
                        )
                        .when(selected, |row| {
                            row.child(glyph("icons/check.svg", p.accent, 16.))
                        })
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.local_model_choice = id.clone();
                            v.local_picker_open = false;
                            cx.notify();
                        })),
                );
            }
            picker = picker.child(
                Button::new("manage-local-models")
                    .compact()
                    .label(if installed.is_empty() {
                        "Скачать локальную модель"
                    } else {
                        "Открыть каталог моделей"
                    })
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.local_picker_open = false;
                        v.screen = Screen::Models;
                        v.backend.refresh_models();
                        cx.notify();
                    })),
            );
        }
        picker
    }

    pub(super) fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = crate::theme::palette();
        let picker = div().flex().flex_wrap().gap_2().children(
            [
                ("yandex", "YandexGPT"),
                ("gigachat", "GigaChat"),
                ("evolution", "Cloud.ru"),
                ("openai", "OpenAI"),
                ("custom", "Другой API"),
            ]
            .map(|(id, label)| {
                let b = Button::new(format!("provider-{id}")).compact().label(label);
                let b = if self.provider == id { b.primary() } else { b };
                b.on_click(cx.listener(move |v, _, window, cx| v.choose_provider(id, window, cx)))
            }),
        );
        let field_label = |text: &'static str| div().text_xs().text_color(p.text_muted).child(text);
        let section = |title: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(3.)).h(px(14.)).rounded_full().bg(p.accent))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(title),
                )
        };
        let toggle_row = |id: &'static str, label: &'static str, note: &'static str, on: bool| {
            let track = div()
                .flex()
                .flex_none()
                .items_center()
                .rounded_full()
                .p(px(3.))
                .w(px(42.))
                .h(px(24.))
                .bg(if on { p.accent } else { p.border_strong })
                .when(on, |d| d.justify_end())
                .child(div().rounded_full().size(px(18.)).bg(if on {
                    p.accent_ink
                } else {
                    p.text
                }));
            div()
                .flex()
                .items_center()
                .w_full()
                .gap_3()
                .py_2()
                .px_2()
                .rounded_xl()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.text)
                                .whitespace_normal()
                                .child(label),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .whitespace_normal()
                                .child(note),
                        ),
                )
                .child(
                    track
                        .id(id)
                        .cursor_pointer()
                        .hover(|d| d.opacity(0.82))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            let mut next = v.settings.clone();
                            match id {
                                "toggle-tts" => next.tts_speak_answers = !next.tts_speak_answers,
                                "toggle-focus" => next.speaker_focus = !next.speaker_focus,
                                "toggle-telegram" => next.telegram_execute = !next.telegram_execute,
                                "toggle-llm-source" => {
                                    next.llm_source = if next.llm_source == "cloud" {
                                        "local"
                                    } else {
                                        "cloud"
                                    }
                                    .into()
                                }
                                _ => return,
                            }
                            v.persist_settings(next, cx);
                        })),
                )
        };
        let nav_item = |id: &'static str, label: String, icon: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .px_2()
                .py_2()
                .rounded_xl()
                .border_1()
                .border_color(p.border)
                .bg(p.surface_inset.opacity(0.45))
                .hover(|style| {
                    style
                        .bg(p.surface_hover)
                        .border_color(p.accent.opacity(0.45))
                })
                .active(|style| style.bg(p.accent_soft_strong).border_color(p.accent))
                .child(
                    div()
                        .w(px(26.))
                        .h(px(26.))
                        .rounded_md()
                        .bg(p.accent_soft)
                        .border_1()
                        .border_color(p.accent.opacity(0.20))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(svg().path(icon).size(px(14.)).text_color(p.accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_left()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(label),
                )
                .child(div().text_sm().text_color(p.text_faint).child("→"))
        };
        let nav_models = nav_item("settings-models", "Модели".into(), "icons/model.svg").on_click(
            cx.listener(|this, _, _, cx| {
                this.screen = Screen::Models;
                cx.notify();
            }),
        );
        let nav_tasks = nav_item(
            "settings-tasks",
            "Задачи и таймеры".into(),
            "icons/tasks.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Tasks;
            cx.notify();
        }));
        let nav_activity = nav_item(
            "settings-activity",
            "Журнал активности".into(),
            "icons/activity.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Activity;
            cx.notify();
        }));
        let nav_integrations = nav_item(
            "settings-integrations",
            "Интеграции".into(),
            "icons/integrations.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Integrations;
            cx.notify();
        }));
        let nav_dive = nav_item(
            "settings-dive",
            "Компьютерное управление".into(),
            "icons/dive.svg",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.screen = Screen::Dive;
            cx.notify();
        }));
        let pause_label = if self.status.paused {
            "Продолжить работу ассистента".to_string()
        } else {
            "Приостановить ассистента".to_string()
        };
        let nav_pause = nav_item(
            "settings-pause",
            pause_label,
            if self.status.paused {
                "icons/shield-check.svg"
            } else {
                "icons/stop.svg"
            },
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx)));
        div().w_full().flex().flex_col().gap_3().min_w_0()
            .child(page_heading("УПРАВЛЕНИЕ", "Настройки", "Профиль, голос, модели и система."))
            .child(card(p)
                .child(field_label("ПАНЕЛЬ УПРАВЛЕНИЯ"))
                .child(div().flex().flex_col().gap_2()
                    .child(nav_models)
                    .child(nav_tasks)
                    .child(nav_activity)
                    .child(nav_integrations)
                    .child(nav_dive)
                    .child(nav_pause)))
            .child(card(p).child(self.voice_panel(cx)))
            .child(card(p)
                .child(section("Профиль"))
                .child(field_label("Ваше имя"))
                .child(Input::new(&self.user_input).w_full())
                .child(div().text_xs().text_color(p.text_muted).child("Имя и фраза активации используются голосовым движком."))
                .child(field_label("Имя ассистента"))
                .child(Input::new(&self.assistant_input).w_full())
                .child(field_label("Слово активации"))
                .child(Input::new(&self.wake_input).w_full())
                .child(Button::new("save-profile").primary().label("Сохранить профиль")
                    .on_click(cx.listener(|this, _, _, cx| this.save_profile(cx)))))
            .child(card(p)
                .child(section("Голос и модель"))
                .child(toggle_row("toggle-focus", "Один собеседник", "Сравнивать реплики с первым голосом до паузы в 90 секунд.", self.settings.speaker_focus))
                .child(toggle_row("toggle-tts","Озвучивать ответы","Читать ответы голосом Джарвиса",self.settings.tts_speak_answers))
                .child(toggle_row("toggle-llm-source","Облачная модель",if self.settings.llm_source=="cloud"{"Запросы получает выбранный провайдер"}else{"Ответы генерируются на этом компьютере"},self.settings.llm_source=="cloud"))
                .child(div().text_xs().text_color(p.text_muted).child(format!("Текущая модель: {}", self.status.llm_model.clone().unwrap_or_else(|| "не выбрана".into())))))
            .child(card(p)
                .child(section("Провайдеры и модели"))
                .child(div().text_xs().text_color(p.text_muted).child("Выберите провайдера, укажите ключ и сохраните модель. Для ответов через API включите «Облачная модель». Локальный профиль сохранится."))
                .child(field_label("Локальная LLM"))
                .child(self.local_picker(cx))
                .child(field_label("Облачный провайдер"))
                .child(picker)
                .when(self.provider=="custom",|card|card.child(field_label("Адрес совместимого API")).child(Input::new(&self.cloud_url_input).w_full()))
                .when(self.provider!="custom",|card|card.child(div().text_xs().text_color(p.text_muted).whitespace_normal().child(self.cloud_url_input.read(cx).value().to_string())))
                .child(field_label("API-ключ · скрыт"))
                .child(Input::new(&self.cloud_key_input).w_full())
                .when(self.provider=="gigachat",|card|card.child(field_label("GigaChat scope")).child(Input::new(&self.cloud_scope_input).w_full()))
                .when(self.provider=="yandex",|card|card.child(field_label("ID каталога Яндекса")).child(Input::new(&self.cloud_folder_input).w_full()))
                .child(field_label("Облачная модель"))
                .child(Input::new(&self.cloud_model_input).w_full())
                .child(div().flex().flex_col().gap_2().w_full()
                    .child(Button::new("fetch-cloud-models").label(if self.cloud_models_loading { "Запрашиваю…" } else { "Получить список моделей" })
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_cloud_models(cx))))
                    .child(Button::new("save-model-settings").primary().label("Сохранить модели")
                        .on_click(cx.listener(|this, _, _, cx| this.save_model_settings(cx)))))
                .child(div().flex().flex_col().gap_1().children(self.cloud_models.iter().take(30).enumerate().map(|(index, model)| {
                    let selected = model.clone();
                    Button::new(format!("choose-cloud-model-{index}")).compact().label(model.chars().take(52).collect::<String>())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.cloud_model_input.update(cx, |state, cx| state.set_value(selected.as_str(), window, cx));
                            cx.notify();
                        }))
                }))))
            .child(card(p)
                .child(section("Разрешения"))
                .child(div().text_sm().text_color(p.accent).child("Агент · Файлы только для чтения"))
                .child(div().text_xs().text_color(p.text_muted).whitespace_normal().child("Доступны поиск, чтение и открытие документов. Запись, удаление и произвольные скрипты отключены."))
                .child(toggle_row("toggle-telegram","Команды из Telegram","Выполнять запросы из разрешённых чатов",self.settings.telegram_execute))
                .child(div().text_xs().whitespace_normal().text_color(p.text_muted).child("Включайте удалённое управление только для доверенных чатов.")))
            .child(Button::new("open-data-folder").label("Открыть папку данных Jarvis")
                .on_click(cx.listener(|_, _, _, _| backend::open_path(&jarvis_core::paths::app_data_dir().display().to_string()))))
            .into_any_element()
    }
}

//! Выполнение действия агентом: модель -> инструмент -> наблюдение.

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn run_action(
    shared: &SharedLlm,
    system: &str,
    prompt: &str,
    confidence: f32,
    audio_tx: &Sender<AudioMessage>,
    events: &EventTx,
    cancel: &Arc<AtomicBool>,
    history: &Arc<std::sync::Mutex<Vec<ChatTurn>>>,
) {
    println!("🤖 Вопрос к LLM: \"{prompt}\"");
    // Новый запрос пользователя — новая задача: флаг отмены автоматизации от
    // прошлого «стоп» снят, экран снова можно трогать.
    crate::agent::auto::clear_cancel();
    // Контекст задачи: последние обмены из общей истории. Уточнения,
    // местоимения и продолжения («а теперь закрой его») относятся к
    // текущей задаче, а не начинаются с нуля.
    let loop_history: Vec<ChatTurn> = {
        let buf = history.lock().unwrap_or_else(|e| e.into_inner());
        buf.iter().rev().take(6).rev().cloned().collect()
    };
    let mut loop_history = loop_history;
    // Наблюдение до действия: агент видит окна, плеер, буфер и счётчики,
    // а не угадывает состояние системы по названию просьбы.
    let observe_now = || crate::net::observe::brief(&crate::net::observe::snapshot());
    // Детали просьбы: что пользователь уже назвал. Модель видит их и не
    // переспрашивает то, что сказано, — правило работает для любой команды.
    let note = crate::io::request::details_of(prompt).note();
    let mut user_msg = if note.is_empty() {
        format!("{}\n\n{}", prompt, observe_now())
    } else {
        format!("{}\n{}\n\n{}", prompt, note, observe_now())
    };
    // Промпт шага не постоянен: после веб-поиска переключаемся на веб-промпт
    // (ответ строго по результатам), иначе модель продолжает «задачу».
    let mut active_system: String = system.to_string();
    // Режим исследования: web_search возвращает сниппеты модели для новых
    // поисков, а не сразу в озвучку (см. ветку WebSearch ниже).
    let research = system == RESEARCH_SYSTEM_PROMPT;
    let mut active_task: Option<crate::io::tasks::Task> = None;
    let mut nudged = false;
    // Дожим отдельно: модель могла ответить текстом на первом шаге, а
    // потом — застрявшим вызовом. Это разные ситуации.
    let mut call_nudged = false;
    let mut done_calls: Vec<String> = Vec::new();
    // Шаги задачи для обучаемой памяти: кешируется вся цепочка, а не
    // первый шаг. Иначе повтор запроса отрабатывал только первый вызов
    // и обрывался, не доходя до остальных действий.
    let mut learned_steps: Vec<tools::ToolCall> = Vec::new();
    // Запомнить задачу целиком: цепочка обратимых шагов.
    let remember_task = |steps: &[tools::ToolCall]| {
        if steps.is_empty() {
            return;
        }
        if crate::core::learned::remember(prompt, steps) {
            println!("🧠 Запомнил: «{prompt}» → {} шагов без LLM", steps.len());
        }
    };
    // Отказы browser_js подряд: без доступа к JavaScript модель пробовала
    // снова и снова, пока не кончались шаги. Три честных отказа — достаточно,
    // чтобы остановиться и объяснить причину.
    let mut browser_js_failures = 0usize;
    // Пустые ответы модели: ход не должен заканчиваться тишиной (P1).
    let mut empty_guard = EmptyGuard::new();
    // Последнее выполненное действие — для честного «остановился на шаге N».
    let mut last_action = String::new();
    // Застревание видно и по результату: девять разных формулировок
    // селектора с одинаковым «undefined» детектор по вызовам не ловил —
    // он смотрел на текст вызова, а не на ответ (LG-3).
    let mut blank_streak = 0usize;
    let mut same_result_streak = 0usize;
    let mut last_result_hash: Option<u64> = None;
    // Действие с побочным эффектом, повтор которого мы отказались
    // выполнять: второй такой отказ — уже застревание.
    let mut refused_key: Option<String> = None;
    // Страницы, уже открытые в этом цикле: тот же адрес второй раз не
    // открываем. Разные пути одного сайта — разные страницы, их можно.
    let mut opened_pages: Vec<String> = Vec::new();
    let mut searched = false;
    // Была ли в этой задаче попытка включить воспроизведение. Без неё
    // «музыка играет» — это трек с прошлой задачи, а не доказательство,
    // что новая песня найдена.
    let mut playback_attempted = false;
    // Роутер не был уверен, что это действие. Тогда prefill не форсируем:
    // если модель хочет ответить текстом — пусть ответит, это дешевле, чем
    // выдуманный tool-вызов, из-за которого пользователь слышит чушь.
    let force_tool = confidence >= FORCE_TOOL_CONFIDENCE;
    // Диагностика выбора: вердикт роутера виден в журнале UI.
    let _ = events.send(JarvisEvent::RouterVerdict {
        intent: "action".into(),
        confidence,
        force_tool,
    });
    // «Открой сайт X в сафари»: слово браузера не должно попадать ни в поиск,
    // ни в ключ кэша сайтов, а сам браузер передаётся в open_url.
    let (site_prompt_owned, browser_hint) = crate::tools::tool_guard::strip_browser_phrase(prompt);
    let site_prompt: &str = site_prompt_owned.as_str();
    let site_request = looks_like_site_request(prompt);
    // Быстрый путь без модели — только для чистого «открой сайт X»: у
    // составной просьбы («открой сайт ютуб и найди кота») он потерял бы
    // вторую половину так же, как старый кэш.
    let fast_site = site_request
        && has_site_word(&prompt.to_lowercase())
        && crate::io::site_cache::is_pure_open_request(prompt);
    let mut prefetch = if site_request {
        let query = crate::io::site_cache::search_query(site_prompt);
        if query.is_empty() {
            None
        } else {
            Some(std::thread::spawn(move || {
                crate::net::web::search(&query, 5).ok()
            }))
        }
    } else {
        None
    };

    // Uzu не умеет prefill, поэтому SITE_OPEN_PREFILL там не срабатывает и
    // модель сама выбирает инструмент («открой сайт X в сафари» превращалось
    // в open_app + ui_task). Адрес для «открой сайт …» не требует LLM: берём
    // его из выдачи поиска, которая уже запущена, и открываем сразу.
    if fast_site && config::backend() == "uzu" {
        let hits = take_search(&mut prefetch, site_prompt);
        if !hits.is_empty() {
            let (candidate, confirmed) = verify_site_url(site_prompt, "", &hits);
            let final_url = resolve_site_url(&candidate, confirmed, &hits);
            println!("🎯 Сайт без LLM (бэкенд без prefill): {final_url}");
            let outcome = tools::execute(
                tools::ToolCall::OpenUrl {
                    url: final_url.clone(),
                    browser: browser_hint.clone(),
                },
                audio_tx,
                events,
            );
            if outcome.ok && confirmed {
                crate::io::site_cache::remember(
                    site_prompt,
                    &site_root(&final_url).unwrap_or(final_url),
                );
            }
            speak_cancelable(audio_tx, events, &outcome.speech, cancel);
            commit_action_history(history, prompt, &outcome.speech);
            return;
        }
    }

    // Фиксированного потолка шагов нет: задача заканчивается, когда модель
    // подтвердила результат или сработал детектор застревания. Число шагов —
    // плохой ограничитель: настоящая работа занимает десятки шагов (открыть
    // сайт, прочитать страницу, найти элемент в DOM, нажать, проверить), и
    // потолок обрывал её на полпути. От бесконечного цикла защищают
    // содержательные проверки: три одинаковых вызова подряд, три пустых или
    // одинаковых результата, серия провалов browser_js и отмена.
    for step in 1usize.. {
        // Между шагами агент ждёт модель — это минуты на облаке. Без такой
        // пометки пауза выглядит как зависание.
        if step > 1 {
            println!("🔁 Шаг {step}: прошу модель о следующем действии");
        }
        let mut used_prefill: Option<&'static str> = None;
        let generated = {
            // Неудачная загрузка выбранного бэкенда (или ещё не скачанная
            // модель) — честный отказ и в агентном цикле: без проверки цикл
            // уводил бы вопрос в старый движок из слота, игнорируя выбор
            // пользователя.
            if shared.failed.load(Ordering::SeqCst) || shared.missing.load(Ordering::SeqCst) {
                report_engine_unavailable(shared, &events, &audio_tx);
                return;
            }
            let Some(mut guard) =
                wait_for_engine(shared, Duration::from_secs(LLM_WAIT_TIMEOUT_SECS))
            else {
                report_engine_unavailable(shared, &events, &audio_tx);
                return;
            };
            let Some(engine) = guard.as_mut() else {
                return;
            };
            let progress = |full: &str| {
                let _ = events.send(JarvisEvent::LlmChunk {
                    text: full.to_string(),
                });
            };

            if step == 1 && force_tool {
                let prefill = if fast_site {
                    SITE_OPEN_PREFILL
                } else {
                    TOOL_PREFILL
                };
                used_prefill = Some(prefill);
                engine.generate_streaming_with_prefill(
                    &active_system,
                    &loop_history,
                    &user_msg,
                    Some(action_params()),
                    cancel,
                    prefill,
                    |_| {},
                    progress,
                )
            } else {
                engine.generate_streaming_with_params(
                    &active_system,
                    &loop_history,
                    &user_msg,
                    Some(action_params()),
                    cancel,
                    |_| {},
                    progress,
                )
            }
        };

        let text = match generated {
            Ok(t) => t,
            Err(e) => {
                eprintln!("⚠️ Ошибка генерации LLM: {e}");
                let _ = events.send(JarvisEvent::Error {
                    message: format!("Ошибка LLM: {e}"),
                });
                return;
            }
        };

        // Отмена обрывает генерацию на полуслове: достраивать обрезанный
        // JSON (parse_lenient) и исполнять его нельзя — усечённый shell.cmd
        // становится другой командой.
        if cancel.load(Ordering::Relaxed) {
            println!("🛫 Отменено пользователем — ответ не разбирается и не исполняется");
            return;
        }
        // Candle дописывает prefill в промпт, но не в возвращаемый текст:
        // парсер видит «set_alarm","args":…</tool>» без головы
        // «<tool>{"name":"» — вызов не собирается, тратится дожим-переспрос.
        let text = match used_prefill {
            Some(prefill) => join_prefill(prefill, text),
            None => text,
        };
        let parsed = match tools::parse_lenient(&text) {
            tools::ToolParse::None => tools::parse_bare(&text),
            other => other,
        };
        match parsed {
            tools::ToolParse::Call(tools::ToolCall::TaskRun { id }) => {
                let task = id
                    .and_then(crate::io::tasks::find)
                    .filter(|t| !t.done)
                    .or_else(|| crate::io::tasks::pending().into_iter().next());
                let Some(task) = task else {
                    speak(audio_tx, events, &crate::io::tasks::speak_next());
                    return;
                };
                println!("▶️ Задача {}: {}", task.id, task.text);
                loop_history.push((user_msg.clone(), step_note(&text)));
                user_msg = format!(
                    "Задача {}: {}\nВыполни её инструментами, шаг за шагом. \
                     Когда всё готово — ответь одним коротким предложением без tool.",
                    task.id, task.text
                );
                active_task = Some(task);
            }

            tools::ToolParse::Call(call) => {
                println!("🔧 Tool call (шаг {step}): {call:?}");
                // Алиас сайта («мэш», «меш») → настоящий адрес из словаря.
                // Разбор здесь, а не в инструменте: дальше по коду адрес идёт
                // в кэш сайтов («https://mash/» сайтом не является) и в
                // проверку «не угадывай адрес», где выдача поиска перебила бы
                // адрес словаря.
                let mut alias_resolved = false;
                let call = match call {
                    tools::ToolCall::OpenUrl { url, browser } => {
                        let from_dict = crate::io::site_cache::alias_url(&url);
                        let url = match from_dict {
                            Some(real) => {
                                println!("🔗 Словарь сайтов: {url} → {real}");
                                alias_resolved = true;
                                real
                            }
                            None => url,
                        };
                        tools::ToolCall::OpenUrl { url, browser }
                    }
                    other => other,
                };
                let mut cache_url: Option<String> = None;
                let mut cache_confirmed = false;
                let call = match call {
                    tools::ToolCall::OpenUrl { url, browser } if !searched && !alias_resolved => {
                        let browser = browser.or_else(|| browser_hint.clone());
                        match explicit_domain(site_prompt) {
                            Some(domain) => {
                                let exact = format!("https://{domain}/");
                                cache_url = Some(exact.clone());
                                cache_confirmed = true; // домен назван явно
                                tools::ToolCall::OpenUrl {
                                    url: exact,
                                    browser,
                                }
                            }
                            None => {
                                let hits = take_search(&mut prefetch, site_prompt);
                                let (candidate, confirmed) =
                                    verify_site_url(site_prompt, &url, &hits);
                                // Модель выдумывает адреса («дипсика» → Dipstick
                                // на вики): если выдача её не подтвердила,
                                // открываем верхний результат поиска — поисковик
                                // понимает «дипсика» лучше маленькой модели.
                                let final_url = resolve_site_url(&candidate, confirmed, &hits);
                                if final_url != url {
                                    println!("🎯 Беру адрес из выдачи: {final_url}");
                                }
                                // Кэш — про сайт, а не про раздел: запоминаем
                                // корень, иначе «открой музыку» однажды
                                // откроет случайную внутреннюю страницу.
                                cache_url = if confirmed {
                                    site_root(&final_url)
                                } else {
                                    None
                                };
                                cache_confirmed = confirmed;
                                tools::ToolCall::OpenUrl {
                                    url: final_url,
                                    browser,
                                }
                            }
                        }
                    }
                    other => {
                        let other = match other {
                            tools::ToolCall::OpenUrl { url, browser: None }
                                if browser_hint.is_some() =>
                            {
                                tools::ToolCall::OpenUrl {
                                    url,
                                    browser: browser_hint.clone(),
                                }
                            }
                            o => o,
                        };
                        if let tools::ToolCall::OpenUrl { url, .. } = &other {
                            // Повторное открытие сайта в том же цикле — модель
                            // уже назвала конкретный адрес: считаем явным.
                            // В кэш кладём корень сайта, не раздел.
                            cache_url = site_root(url);
                            cache_confirmed = true;
                        }
                        other
                    }
                };
                // web_search с пустым запросом (частый паттерн 2B): запрос —
                // сама фраза пользователя, а не провал парсинга.
                let call = match call {
                    tools::ToolCall::WebSearch { query }
                        if query.trim().is_empty() && !searched =>
                    {
                        tools::ToolCall::WebSearch {
                            query: prompt.to_string(),
                        }
                    }
                    other => other,
                };
                if let tools::ToolCall::WebSearch { .. } = &call {
                    searched = true;
                }

                // Тот же сайт в этом же цикле открывать второй раз незачем:
                // модель повторяла один и тот же адрес и «открывала» его снова
                // и снова. Сайт уже открыт — говорим об этом модели и идём
                // дальше, не открывая его второй раз.
                if let tools::ToolCall::OpenUrl { url, .. } = &call {
                    if let Some(page) = page_already_opened(&opened_pages, url) {
                        println!("🛑 Страница {page} уже открыта в этом цикле — повтор пропущен");
                        user_msg = format!(
                            "Страница {page} уже открыта в этом цикле. Не открывай её снова. \
                             Чтобы перейти в другой раздел сайта, открой его точный адрес; чтобы \
                             прочитать или нажать на странице — используй read_page или browser_js."
                        );
                        loop_history.push((user_msg.clone(), step_note(&text)));
                        continue;
                    }
                }

                // Адрес раздела не угадываем: если модель выдумала путь,
                // которого нет среди ссылок открытой страницы, — отказ с
                // подсказкой, а не открытие. Адрес, названный пользователем,
                // проверку проходит мимо: там никто ничего не угадывал (LG-8).
                if let tools::ToolCall::OpenUrl { url, .. } = &call
                    && !url_named_by_user(url, &prompt)
                    && let Err(reason) = crate::platform::check_navigable_url(url)
                {
                    println!("🛑 open_url отклонён: {reason}");
                    user_msg = format!(
                        "Не открываю {url}: {reason}. Возьми точную ссылку со страницы \
                         или нажми нужный раздел на сайте."
                    );
                    loop_history.push((user_msg.clone(), step_note(&text)));
                    continue;
                }

                // Что просил пользователь от плеера: по этому и понятно, что
                // задача уже выполнена (LG-6).
                let goal = tools::playback_goal(&prompt);
                let call = match call {
                    tools::ToolCall::BrowserJs {
                        code, app, expect, ..
                    } => tools::ToolCall::BrowserJs {
                        code,
                        app,
                        expect,
                        goal,
                    },
                    other => other,
                };

                let call_key = format!("{call:?}");
                // Один повтор — это ещё не цикл: страница могла не успеть
                // загрузиться, и второй wait/опрос законен. Останавливаемся
                // на третьем одинаковом вызове подряд по счёту.
                // «Подряд» — это два последних вызова, а не вся история цикла.
                // Раньше считались все вхождения, и легитимный паттерн
                // «подождал → проверил → подождал → проверил» убивал задачу
                // на третьем одинаковом вызове за шаг (LG-2).
                let repeats = done_calls
                    .iter()
                    .rev()
                    .take(2)
                    .filter(|key| *key == &call_key)
                    .count();
                // Действие с побочным эффектом второй раз не выполняем:
                // «добавить в корзину» дважды — это уже другая операция.
                // Вместо повтора модель получает требование проверить
                // результат (LG-3).
                if repeats >= 1 && tools::is_side_effect_call(&call) {
                    done_calls.push(call_key.clone());
                    if refused_key.as_deref() == Some(call_key.as_str()) {
                        let speech = format!(
                            "Действие «{}» повторяется, а выполнять его ещё раз опасно: \
                             может сработать дважды. Останавливаюсь.",
                            tools::tool_name_public(&call)
                        );
                        println!("🛑 Повтор действия с побочным эффектом: {call_key}");
                        if let Some(task) = active_task.take() {
                            offer_close_task(audio_tx, events, &task);
                        } else {
                            speak_cancelable(audio_tx, events, &speech, cancel);
                        }
                        commit_action_history(history, prompt, &speech);
                        return;
                    }
                    refused_key = Some(call_key.clone());
                    user_msg = "Это действие уже выполнялось в предыдущем шаге, и я НЕ стал \
                        выполнять его снова: повтор может сработать дважды (двойной клик, \
                        двойное добавление в корзину). Проверь результат (browser_js с expect) \
                        и скажи, что видишь."
                        .to_string();
                    loop_history.push((user_msg.clone(), step_note(&text)));
                    continue;
                }
                refused_key = None;
                if repeats >= 2 {
                    println!("🛑 Команда повторена {repeats} раза — цикл прерван: {call_key}");
                    if let Some(task) = active_task.take() {
                        offer_close_task(audio_tx, events, &task);
                    } else {
                        speak_cancelable(
                            audio_tx,
                            events,
                            "Повторяю одну и ту же команду. Останавливаюсь.",
                            cancel,
                        );
                    }
                    return;
                }
                done_calls.push(call_key.clone());

                let playback_try = tools::is_playback_attempt(&call);
                let outcome = tools::execute(call.clone(), audio_tx, events);
                // Последнее действие — для финального «остановился на шаге N».
                last_action = format!(
                    "{} ({})",
                    tools::tool_name_public(&call),
                    outcome.speech.chars().take(60).collect::<String>()
                );
                // Вход в аккаунт mos.ru: автодействия останавливаются, пароли
                // и коды вводит только сам пользователь. Проверяем после
                // действий, которые могли увести на другую страницу: сама
                // проверка стоит вызова браузера через osascript.
                if matches!(
                    &call,
                    tools::ToolCall::OpenUrl { .. } | tools::ToolCall::BrowserJs { .. }
                ) && let Some(hint) = crate::platform::login_required()
                {
                    println!("🛑 {hint}");
                    speak_cancelable(audio_tx, events, &hint, cancel);
                    commit_action_history(history, prompt, &hint);
                    return;
                }
                if playback_try && outcome.ok {
                    playback_attempted = true;
                }
                // Успешный шаг — часть задачи: именно она попадёт в
                // память, когда задача дойдёт до конца.
                if outcome.ok {
                    learned_steps.push(call.clone());
                }
                // Задача выполнена: музыка играет. Неважно, началась она в
                // этом вызове или раньше (поиск + Enter) — крутить дальше
                // нельзя: следующий переход или клик остановит воспроизведение.
                // Но уже игравший трек с прошлой задачи успехом не считается:
                // нужна попытка включить именно эту песню.
                if playback_done(goal, playback_attempted, &outcome) {
                    let speech = "Музыка играет — задача выполнена.".to_string();
                    remember_task(&learned_steps);
                    println!("✅ Задача выполнена: {speech}");
                    if let Some(task) = active_task.take() {
                        offer_close_task(audio_tx, events, &task);
                    } else {
                        speak_cancelable(audio_tx, events, &speech, cancel);
                    }
                    commit_action_history(history, prompt, &speech);
                    return;
                }
                // Застревание ловим и по ответу: пустая серия и три одинаковых
                // ответа подряд — это модель тыкает вслепую (LG-3).
                if outcome.blank {
                    blank_streak += 1;
                } else {
                    blank_streak = 0;
                }
                let hash = result_hash(&outcome.detail);
                if last_result_hash == Some(hash) {
                    same_result_streak += 1;
                } else {
                    same_result_streak = 1;
                    last_result_hash = Some(hash);
                }
                // Страницу считаем открытой только после успеха: иначе
                // неудачный open_url запирал повторную попытку («уже открыта»),
                // хотя ничего не открылось.
                if outcome.ok
                    && let tools::ToolCall::OpenUrl { url, .. } = &call
                    && let Some(page) = page_key(url)
                {
                    opened_pages.push(page);
                }
                if let (Some(url), true) = (cache_url, cache_confirmed)
                    && outcome.ok
                {
                    crate::io::site_cache::remember(site_prompt, &url);
                }
                // JavaScript не выполняется (нет разрешения, битый код) —
                // считаем подряд идущие отказы; после третьего останавливаемся,
                // а не жжём оставшиеся шаги на те же грабли.
                if matches!(&call, tools::ToolCall::BrowserJs { .. }) {
                    if outcome.ok {
                        browser_js_failures = 0;
                    } else {
                        browser_js_failures += 1;
                        if browser_js_failures >= 3 {
                            // Причина — в detail (ошибка JS, ответ браузера),
                            // а не в общем «не выполнился»: иначе пользователь
                            // слышит отказ без объяснения.
                            let reason = if outcome.detail.trim().is_empty() {
                                outcome.speech.as_str()
                            } else {
                                outcome.detail.trim()
                            };
                            let reason: String = reason.chars().take(300).collect();
                            let speech = format!(
                                "JavaScript в браузере не выполняется: {reason}. Останавливаюсь."
                            );
                            if let Some(task) = active_task.take() {
                                offer_close_task(audio_tx, events, &task);
                            } else {
                                speak_cancelable(audio_tx, events, &speech, cancel);
                            }
                            commit_action_history(history, prompt, &speech);
                            return;
                        }
                    }
                }
                // Застревание по ответу: пустая серия или три одинаковых
                // ответа подряд. Модель девять шагов подряд тыкала в DOM и
                // получала одно и то же — раньше это проходило как работа.
                if blank_streak >= 3 || same_result_streak >= 3 {
                    let reason = if blank_streak >= 3 {
                        "три ответа подряд без результата"
                    } else {
                        "три одинаковых ответа подряд"
                    };
                    let speech = format!("Страница не отвечает ({reason}). Останавливаюсь.");
                    println!("🛑 Застревание: {reason}");
                    if let Some(task) = active_task.take() {
                        offer_close_task(audio_tx, events, &task);
                    } else {
                        speak_cancelable(audio_tx, events, &speech, cancel);
                    }
                    commit_action_history(history, prompt, &speech);
                    return;
                }
                if !needs_next_step(&call, &outcome) {
                    // Задача закончилась этим шагом — её можно заучить
                    // целиком (память сама откажется, если среди шагов
                    // есть необратимые: shell, файлы, отправка наружу).
                    remember_task(&learned_steps);
                    if let Some(task) = active_task.take() {
                        offer_close_task(audio_tx, events, &task);
                    } else {
                        speak_cancelable(audio_tx, events, &outcome.speech, cancel);
                    }
                    commit_action_history(history, prompt, &outcome.speech);
                    return;
                }
                loop_history.push((user_msg.clone(), step_note(&text)));
                if matches!(&call, tools::ToolCall::WebSearch { .. }) && !research {
                    // Результаты поиска — не «продолжай задачу», а материал
                    // для ответа: переключаемся на веб-промпт и отдаём
                    // сниппеты целиком. Голые заголовки модель 2B превращает
                    // в выдумку по названию («азартный досоло» про Руми-куб).
                    active_system = format!(
                        "{}\nСегодняшняя дата: {}.",
                        WEB_SYSTEM_PROMPT,
                        crate::core::text::today_russian()
                    );
                    user_msg = untrusted_block("поиск", &outcome.detail);
                } else if matches!(&call, tools::ToolCall::WebSearch { .. }) {
                    // Исследование: сниппеты возвращаются модели как материал,
                    // следующий шаг — новый web_search или финальная сводка.
                    active_system = format!(
                        "{}\nСегодняшняя дата: {}.",
                        RESEARCH_SYSTEM_PROMPT,
                        crate::core::text::today_russian()
                    );
                    loop_history.push((user_msg.clone(), step_note(&text)));
                    user_msg = format!(
                        "Результаты поиска:\n{}\n\nПродолжай: если данных мало — ещё web_search по новой формулировке;                          если достаточно — финальная сводка текстом (вывод, факты, источники доменами), без tool.",
                        untrusted_block(
                            "поиск",
                            &outcome.detail.chars().take(3000).collect::<String>()
                        )
                    );
                } else {
                    // Результат шага + свежее наблюдение среды: сравнение с
                    // целью по факту, а не по памяти модели.
                    let brief_limit = match &call {
                        tools::ToolCall::ReadPage { .. } | tools::ToolCall::BrowserJs { .. } => {
                            OBSERVATION_DETAIL_IN_PROMPT
                        }
                        _ => TOOL_DETAIL_IN_PROMPT,
                    };
                    // Обрезка по границе слова и с пометкой: модель должна
                    // видеть, что текст обрезан, и не достраивать хвост.
                    let brief =
                        crate::core::text::truncate_with_marker(&outcome.detail, brief_limit);
                    // Ответ извне — это данные: помечаем их разделителями,
                    // чтобы инструкция на странице не стала командой (CR-4).
                    let brief = match untrusted_source(&call) {
                        Some(source) => untrusted_block(source, &brief),
                        None => brief,
                    };
                    let status_note = if outcome.ok {
                        "успех"
                    } else {
                        "НЕУДАЧА"
                    };
                    let empty_note = if outcome.ok && brief.trim().is_empty() {
                        " Команда ничего не вывела — это нормально, она уже выполнена."
                    } else {
                        ""
                    };
                    // Провал open_app — не повод открывать что-то другое:
                    // ни приложение, ни сайт, ни файл вместо несуществующей
                    // программы. Пользователь должен услышать честную причину.
                    let app_note =
                        if matches!(&call, tools::ToolCall::OpenApp { .. }) && !outcome.ok {
                            " Приложение не найдено. НЕ открывай вместо него другое приложение, \
                             сайт или файл и не выдумывай имена. Скажи пользователю, что это \
                             приложение не найдено."
                        } else if matches!(
                            &call,
                            tools::ToolCall::UiClick { .. }
                                | tools::ToolCall::UiType { .. }
                                | tools::ToolCall::UiMenu { .. }
                        ) && !outcome.ok
                        {
                            " Действие на экране не удалось. Сперва ui_read — узнай реальные \
                             имена элементов, затем попробуй другое имя/роль или другой путь \
                             (applescript, desktop_input с точными координатами). \
                             Скажи пользователю причину."
                        } else {
                            ""
                        };
                    let done_list = done_calls.join("; ");
                    // Перечитывание после шага — обязательная часть цикла:
                    // модель сверяет цель с фактом, а не с памятью. Снимок
                    // окружения на macOS снимается несколько секунд (доступ
                    // к окнам медленный) — говорим об этом, иначе пауза
                    // выглядит как зависание.
                    println!("🔭 Шаг {step}: смотрю обстановку");
                    let observation = observe_now();
                    user_msg = format!(
                        "Результат инструмента ({status_note}): {brief}{empty_note}{app_note}\n\
                         Уже выполнено: {done_list}. Не повторяй эти команды.\n\
                         {observation}\n\
                         Сверь обстановка с целью: если цель ещё не подтверждена — следующий шаг; \
                         если подтверждена — ответь коротко, без tool."
                    );
                }
            }

            tools::ToolParse::Failed(reason) => {
                eprintln!("⚠️ Tool-вызов не разобран: {reason}");
                eprintln!("   сырой ответ: {text}");
                let _ = events.send(JarvisEvent::ToolParseFailed {
                    reason: reason.clone(),
                    raw: text.chars().take(400).collect(),
                });
                // Выдуманный инструмент может совпадать с командой
                // пользователя из commands.toml («Finder»): выполняем ЕЁ, а не
                // гуглим её название. Команды с поиском (web/search) не
                // берём: им нужна выдача для модели, а не голосовой ответ.
                if let Some((name, args)) = tools::raw_call(&text)
                    && let Ok(cfg) = crate::store::commands::CommandsConfig::load(
                        &crate::io::paths::commands_file(),
                    )
                    && let Some(cmd) = cfg.find_command_by_name(&name)
                    && !matches!(cmd.action_type.trim(), "web" | "search")
                {
                    println!(
                        "🔧 Выдуманный инструмент «{name}» — это команда «{}»: выполняю её",
                        cmd.name
                    );
                    let outcome =
                        crate::store::commands::run_command_from(&cfg, &cmd.name, &args, events);
                    speak(audio_tx, events, &outcome.speech);
                    return;
                }
                // Роутер не был уверен, а модель выдумала инструмент. Второй
                // раз требовать tool бессмысленно: отвечаем как на вопрос.
                if !force_tool && step == 1 {
                    println!("↩️ Неуверенный action + выдуманный tool — отвечаю текстом");
                    speak(
                        audio_tx,
                        events,
                        "Не понял, что именно сделать. Скажи точнее — что открыть или выполнить?",
                    );
                    return;
                }
                if step == 1 && !nudged {
                    nudged = true;
                    loop_history.push((user_msg.clone(), step_note(&text)));
                    // Подсказка держит модель на цели: выдуманного инструмента
                    // нет — исполняй цель реальным инструментом из списка, а
                    // не гугли его название и не рассказывай про него.
                    // Подсказка зависит от причины: «нет такого инструмента» и
                    // «не хватает поля» — разные ошибки, и модель должна
                    // исправлять их по-разному.
                    let advice = if reason.starts_with("неизвестный инструмент")
                    {
                        "Такого инструмента нет."
                    } else {
                        "Инструмент есть, но аргументы разобраны неверно — повтори с недостающими полями."
                    };
                    user_msg = format!(
                        "Твой tool-блок не разобран: {reason}. {advice} \
                         Цель пользователя: {prompt}. Выбери реальный инструмент строго из \
                         списка системного промпта, который исполняет эту цель, и ответь \
                         ОДНИМ корректным tool-блоком вида \
                         <tool>{{\"name\":\"open_url\",\"args\":{{...}}}}</tool>. \
                         Не гугли название выдуманного инструмента и не описывай его."
                    );
                    continue;
                }
                speak(audio_tx, events, &tools::failure_speech(&text, &reason));
                return;
            }

            tools::ToolParse::None => {
                println!("🗣 LLM без tool: {text}");
                // Отмена («стоп») превыше всего: никакой дожим, никакая речь.
                if cancel.load(Ordering::Relaxed) {
                    println!("🛫 Отменено пользователем — выходим без озвучки");
                    return;
                }
                // Пустой ответ (0 символов, без tool-блока) — это ошибка
                // генерации, а не успех: пользователь слышал тишину, а ход
                // считался выполненным. Повторяем с подсказкой в контексте,
                // и только потом говорим, на чём остановились.
                match empty_guard.on_answer(&text) {
                    EmptyDecision::Answer => {}
                    EmptyDecision::Retry => {
                        println!("⚠️ Пустой ответ модели — повтор {}", empty_guard.empties());
                        loop_history.push((user_msg.clone(), "[ответ пуст]".to_string()));
                        user_msg = format!("{EMPTY_ANSWER_HINT}\n\n{user_msg}");
                        continue;
                    }
                    EmptyDecision::Stop => {
                        let speech = empty_answer_fallback(step, &last_action);
                        println!("🛑 {speech}");
                        speak_cancelable(audio_tx, events, &speech, cancel);
                        commit_action_history(history, prompt, &speech);
                        return;
                    }
                }
                // Модель ответила вызовом, но в чужом формате («[вызов: …]»).
                // Это не ответ, а застрявший вызов: показываем модели её
                // собственный текст и просим повторить в нашем формате —
                // иначе задача останется невыполненной.
                if !call_nudged && tools::looks_like_call(&text) {
                    call_nudged = true;
                    println!("↩️ Ответ похож на вызов инструмента — прошу повторить");
                    loop_history.push((user_msg.clone(), step_note(&text)));
                    let shown: String = text.chars().take(300).collect();
                    user_msg = format!(
                        "Ты ответил не текстом, а вызовом в незнакомом формате: {shown}. \
                         Повтори этот вызов ОДНИМ корректным tool-блоком вида \
                         <tool>{{\"name\":\"ИМЯ\",\"args\":{{...}}}}</tool> — без единого слова."
                    );
                    continue;
                }
                // Повторный вызов в чужом формате — озвучивать сырой JSON
                // нельзя: пользователь услышит мусор вместо ответа.
                if tools::looks_like_call(&text) {
                    speak_cancelable(
                        audio_tx,
                        events,
                        "Не понял команду: вызов инструмента не разобран.",
                        cancel,
                    );
                    return;
                }
                // Если роутер сомневался — текстовый ответ и есть правильный
                // исход, дожимать tool-блок не нужно.
                if step == 1 && !nudged && !text.trim().is_empty() && force_tool {
                    nudged = true;
                    loop_history.push((user_msg.clone(), step_note(&text)));
                    user_msg = "Пользователь просил выполнить действие, а ты ответил \
                        текстом. Ответь ТОЛЬКО одним tool-блоком \
                        <tool>{\"name\":\"...\",\"args\":{...}}</tool> — без единого слова."
                        .to_string();
                    continue;
                }
                // Модель закончила задачу текстом: заучиваем всю цепочку
                // выполненных шагов, чтобы повтор запроса отработал так же.
                remember_task(&learned_steps);
                match active_task.take() {
                    Some(task) => offer_close_task(audio_tx, events, &task),
                    None => speak_cancelable(audio_tx, events, &text, cancel),
                }
                // Итог действия — в общую историю: уточнения «открой его» и
                // «а теперь закрой» должны видеть, что именно выполнялось.
                commit_action_history(history, prompt, &text);
                return;
            }
        }
    }
}

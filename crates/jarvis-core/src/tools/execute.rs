//! Исполнение инструмента: проверки, события, верификация.
use super::aliases::shell_commands_in_script;
use super::fs::append_to_file;
use super::fs::apply_edit;
use super::fs::autostart_write_forbidden;
use super::fs::config_write_forbidden;
use super::fs::glob_in_path;
use super::fs::humanize_seconds;
use super::fs::list_dir;
use super::fs::plugin_write_forbidden;
use super::fs::read_lines;
use super::fs::search_in_path;
use super::helpers::UTILS_DEFAULT_TAB;
use super::helpers::UtilsTab;
use super::helpers::add_note_impl;
use super::helpers::create_event_impl;
use super::helpers::music_control_impl;
use super::naming::tool_name;
use super::naming::tool_summary;
use super::ui::canonical_ui_action;
use super::ui::canonical_ui_target;
use crate::audio::speech::AudioMessage;
use crate::io::shell::is_dangerous;
use crate::io::shell::parse_cd_target;
use crate::io::shell::resolve_path;
use crate::io::shell::run_shell;
use crate::io::shell::set_cwd;
use crate::io::shell::short_err;
use crate::net::permissions::scripting_allowed;
use crate::net::permissions::shell_allowed;
use crate::platform::PlaybackGoal;
use crate::store::events::EventTx;
use crate::store::events::JarvisEvent;
use crate::tools::tool_call::ToolCall;
use crate::tools::tool_call::ToolOutcome;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::Duration;

impl ToolCall {
    /// Выполнить инструмент — обёртка над [`execute`] для вызова из
    /// других модулей (например, run_command переиспользует url/app/shell).
    pub fn execute(self, audio_tx: &Sender<AudioMessage>, events: &EventTx) -> ToolOutcome {
        execute(self, audio_tx, events)
    }
}

/// Что просил пользователь от плеера.
///
/// Разбираем словами: модель маленькая, а решение о «уже достигнуто» —
/// не её вывод, а факт из текста просьбы.
pub fn playback_goal(request: &str) -> PlaybackGoal {
    let lower = request.to_lowercase();
    let words: Vec<String> = lower
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .collect();
    let has = |prefixes: &[&str]| {
        words
            .iter()
            .any(|w| prefixes.iter().any(|p| w.starts_with(p)))
    };
    // Про музыку вообще: «включи свет» — не про плеер.
    if !has(&[
        "музык",
        "плеер",
        "трек",
        "песн",
        "композиц",
        "альбом",
        "плейлист",
        "радио",
    ]) {
        return PlaybackGoal::Unknown;
    }
    if has(&[
        "пауза",
        "паузу",
        "приостанов",
        "останов",
        "замолч",
        "выключ",
        "стоп",
    ]) {
        return PlaybackGoal::Stopped;
    }
    if has(&[
        "включ",
        "поставь",
        "запуст",
        "играй",
        "слушай",
        "воспроизведи",
        "воспроиз",
        "проиграв",
    ]) {
        return PlaybackGoal::Playing;
    }
    PlaybackGoal::Unknown
}

/// Код пытается включить воспроизведение: клик по кнопке плеера или play().
///
/// Нужен, чтобы «музыка играет» считалось успехом только после попытки
/// включить её в этой задаче, а не из-за трека, оставшегося с прошлой.
pub fn is_playback_attempt(call: &ToolCall) -> bool {
    match call {
        ToolCall::BrowserJs { code, .. } => {
            let lower = code.to_lowercase();
            let acts = lower.contains(".click(") || lower.contains(".play(");
            acts && (lower.contains("play")
                || lower.contains("pause")
                || lower.contains("слуша")
                || lower.contains("воспроиз")
                || lower.contains("трек"))
        }
        ToolCall::MusicControl { action, .. } => {
            let action = action.to_lowercase();
            action.contains("play") || action.contains("включ")
        }
        _ => false,
    }
}

/// Вызов с побочным эффектом: повторять его вслепую нельзя.
///
/// Клик по «оплатить» или добавление в корзину дважды — это уже другая
/// операция, а не «ещё раз попробовать». Такие вызовы второй раз не
/// выполняются: агент получает требование проверить результат (LG-3).
pub fn is_side_effect_call(call: &ToolCall) -> bool {
    matches!(
        call,
        ToolCall::BrowserJs { .. }
            | ToolCall::MusicControl { .. }
            | ToolCall::DesktopInput { .. }
            | ToolCall::UiClick { .. }
            | ToolCall::UiType { .. }
            | ToolCall::FileWrite { .. }
            | ToolCall::FileAppend { .. }
            | ToolCall::FileEdit { .. }
            | ToolCall::SetVolume { .. }
            | ToolCall::SetBrightness { .. }
            | ToolCall::SendMessage { .. }
            | ToolCall::AppleScript { .. }
            | ToolCall::Shell { .. }
    )
}

/// window_impl сигнализирует неудачу строкой — превращаем в статус.
pub(super) fn window_text_failed(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "не удалось",
        "не нашла",
        "не нашёл",
        "не найден",
        "ошибка",
        "не могу",
        "нет окон",
        "не подтвердил",
        "не закрылось",
        "не свернулось",
        "не вернулось",
        "не доехало",
        "не встало",
        "не переключился",
        "не все окна",
        "не понял, на какой стол",
        "вкладка не изменилась",
        "не смог отправить сочетание",
    ]
    .iter()
    .any(|p| lower.contains(p))
}

/// Подпись окна-кандидата: заголовок и, если его нет в заголовке, имя
/// приложения. По этой подписи пользователь может ответить голосом.
pub(super) fn window_target_label(target: &crate::platform::WindowTarget) -> String {
    let title = target.title.trim();
    if title.is_empty() {
        return target.app.clone();
    }
    let app = target.app.trim();
    if app.is_empty() || title.to_lowercase().contains(&app.to_lowercase()) {
        title.to_string()
    } else {
        format!("{title} — {app}")
    }
}

/// Глагол для вопроса «какое окно …?».
pub(super) fn window_action_verb(action: &str) -> &'static str {
    let verb = action.split_whitespace().next().unwrap_or(action);
    match verb {
        "minimize" => "свернуть",
        "close" => "закрыть",
        "maximize" => "развернуть",
        "fullscreen" => "открыть на весь экран",
        "restore" => "вернуть",
        "focus" => "выбрать",
        "movetodesktop" => "перенести",
        "half_left" | "half_right" => "разместить",
        "tab_close" => "закрыть вкладку",
        "tab_close_all" => "закрыть все вкладки",
        "tab_restore" => "вернуть вкладку",
        "tab_new" => "открыть вкладку",
        "tab_next" | "tab_prev" => "переключить вкладку",
        "desktop_next" | "desktop_prev" => "переключить стол",
        "window_next" | "window_prev" => "переключить окно",
        _ => "выбрать",
    }
}

/// Спецификация инструмента по каноническому имени: встроенный реестр плюс
/// плагины. Композиция живёт здесь, на верхнем слое: `agent` знает только
/// встроенные инструменты, `plugins` — только свои, и они не зависят друг
/// от друга.
pub fn spec_for(name: &str) -> Option<crate::agent::ToolSpec> {
    #[cfg(not(target_os = "ios"))]
    if crate::net::plugins::is_plugin_tool(name) {
        return crate::net::plugins::spec(name);
    }
    crate::agent::builtin_spec(name)
}

pub fn execute(call: ToolCall, audio_tx: &Sender<AudioMessage>, events: &EventTx) -> ToolOutcome {
    let log = |msg: String| {
        let _ = events.send(JarvisEvent::Log { message: msg });
    };

    let _ = events.send(JarvisEvent::ActionStarted {
        tool: tool_name(&call),
        summary: tool_summary(&call),
    });

    let spec = spec_for(&tool_name(&call));
    let outcome = execute_inner(call.clone(), audio_tx, events, &log);
    // Verification Engine: постусловие инструмента проверяется до того,
    // как результат уйдёт пользователю. Успех без подтверждения — запрещён.
    let outcome = verify_outcome(&call, spec.as_ref(), outcome, &log);
    let _ = events.send(JarvisEvent::ActionResult {
        ok: outcome.ok,
        summary: outcome.speech.clone(),
    });
    outcome
}

/// Проверка постусловий по типу из реестра (`agent::Postcondition`).
/// Возвращает outcome с честным ok и доказательством в detail:
/// - FileContent: файл перечитывается, содержимое сверяется;
/// - EvidenceFile: скриншот обязан существовать и быть непустым;
/// - StateReadback: фактическое значение читается из системы;
/// - ProcessState/ExitCode: уже проверены в реализациях инструментов;
/// - None: проверить нечего — статус остаётся, но речь не усиливается.
/// Подтверждённый итог: статус «выполнено» и доказательство выставляет
/// только верификация постусловия — не инструмент и не модель.
pub(super) fn verified_outcome(mut outcome: ToolOutcome, evidence: String) -> ToolOutcome {
    outcome.status = crate::agent::ExecutionStatus::Succeeded;
    outcome.evidence = Some(evidence);
    outcome
}

pub(super) fn verify_outcome(
    call: &ToolCall,
    spec: Option<&crate::agent::ToolSpec>,
    outcome: ToolOutcome,
    log: &dyn Fn(String),
) -> ToolOutcome {
    use crate::agent::Postcondition;
    // Провал верификации смысла не меняет.
    if !outcome.ok {
        return outcome;
    }
    let Some(spec) = spec else {
        return outcome;
    };
    match spec.postcondition {
        Postcondition::FileContent => match call {
            ToolCall::FileWrite { path, content } => {
                let p = resolve_path(path);
                match std::fs::read_to_string(&p) {
                    Ok(actual) if actual == *content => verified_outcome(
                        outcome,
                        format!("файл перечитан: {p}, содержимое совпало"),
                    ),
                    Ok(_) => {
                        log(format!(
                            "⚠️ Верификация file_write: {p} не совпал с ожидаемым"
                        ));
                        ToolOutcome::fail(format!(
                            "Запись в {p} не подтвердилась: содержимое после записи другое"
                        ))
                    }
                    Err(e) => {
                        log(format!("⚠️ Верификация file_write: {p} не читается: {e}"));
                        ToolOutcome::fail(format!(
                            "Запись в {p} не подтвердилась: файл не читается"
                        ))
                    }
                }
            }
            ToolCall::FileAppend { path, content } => {
                let p = resolve_path(path);
                match std::fs::read_to_string(&p) {
                    // append_to_file дополняет недостающие \n по краям —
                    // допускаем их в проверке хвоста.
                    Ok(actual)
                        if actual.ends_with(content.as_str())
                            || actual.ends_with(&format!("{content}\n")) =>
                    {
                        verified_outcome(
                            outcome,
                            format!("файл перечитан: {p}, дописанное в хвосте"),
                        )
                    }
                    Ok(_) => {
                        log(format!(
                            "⚠️ Верификация file_append: {p} не содержит дописанного"
                        ));
                        ToolOutcome::fail(format!(
                            "Дописка в {p} не подтвердилась: содержимое в конце файла другое"
                        ))
                    }
                    Err(e) => ToolOutcome::fail(format!("Дописка в {p} не подтвердилась: {e}")),
                }
            }
            ToolCall::FileEdit { path, old, all, .. } => {
                let p = resolve_path(path);
                match std::fs::read_to_string(&p) {
                    Ok(actual) => {
                        let old_gone = if *all {
                            !actual.contains(old.as_str())
                        } else {
                            actual.matches(old.as_str()).count() <= 1
                        };
                        if old_gone {
                            verified_outcome(
                                outcome,
                                format!("файл перечитан: {p}, старого фрагмента нет"),
                            )
                        } else {
                            log(format!(
                                "⚠️ Верификация file_edit: старый фрагмент в {p} остался"
                            ));
                            ToolOutcome::fail(format!(
                                "Правка {p} не подтвердилась: старый фрагмент всё ещё в файле"
                            ))
                        }
                    }
                    Err(e) => ToolOutcome::fail(format!("Правка {p} не подтвердилась: {e}")),
                }
            }
            _ => outcome,
        },
        Postcondition::EvidenceFile => match call {
            ToolCall::Screenshot => {
                let exists = outcome
                    .detail
                    .lines()
                    .last()
                    .map(std::path::Path::new)
                    .map(|p| {
                        p.metadata()
                            .map(|m| m.is_file() && m.len() > 0)
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                let path = outcome.detail.lines().last().unwrap_or("").to_string();
                if exists {
                    verified_outcome(outcome, format!("файл-доказательство: {path}"))
                } else {
                    log("⚠️ Верификация screenshot: файла нет или он пуст".into());
                    ToolOutcome::fail("Скриншот не подтвердился: файл не создан")
                }
            }
            _ => outcome,
        },
        Postcondition::StateReadback => match call {
            ToolCall::MusicControl { action, app } => {
                // «Включил» без звука — не включил: состояние читаем из системы.
                // Переключение трека состояние по сути не меняет — там проверять нечего.
                let want_playing = match action.as_str() {
                    "play" => Some(true),
                    "pause" | "stop" => Some(false),
                    _ => None,
                };
                let Some(want) = want_playing else {
                    return outcome;
                };
                match crate::platform::music_playing(app.as_deref()) {
                    Some(state) if state == want => verified_outcome(
                        ToolOutcome::with_detail(
                            outcome.speech.clone(),
                            format!("{} — состояние плеера подтверждено", outcome.detail),
                        ),
                        format!(
                            "readback: {}",
                            if want {
                                "плеер играет"
                            } else {
                                "плеер не играет"
                            }
                        ),
                    ),
                    Some(_) => {
                        log(format!(
                            "⚠️ Верификация music_control: просили {}, а звук {}",
                            action,
                            if want { "не идёт" } else { "идёт" }
                        ));
                        ToolOutcome::fail(if want {
                            "Музыка не заиграла: звука нет".to_string()
                        } else {
                            "Музыка не остановилась: звук всё ещё идёт".to_string()
                        })
                    }
                    None => ToolOutcome::with_detail(
                        outcome.speech.clone(),
                        format!("{} (состояние плеера проверить не удалось)", outcome.detail),
                    ),
                }
            }
            ToolCall::SetVolume { percent } => match crate::platform::get_volume() {
                Some(actual) if (i16::from(actual) - i16::from(*percent)).abs() <= 2 => {
                    verified_outcome(
                        ToolOutcome::with_detail(
                            outcome.speech.clone(),
                            format!("{} фактическая громкость {}%", outcome.detail, actual),
                        ),
                        format!("readback: система вернула {actual}%"),
                    )
                }
                Some(actual) => {
                    log(format!(
                        "⚠️ Верификация set_volume: просили {percent}, стало {actual}"
                    ));
                    ToolOutcome::fail(format!(
                        "Громкость не подтвердилась: просили {percent}%, система вернула {actual}%"
                    ))
                }
                None => {
                    // Readback недоступен — не выдумываем подтверждение.
                    ToolOutcome::with_detail(
                        outcome.speech.clone(),
                        format!(
                            "{} (фактическое значение проверить не удалось)",
                            outcome.detail
                        ),
                    )
                }
            },
            _ => outcome,
        },
        // AgentReport: постусловие проверяется самим замкнутым циклом
        // (ok ставится только по Termination::Done — см. execute_inner).
        // Состояние страницы: проверка `expect` — единственный честный
        // признак «действие состоялось». Без неё постусловие пустое, и
        // итог остаётся неподтверждённым.
        Postcondition::BrowserState => match call {
            ToolCall::BrowserJs { expect, .. } => {
                let Some(expected) = expect else {
                    return outcome;
                };
                match outcome.verified {
                    Some(true) => verified_outcome(
                        outcome,
                        format!("проверка expect подтвердилась: {expected}"),
                    ),
                    Some(false) => {
                        log("⚠️ Верификация browser_js: проверка expect не подтвердилась".into());
                        ToolOutcome::fail(format!(
                            "Действие не подтвердилось: проверка expect вернула ложь ({expected})"
                        ))
                    }
                    None => {
                        let speech = outcome.speech.clone();
                        let detail = outcome.detail.clone();
                        ToolOutcome::with_detail(
                            speech,
                            format!("{detail} (проверку expect выполнить не удалось)"),
                        )
                    }
                }
            }
            _ => outcome,
        },
        Postcondition::AgentReport
        | Postcondition::ProcessState
        | Postcondition::ExitCode
        | Postcondition::None => outcome,
    }
}

pub(super) fn execute_inner(
    call: ToolCall,
    audio_tx: &Sender<AudioMessage>,
    events: &EventTx,
    log: &dyn Fn(String),
) -> ToolOutcome {
    let outcome = match call {
        ToolCall::Shell { cmd } => {
            if is_dangerous(&cmd) {
                // Проверка живёт в исполнителе, а не только в парсере:
                // вызов Shell может собрать кто угодно, в том числе
                // команды.toml (HI-1).
                println!("🛑 Опасная shell-команда заблокирована: {cmd}");
                log(format!("🛑 Опасная shell-команда заблокирована: {cmd}"));
                return ToolOutcome::fail_with_detail(
                    "Опасная команда заблокирована",
                    format!("Команда не выполнена: {cmd}"),
                );
            }
            if !shell_allowed() {
                // Гейт: команды терминала выключены в настройках.
                let msg = "Команды терминала выключены в настройках Джарвиса";
                println!("🔒 shell заблокирован: {cmd}");
                log(format!("🔒 shell заблокирован настройкой: {cmd}"));
                return ToolOutcome::fail_with_detail(
                    msg,
                    "Включи «Разрешить команды терминала» в настройках, если это нужно.",
                );
            }
            println!("🔧 shell: {cmd}");
            log(format!("🔧 shell: {cmd}"));
            match run_shell(&cmd) {
                Ok(out) => {
                    // `cd` внутри команды меняет рабочую директорию для
                    // следующих шагов: иначе цепочка «зайди в проект и собери»
                    // не собирается — оболочка живёт только один вызов.
                    if let Some(dir) = parse_cd_target(&cmd)
                        && std::path::Path::new(&dir).is_dir()
                    {
                        let now = set_cwd(&dir);
                        println!("   рабочая директория: {now}");
                    }
                    let trimmed = out.trim();
                    if trimmed.is_empty() {
                        ToolOutcome::with_detail("Готово", "команда выполнена, вывода нет")
                    } else {
                        let detail: String = trimmed.chars().take(800).collect();
                        ToolOutcome::with_detail("Готово", detail)
                    }
                }
                Err(e) => {
                    ToolOutcome::fail_with_detail(format!("Не удалось: {}", short_err(&e, 160)), e)
                }
            }
        }

        ToolCall::OpenApp { name } => crate::store::open_actions::open_app(&name, Some(log)),

        ToolCall::QuitApp { name } => {
            println!("🔧 quit_app: {name}");
            log(format!("🔧 quit_app: {name}"));
            crate::store::commands::quit_app_impl(&name)
        }

        ToolCall::OpenUrl { url, browser } => {
            crate::store::open_actions::open_url(&url, browser.as_deref(), Some(log))
        }

        ToolCall::OpenPath { path } => crate::store::open_actions::open_path(&path, Some(log)),

        ToolCall::WebSearch { query } => {
            println!("🔎 web_search: {query}");
            log(format!("🔎 web_search: {query}"));
            match crate::net::web::search(&query, 5) {
                Ok(hits) if hits.is_empty() => ToolOutcome::fail("Ничего не нашлось в интернете"),
                Ok(hits) => {
                    // Тот же формат, что в обычном веб-флоу (build_summary_prompt):
                    // заголовки + сниппеты. Голые домены и заголовки модель
                    // превращает в выдумку по названию.
                    let count = hits.len();
                    let detail = crate::net::web::build_summary_prompt(&query, &hits)
                        .unwrap_or_else(|| "Поиск вернул пустой результат.".to_string());
                    ToolOutcome::with_detail(format!("Нашёл {count} результатов"), detail)
                }
                Err(e) => ToolOutcome::fail(format!("Поиск не удался: {e}")),
            }
        }

        ToolCall::ReadPage { url } => {
            println!("📄 read_page: {url}");
            log(format!("📄 read_page: {url}"));
            if url.trim().is_empty() {
                return ToolOutcome::fail("read_page: пустой адрес страницы");
            }
            // Сначала отрисованная вкладка: только там есть вход, который
            // пользователь сделал в Safari/Chrome. HTTP остаётся запасным
            // путём для страниц, открытых не в браузере.
            let browser_error = match crate::platform::read_browser_page(&url) {
                Ok(Some((title, text))) => {
                    println!("📄 read_page: взял отрисованную вкладку браузера");
                    let head = if title.is_empty() {
                        String::new()
                    } else {
                        format!("Страница: {title}\n\n")
                    };
                    // Наблюдение не должно съедать окно модели: длинная
                    // страница обрезается по границе слова, с пометкой.
                    let text = crate::core::text::truncate_with_marker(
                        &text,
                        crate::net::web::OBSERVATION_MAX_CHARS,
                    );
                    return ToolOutcome::with_detail(
                        "Страница прочитана".to_string(),
                        format!("{head}{text}"),
                    );
                }
                Ok(None) => None,
                Err(e) => Some(e),
            };
            match crate::net::web::fetch_article(&url) {
                Ok((title, text)) => {
                    let head = if title.is_empty() {
                        String::new()
                    } else {
                        format!("Страница: {title}\n\n")
                    };
                    let text = crate::core::text::truncate_with_marker(
                        &text,
                        crate::net::web::OBSERVATION_MAX_CHARS,
                    );
                    let mut detail = format!("{head}{text}");
                    // HTTP мог отдать страницу без входа, который есть в
                    // браузере. Молчать об этом нельзя: агент решит, что
                    // видит ту же страницу, что и человек.
                    if let Some(browser) = &browser_error {
                        detail
                            .push_str(&format!("\n\n(вкладка браузера не прочиталась: {browser})"));
                    }
                    ToolOutcome::with_detail("Страница прочитана".to_string(), detail)
                }
                Err(e) => {
                    let reason = match browser_error {
                        Some(browser) => {
                            format!("Страница не читается: {e:#}. В браузере: {browser}")
                        }
                        None => format!("Страница не читается: {e:#}"),
                    };
                    ToolOutcome::fail(reason)
                }
            }
        }

        ToolCall::SetTimer { seconds, label } => {
            println!("🔧 set_timer: {seconds}s");
            log(format!("🔧 set_timer: {seconds}s"));
            let human = humanize_seconds(seconds);
            let label_text = label.as_deref().unwrap_or("").to_string();
            let with_label = |base: String| {
                if label_text.is_empty() {
                    base
                } else {
                    format!("{base} — {label_text}")
                }
            };
            // Встроенный таймер: окно «Утилиты» тикает, по завершении Джарвис
            // звонит своим рингтоном (циклом) и говорит. Полный контроль у ассистента.
            crate::io::timers::start(
                events,
                audio_tx,
                &label_text,
                seconds,
                crate::store::events::TimerKind::Timer,
            );
            ToolOutcome::ok(with_label(format!("Поставил таймер на {human}")))
        }

        ToolCall::TimerStop => {
            println!("🔧 timer_stop");
            log("🔧 timer_stop".to_string());
            match crate::io::timers::cancel(events, audio_tx, None, None) {
                Some(timer) => {
                    let left = humanize_seconds(timer.remaining_secs);
                    let what = if timer.kind == crate::store::events::TimerKind::Alarm {
                        "будильник"
                    } else {
                        "таймер"
                    };
                    if timer.ringing {
                        ToolOutcome::ok(format!("Остановил {what} «{}»", timer.label))
                    } else {
                        ToolOutcome::ok(format!(
                            "Остановил {what} «{}» (осталось было {left})",
                            timer.label
                        ))
                    }
                }
                None => ToolOutcome::fail("Активных таймеров нет"),
            }
        }

        ToolCall::AlarmStop => {
            println!("🔧 alarm_stop");
            log("🔧 alarm_stop".to_string());
            match crate::io::timers::cancel(
                events,
                audio_tx,
                Some(crate::store::events::TimerKind::Alarm),
                None,
            ) {
                Some(alarm) => ToolOutcome::ok(format!("Остановил будильник «{}»", alarm.label)),
                None => ToolOutcome::fail("Будильник не звонит"),
            }
        }

        ToolCall::OpenUtils { tab } => {
            let tab = tab.as_deref().map_or(UTILS_DEFAULT_TAB, UtilsTab::parse);
            println!("🔧 open_utils: {}", tab.as_str());
            log(format!("🔧 open_utils: {}", tab.as_str()));
            let _ = events.send(JarvisEvent::OpenUtils {
                tab: tab.as_str().to_string(),
            });
            ToolOutcome::ok(format!("Открыл утилиты: {}", tab.title()))
        }

        ToolCall::CloseUtils => {
            println!("🔧 close_utils");
            log("🔧 close_utils".to_string());
            let _ = events.send(JarvisEvent::CloseUtils);
            ToolOutcome::ok("Закрыл утилиты")
        }

        ToolCall::PlayReactorIntro => {
            println!("🔧 play_reactor_intro");
            log("🔧 play_reactor_intro".to_string());
            let _ = events.send(JarvisEvent::ReactorIntro);
            ToolOutcome::ok("Собираю реактор заново")
        }

        ToolCall::UiControl { action, target } => {
            let Some(action) = canonical_ui_action(&action) else {
                return ToolOutcome::fail_with_detail(
                    "Неизвестное действие интерфейса",
                    format!("ui_control: {action}"),
                );
            };
            let target = canonical_ui_target(target.as_deref());
            println!("🔧 ui_control: {action} {target:?}");
            log(format!("🔧 ui_control: {action} {target:?}"));

            let speech = match action {
                "open_view" => match target.as_deref() {
                    Some("activity") => "Открыл активность",
                    Some("models") => "Открыл модели",
                    _ => "Открыл главную",
                },
                "open_settings" => match target.as_deref() {
                    Some("voice") => "Открыл настройки голоса",
                    Some("brain") => "Открыл настройки мозга",
                    Some("integrations") => "Открыл интеграции",
                    Some("system") => "Открыл системные настройки",
                    _ => "Открыл настройки",
                },
                "close_settings" => "Закрыл настройки",
                "mini_on" => "Включил мини-режим",
                "mini_off" => "Вернул обычное окно",
                "toggle_mini" => "Переключил мини-режим",
                "pause" => "Поставил на паузу",
                "resume" => "Продолжаю",
                "toggle_pause" => "Переключил паузу",
                "tts_on" => "Включил озвучку",
                "tts_off" => "Выключил озвучку",
                "toggle_tts" => "Переключил озвучку",
                "open_palette" => "Открыл командную строку",
                "close_palette" => "Закрыл командную строку",
                _ => return ToolOutcome::fail("Неизвестное действие интерфейса"),
            };

            let _ = events.send(JarvisEvent::UiAction {
                action: action.to_string(),
                target,
            });
            ToolOutcome::ok(speech)
        }

        ToolCall::SetAlarm {
            seconds_from_now,
            label,
        } => {
            println!("🔧 set_alarm: {seconds_from_now}s");
            log(format!("🔧 set_alarm: {seconds_from_now}s"));
            let human = humanize_seconds(seconds_from_now);
            let label_text = label.as_deref().unwrap_or("").to_string();
            let with_label = |base: String| {
                if label_text.is_empty() {
                    base
                } else {
                    format!("{base} — {label_text}")
                }
            };
            // Будильник: отдельный рингтон, окно + голос + уведомление приложения.
            crate::io::timers::start(
                events,
                audio_tx,
                &label_text,
                seconds_from_now,
                crate::store::events::TimerKind::Alarm,
            );
            ToolOutcome::ok(with_label(format!("Поставил будильник через {human}")))
        }

        ToolCall::Remember { text } => {
            println!("🔧 remember");
            log("🧠 запоминаю факт".into());
            if crate::core::memory::add_facts(std::slice::from_ref(&text)) > 0 {
                ToolOutcome::ok(format!(
                    "Запомнил: {}",
                    text.chars().take(120).collect::<String>()
                ))
            } else {
                ToolOutcome::ok("Это я уже знал.".to_string())
            }
        }
        ToolCall::ScheduleAdd {
            prompt,
            daily_at,
            every_minutes,
        } => {
            println!("🔧 schedule_add");
            log("⏰ задача в расписание".into());
            let repeat = match (&daily_at, &every_minutes) {
                (Some(at), _) => format!("каждый день в {at}"),
                (_, Some(m)) => format!("каждые {m} мин"),
                _ => String::new(),
            };
            let schedule = if let Some(at) = daily_at {
                crate::io::schedule::Schedule::Daily { hhmm: at }
            } else if let Some(minutes) = every_minutes {
                crate::io::schedule::Schedule::Interval { minutes }
            } else {
                return ToolOutcome::fail(
                    "Не понял повтор: нужен daily_at «ЧЧ:ММ» (каждый день) или every_minutes",
                );
            };
            match crate::io::schedule::add(&prompt, schedule) {
                Ok(id) => ToolOutcome::ok(format!(
                    "Поставил в расписание №{id} ({repeat}): {}",
                    prompt.chars().take(80).collect::<String>()
                )),
                Err(e) => ToolOutcome::fail(format!("Не поставил в расписание: {e:#}")),
            }
        }
        ToolCall::ScheduleList => {
            println!("🔧 schedule_list");
            log("⏰ список расписаний".into());
            ToolOutcome::ok(crate::io::schedule::describe_all())
        }
        ToolCall::ScheduleRemove { id } => {
            println!("🔧 schedule_remove: {id}");
            log("⏰ убираю задачу".into());
            if crate::io::schedule::remove(id) {
                ToolOutcome::ok(format!("Задача №{id} убрана из расписания"))
            } else {
                ToolOutcome::fail(format!("Задачи №{id} нет в расписании"))
            }
        }
        ToolCall::McpCall { server, tool, args } => {
            println!("🔧 mcp_call: {server}/{tool}");
            log(format!("🔌 MCP: {server}/{tool}"));
            crate::net::mcp::ensure_connected();
            match crate::net::mcp::call(&server, &tool, &args) {
                Ok(text) => ToolOutcome::with_detail(
                    format!("Выполнил {server}/{tool}"),
                    text.chars().take(2000).collect::<String>(),
                ),
                Err(e) => ToolOutcome::fail(format!("{server}/{tool} не удался: {e:#}")),
            }
        }
        #[cfg(not(target_os = "ios"))]
        ToolCall::PluginRun { tool, args } => {
            let name = tool
                .strip_prefix(crate::net::plugins::TOOL_PREFIX)
                .unwrap_or(&tool);
            println!("🔌 plugin: {name}");
            log(format!("🔌 Плагин: {name}"));
            let run = crate::net::plugins::execute(&tool, &args);
            // Контракт плагина: код выхода проверен исполнителем, строки
            // «SAY:» — речь плагина. Успех подтверждён exit-кодом, не словом.
            let mut outcome = if run.timed_out {
                ToolOutcome::with_detail("Плагин не уложился в таймаут — остановил", run.detail)
            } else if run.ok {
                let speech = run
                    .speech
                    .clone()
                    .unwrap_or_else(|| format!("Готово — «{name}» отработал"));
                ToolOutcome::with_detail(speech, run.detail)
            } else {
                let speech = run
                    .speech
                    .clone()
                    .unwrap_or_else(|| format!("Плагин «{name}» завершился с ошибкой"));
                ToolOutcome::with_detail(speech, run.detail)
            };
            outcome.ok = run.ok;
            outcome.status = if run.timed_out {
                crate::agent::ExecutionStatus::TimedOut
            } else if run.ok {
                crate::agent::ExecutionStatus::Succeeded
            } else {
                crate::agent::ExecutionStatus::Failed
            };
            outcome.evidence = Some(if run.ok {
                "код выхода 0".to_string()
            } else {
                "ненулевой код выхода".to_string()
            });
            outcome
        }
        // На iOS плагинов нет (spark не входит в сборку): парсер такие вызовы
        // не пропускает, сюда дойти нельзя — но матч обязан быть полным, и
        // ответ честный: платформа не поддерживает.
        #[cfg(target_os = "ios")]
        ToolCall::PluginRun { tool, .. } => {
            ToolOutcome::fail(format!("Плагины недоступны на этой платформе: {tool}"))
        }
        ToolCall::SetVolume { percent } => {
            println!("🔧 set_volume: {percent}");
            log(format!("🔧 set_volume: {percent}"));
            if crate::platform::set_volume(percent) {
                ToolOutcome::ok(format!("Громкость {percent} процентов"))
            } else {
                ToolOutcome::fail("Не удалось изменить громкость")
            }
        }

        ToolCall::SetBrightness { percent } => {
            println!("🔧 set_brightness: {percent}");
            log(format!("🔧 set_brightness: {percent}"));
            if crate::platform::set_brightness(percent) {
                ToolOutcome::ok(format!("Яркость {percent} процентов"))
            } else {
                ToolOutcome::fail("Не удалось изменить яркость")
            }
        }

        ToolCall::Screenshot => {
            println!("🔧 screenshot");
            log("🔧 screenshot".into());
            match crate::platform::screenshot() {
                Some(p) => ToolOutcome::with_detail(format!("Скриншот сохранён в {p}"), p),
                None => ToolOutcome::fail("Не удалось сделать скриншот"),
            }
        }

        ToolCall::UiRead => {
            println!("🔧 ui_read");
            log("👀 ui_read: читаю экран через Accessibility".into());
            match crate::agent::auto::describe_screen() {
                Ok(description) => {
                    let bounded: String = description.chars().take(1200).collect();
                    ToolOutcome::with_detail("Экран прочитан".to_string(), bounded)
                }
                Err(e) => ToolOutcome::fail(format!("Экран прочитать не удалось: {e:#}")),
            }
        }

        ToolCall::ScreenRead => {
            println!("🔧 screen_read");
            log("🖥 screen_read: скриншот + OCR".into());
            match crate::platform::ocr::read_screen_text() {
                Ok((lines, _path)) => {
                    let detail = crate::platform::ocr::format_lines(&lines);
                    if detail.trim().is_empty() {
                        ToolOutcome::fail(
                            "Текст на экране не найден: экран пустой или целиком графический",
                        )
                    } else {
                        // Координаты строк — для кликов через desktop_input click.
                        let bounded: String = detail.chars().take(2500).collect();
                        ToolOutcome::with_detail("Текст с экрана считан".to_string(), bounded)
                    }
                }
                Err(e) => ToolOutcome::fail(format!("OCR экрана не удался: {e}")),
            }
        }

        ToolCall::UiClick {
            app,
            role,
            name,
            window,
        } => {
            println!("🔧 ui_click: {role} «{name}»");
            log(format!(
                "🖱️ ui_click: {role} «{}»",
                name.chars().take(60).collect::<String>()
            ));
            match crate::agent::auto::click_element(app.as_deref(), &role, &name, window.as_deref())
            {
                Ok(what) => {
                    // Самопроверка: перечитываем экран, чтобы модель видела
                    // фактический итог клика, а не только сообщение об успехе.
                    let after = crate::agent::auto::read_screen()
                        .map(|d| d.to_text())
                        .unwrap_or_default();
                    let detail = if after.is_empty() {
                        what.clone()
                    } else {
                        format!(
                            "{what}\nЭкран после клика:\n{}",
                            after.chars().take(800).collect::<String>()
                        )
                    };
                    ToolOutcome::with_detail(what, detail)
                }
                Err(e) => ToolOutcome::fail(format!("Клик не удался: {e:#}")),
            }
        }

        ToolCall::UiType {
            app,
            name,
            text,
            submit,
            window,
        } => {
            println!("🔧 ui_type: «{name}»");
            log(format!(
                "⌨️ ui_type: в поле «{}»",
                name.chars().take(60).collect::<String>()
            ));
            match crate::agent::auto::set_field_value(
                app.as_deref(),
                "text field",
                &name,
                &text,
                submit,
                window.as_deref(),
            ) {
                Ok(actual) => {
                    // Readback: поле обязано содержать то, что писали.
                    if actual == text {
                        ToolOutcome::ok(format!(
                            "Вписал «{}» в поле «{name}»",
                            text.chars().take(60).collect::<String>()
                        ))
                    } else {
                        ToolOutcome::fail(format!(
                            "Поле «{name}» после записи содержит не то, что писали: «{}»",
                            actual.chars().take(80).collect::<String>()
                        ))
                    }
                }
                Err(e) => ToolOutcome::fail(format!("Ввод не удался: {e:#}")),
            }
        }

        ToolCall::UiMenu { app, path } => {
            let path_refs: Vec<&str> = path.iter().map(String::as_str).collect();
            println!("🔧 ui_menu: {}", path_refs.join(" → "));
            log(format!("📋 ui_menu: {}", path_refs.join(" → ")));
            match crate::agent::auto::menu_path(app.as_deref(), &path_refs) {
                Ok(what) => ToolOutcome::ok(what),
                Err(e) => ToolOutcome::fail(format!("Пункт меню не выбран: {e:#}")),
            }
        }

        ToolCall::BrowserJs {
            code,
            app,
            expect,
            goal,
        } => {
            let brief = code.chars().take(120).collect::<String>();
            println!("🔧 browser_js: {brief}");
            log(format!("🧩 browser_js: {brief}"));
            match crate::platform::browser_js(&code, app.as_deref(), expect.as_deref(), goal) {
                Ok(out) => {
                    // Результат целиком — модели (она решает, что делать
                    // дальше), пользователю — короткая фраза.
                    let detail = if out.text.trim().is_empty() {
                        "Выполнено, результата нет".to_string()
                    } else {
                        out.text
                    };
                    // В консоль — по коду видно, что агент просил, а без
                    // ответа непонятно, сработало ли: агент шёл восемь
                    // проб подряд, и без этого не видно, что они возвращали.
                    println!(
                        "🧩 browser_js → {}",
                        detail.chars().take(200).collect::<String>()
                    );
                    // Ошибка самого кода — это отказ, а не успех: иначе
                    // счётчик подряд идущих неудач в агентном цикле не
                    // остановит слепые пробы.
                    if detail.starts_with("ОШИБКА JS") {
                        ToolOutcome::fail_with_detail("JavaScript не выполнился", detail)
                    } else {
                        let mut outcome =
                            ToolOutcome::with_detail("Выполнил JavaScript в браузере", detail);
                        // Пустой результат — признак застревания (LG-3):
                        // серия таких ответов останавливает цикл.
                        outcome.blank = out.empty;
                        // Проверка состояния — доказательство, а не текст.
                        outcome.verified = out.verified;
                        // Состояние плеера: нужно, чтобы агент видел, играет
                        // ли уже, и не переключал назад.
                        outcome.media_playing = out.media_playing;
                        outcome.started_playing = out.started_playing;
                        outcome
                    }
                }
                Err(e) => {
                    println!("⚠️ browser_js не выполнен: {e}");
                    ToolOutcome::fail(format!("JavaScript не выполнен: {e}"))
                }
            }
        }

        ToolCall::LockScreen => {
            println!("🔧 lock_screen");
            log("🔧 lock_screen".into());
            if crate::platform::lock_screen() {
                ToolOutcome::ok("Экран заблокирован")
            } else {
                ToolOutcome::fail("Не удалось заблокировать экран")
            }
        }

        ToolCall::Sleep => {
            println!("🔧 sleep");
            log("🔧 sleep".into());
            if crate::platform::sleep_now() {
                ToolOutcome::ok("Усыпаю")
            } else {
                ToolOutcome::fail("Не удалось усыпить компьютер")
            }
        }

        ToolCall::Notify { title, body } => {
            println!("🔧 notify: {title}");
            log(format!("🔧 notify: {title}"));
            if crate::platform::notify(&title, &body) {
                ToolOutcome::ok(format!("{title}: {body}"))
            } else {
                ToolOutcome::fail("Не удалось показать уведомление")
            }
        }

        ToolCall::Calc { expr } => {
            println!("🧮 calc: {expr}");
            log(format!("🧮 calc: {expr}"));
            match crate::store::calc::eval(&expr) {
                Ok(value) => ToolOutcome::ok(crate::store::calc::speech_number(value)),
                Err(e) => ToolOutcome::fail(format!("Не удалось вычислить: {e}")),
            }
        }

        ToolCall::ClipboardRead => {
            println!("🔧 clipboard_read");
            log("🔧 clipboard_read".into());
            match crate::platform::clipboard_read() {
                Some(text) => {
                    let short: String = text.trim().chars().take(300).collect();
                    if short.is_empty() {
                        ToolOutcome::ok("Буфер пуст")
                    } else {
                        ToolOutcome::with_detail("Читаю буфер обмена", short)
                    }
                }
                None => ToolOutcome::fail("Не удалось прочитать буфер обмена"),
            }
        }

        ToolCall::ClipboardWrite { text } => {
            println!("🔧 clipboard_write");
            log("🔧 clipboard_write".to_string());
            if crate::platform::clipboard_write(&text) {
                ToolOutcome::ok("Скопировано")
            } else {
                ToolOutcome::fail("Не удалось записать в буфер обмена")
            }
        }

        ToolCall::AppleScript { script } => {
            if !scripting_allowed() {
                return ToolOutcome::fail_with_detail(
                    "Свободные скрипты AppleScript выключены в настройках",
                    "Включи «Разрешить скрипты AppleScript» в настройках, если это нужно.",
                );
            }
            // «do shell script "…» — это shell внутри AppleScript: отдельный
            // проход структурной проверки обязателен (CR-2).
            for shell_cmd in shell_commands_in_script(&script) {
                if crate::tools::tool_guard::is_destructive_shell(&shell_cmd) {
                    println!("🛑 Опасная команда в скрипте заблокирована: {shell_cmd}");
                    return ToolOutcome::fail(format!(
                        "Опасная команда внутри скрипта заблокирована: {shell_cmd}"
                    ));
                }
            }
            println!("🔧 applescript");
            log(format!(
                "🔧 applescript: {}",
                &script[..script.len().min(80)]
            ));

            #[cfg(target_os = "macos")]
            {
                use std::process::Command;
                match Command::new("osascript").args(["-e", &script]).output() {
                    Ok(out) if out.status.success() => {
                        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if stdout.is_empty() {
                            ToolOutcome::ok("Готово")
                        } else {
                            let short: String = stdout.chars().take(300).collect();
                            ToolOutcome::with_detail("Готово", short)
                        }
                    }
                    Ok(out) => {
                        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        ToolOutcome::fail(format!(
                            "AppleScript не выполнился: {}",
                            short_err(&err, 160)
                        ))
                    }
                    Err(e) => ToolOutcome::fail(format!("Ошибка: {e}")),
                }
            }

            #[cfg(not(target_os = "macos"))]
            {
                let _ = script;
                ToolOutcome::fail("AppleScript есть только на macOS")
            }
        }

        ToolCall::SystemInfo => {
            println!("🔧 system_info");
            log("🔧 system_info".into());
            ToolOutcome::ok(crate::platform::system_info())
        }

        ToolCall::DesktopInput { action } => {
            println!("🔧 desktop_input: {action:?}");
            log(format!("🔧 desktop_input: {action:?}"));
            match crate::platform::desktop::execute(&action) {
                Ok(message) => ToolOutcome::with_detail(
                    message,
                    "Системе отправлена команда ввода; содержимое целевого окна отдельно не проверено",
                ),
                Err(reason) => ToolOutcome::fail(reason),
            }
        }

        ToolCall::Wait { seconds } => {
            println!("⏳ wait: {seconds}s");
            log(format!("⏳ wait: {seconds}s"));
            // Пауза — это не «заснуть и посмотреть потом»: после ожидания
            // отдаём свежее наблюдение в том же шаге. Иначе модель тратила
            // отдельный ход на проверку, и паттерн «ждать → смотреть» копил
            // одинаковые вызовы, которые детектор повторов считал застреванием.
            let capped = seconds.clamp(1, 15);
            std::thread::sleep(Duration::from_secs(capped));
            let seen = crate::net::observe::brief(&crate::net::observe::snapshot());
            let seen: String = seen.chars().take(600).collect();
            let detail = if seen.trim().is_empty() {
                format!("Подождал {capped} с")
            } else {
                format!("Подождал {capped} с.\nСостояние сейчас: {seen}")
            };
            ToolOutcome::with_detail(format!("Подождал {capped} с"), detail)
        }

        ToolCall::Window {
            action,
            app,
            desktop,
        } => {
            // Номер стола уходит на платформу внутри строки действия:
            // «desktop 3» — платформа сама разбирает глагол и номер.
            let action = match desktop.as_deref() {
                Some(n) if !n.trim().is_empty() => format!("{action} {}", n.trim()),
                _ => action.clone(),
            };
            println!(
                "🔧 window: {action} {}",
                app.as_deref().unwrap_or("(активное)")
            );
            log(format!(
                "🔧 window: {action} {}",
                app.as_deref().unwrap_or("(активное)")
            ));
            match crate::platform::window_control_checked(&action, app.as_deref()) {
                crate::platform::WindowControlOutcome::Done(text) => {
                    // window_impl сигнализирует неудачу строкой — превращаем в статус.
                    if window_text_failed(&text) {
                        ToolOutcome::fail(text)
                    } else {
                        ToolOutcome::ok(text)
                    }
                }
                crate::platform::WindowControlOutcome::Ambiguous(targets) => {
                    // Не выбираем первое окно молча: предлагаем варианты
                    // голосом и чипами в интерфейсе. Запрос живёт 60 секунд.
                    let verb = window_action_verb(&action);
                    let labels: Vec<String> = targets.iter().map(window_target_label).collect();
                    let list = labels
                        .iter()
                        .enumerate()
                        .map(|(index, label)| format!("{} — {label}", index + 1))
                        .collect::<Vec<_>>()
                        .join("; ");
                    let who = app.as_deref().unwrap_or("приложения");
                    let prompt = format!(
                        "У {who} несколько окон: {list}. Какое {verb}? Скажи номер или название."
                    );
                    let options = labels
                        .iter()
                        .enumerate()
                        .map(|(index, label)| {
                            crate::core::choice::ChoiceOption::new(format!(
                                "{} — {label}",
                                index + 1
                            ))
                        })
                        .collect();
                    let action_for_choice = action.clone();
                    crate::core::choice::offer(
                        prompt.clone(),
                        options,
                        audio_tx.clone(),
                        events.clone(),
                        move |index| {
                            let Some(target) = targets.get(index) else {
                                return crate::core::choice::ChoiceActionResult::fail(
                                    "Такого окна уже нет",
                                );
                            };
                            let text = crate::platform::window_control_target(
                                &action_for_choice,
                                &target.app,
                                &target.title,
                            );
                            if window_text_failed(&text) {
                                crate::core::choice::ChoiceActionResult::fail(text)
                            } else {
                                crate::core::choice::ChoiceActionResult::ok(text)
                            }
                        },
                    );
                    let mut outcome = ToolOutcome::ok(prompt);
                    outcome.status = crate::agent::ExecutionStatus::NeedsConfirmation;
                    outcome
                }
            }
        }

        ToolCall::FileRead {
            path,
            offset,
            limit,
        } => {
            let p = resolve_path(&path);
            println!("🔧 file_read: {p}");
            log(format!("🔧 file_read: {p}"));
            match std::fs::read_to_string(&p) {
                Ok(content) => ToolOutcome::with_detail(
                    format!("Прочитал {p}"),
                    read_lines(&content, offset, limit),
                ),
                Err(e) => ToolOutcome::fail(format!("Не могу прочитать {p}: {e}")),
            }
        }

        ToolCall::FileWrite { path, content } => {
            let p = resolve_path(&path);
            if let Some(reason) = config_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            if let Some(reason) = autostart_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            if let Some(reason) = plugin_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            println!("🔧 file_write: {p}");
            log(format!("🔧 file_write: {p}"));
            if let Some(parent) = Path::new(&p).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let existed = Path::new(&p).exists();
            match std::fs::write(&p, content) {
                Ok(_) => ToolOutcome::ok(if existed {
                    format!("Перезаписал {p}")
                } else {
                    format!("Записал {p}")
                }),
                Err(e) => ToolOutcome::fail(format!("Ошибка записи {p}: {e}")),
            }
        }

        ToolCall::FileAppend { path, content } => {
            let p = resolve_path(&path);
            if let Some(reason) = config_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            if let Some(reason) = autostart_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            if let Some(reason) = plugin_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            println!("🔧 file_append: {p}");
            log(format!("🔧 file_append: {p}"));
            if let Some(parent) = Path::new(&p).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match append_to_file(&p, &content) {
                Ok(()) => ToolOutcome::ok(format!("Дописал в {p}")),
                Err(e) => ToolOutcome::fail(format!("Ошибка записи {p}: {e}")),
            }
        }

        ToolCall::FileEdit {
            path,
            old,
            new,
            all,
        } => {
            let p = resolve_path(&path);
            if let Some(reason) = config_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            if let Some(reason) = autostart_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            if let Some(reason) = plugin_write_forbidden(&p) {
                return ToolOutcome::fail(reason);
            }
            println!("🔧 file_edit: {p}");
            log(format!("🔧 file_edit: {p}"));
            match std::fs::read_to_string(&p) {
                Ok(content) => match apply_edit(&content, &old, &new, all) {
                    Ok((updated, count)) => match std::fs::write(&p, updated) {
                        Ok(_) => ToolOutcome::ok(format!("Изменил {p}: замен {count}")),
                        Err(e) => ToolOutcome::fail(format!("Ошибка записи {p}: {e}")),
                    },
                    Err(reason) => ToolOutcome::fail(reason),
                },
                Err(e) => ToolOutcome::fail(format!("Не могу прочитать {p}: {e}")),
            }
        }

        ToolCall::FileList { path } => {
            let p = resolve_path(&path);
            println!("🔧 file_list: {p}");
            log(format!("🔧 file_list: {p}"));
            match list_dir(&p) {
                Ok(list) => ToolOutcome::with_detail(format!("Содержимое {p}"), list),
                Err(e) => ToolOutcome::fail(format!("Ошибка: {e}")),
            }
        }

        ToolCall::FileSearch {
            query,
            path,
            context,
        } => {
            let root = resolve_path(path.as_deref().unwrap_or("."));
            println!("🔧 file_search: {query} в {root}");
            log(format!("🔧 file_search: {query} в {root}"));
            match search_in_path(&root, &query, context.unwrap_or(0)) {
                Ok(report) => {
                    if report.trim().is_empty() {
                        ToolOutcome::fail(format!("«{query}» не найдено в {root}"))
                    } else {
                        ToolOutcome::with_detail(format!("Нашёл «{query}» в {root}"), report)
                    }
                }
                Err(e) => ToolOutcome::fail(format!("Поиск не удался: {e}")),
            }
        }

        ToolCall::FileGlob { pattern, path } => {
            let root = resolve_path(path.as_deref().unwrap_or("."));
            println!("🔧 file_glob: {pattern} в {root}");
            log(format!("🔧 file_glob: {pattern} в {root}"));
            match glob_in_path(&root, &pattern) {
                Ok(report) => {
                    if report.trim().is_empty() {
                        ToolOutcome::fail(format!("По маске «{pattern}» ничего нет в {root}"))
                    } else {
                        ToolOutcome::with_detail(
                            format!("Нашёл по маске «{pattern}» в {root}"),
                            report,
                        )
                    }
                }
                Err(e) => ToolOutcome::fail(format!("Поиск не удался: {e}")),
            }
        }

        ToolCall::TaskAdd { text } => {
            println!("📝 task_add: {text}");
            log(format!("📝 task_add: {text}"));
            match crate::io::tasks::add(&text) {
                Ok(t) => ToolOutcome::ok(format!("Записал в задачник задачу {}: {}", t.id, t.text)),
                Err(e) => ToolOutcome::fail(format!("Не смог записать задачу: {e}")),
            }
        }

        ToolCall::TaskList => {
            println!("🗒 task_list");
            log("🗒 task_list".into());
            ToolOutcome::ok(crate::io::tasks::speak_list(5))
        }

        ToolCall::TaskDone { id } => {
            println!("✅ task_done: {id}");
            log(format!("✅ task_done: {id}"));
            match crate::io::tasks::set_done(id, true) {
                Some(t) => ToolOutcome::ok(format!("Закрыл задачу {}: {}", t.id, t.text)),
                None => ToolOutcome::fail(format!("Задачи {} нет", id)),
            }
        }

        ToolCall::TaskRemove { id } => {
            println!("🗑 task_remove: {id}");
            log(format!("🗑 task_remove: {id}"));
            match crate::io::tasks::remove(id) {
                Some(t) => ToolOutcome::ok(format!("Удалил задачу {}: {}", t.id, t.text)),
                None => ToolOutcome::fail(format!("Задачи {} нет", id)),
            }
        }

        // Реальную работу делает цикл агента в llm::run_action: он переспрашивает
        // модель с текстом задачи. Здесь только подтверждение для лога.
        ToolCall::TaskRun { id } => {
            let label = id
                .map(|n| format!("задача {n}"))
                .unwrap_or_else(|| "следующая задача".to_string());
            println!("▶️ task_run: {label}");
            log(format!("▶️ task_run: {label}"));
            ToolOutcome::ok(format!("Беру {label}"))
        }

        ToolCall::TaskOpen => {
            let path = crate::io::tasks::path();
            let p = path.to_string_lossy().to_string();
            println!("🗒 task_open: {p}");
            log(format!("🗒 task_open: {p}"));
            match open::that(&p) {
                Ok(_) => ToolOutcome::ok(format!("Открыл задачник: {p}")),
                Err(e) => ToolOutcome::fail(format!("Не удалось открыть задачник: {e}")),
            }
        }

        ToolCall::RunCommand { name, args } => {
            println!("🔧 run_command: {name}");
            log(format!("🔧 run_command: {name}"));
            crate::store::commands::run_command_tool(&name, &args, events)
        }

        ToolCall::SendMessage { to, text, channel } => {
            println!("💬 send_message: {to}");
            log(format!("💬 send_message: {to}"));
            // Данных не хватает — спрашиваем голосом и ждём следующую
            // реплику: «Кому писать?» → «Что написать?» → отправлено.
            let channel = crate::net::messaging::Channel::parse(channel.as_deref().unwrap_or(""));
            let contact = (!to.trim().is_empty()).then(|| to.trim().to_string());
            let body = (!text.trim().is_empty()).then(|| text.trim().to_string());
            match crate::net::messaging::begin(channel, contact, body) {
                Some(missing) => {
                    let question = missing.question();
                    ToolOutcome::with_detail(question, format!("Ждём: {question}"))
                }
                None => match crate::net::messaging::send(channel, &to, &text) {
                    Ok(msg) => ToolOutcome::ok(msg),
                    Err(reason) => ToolOutcome::fail(format!("Не отправил: {reason}")),
                },
            }
        }
        ToolCall::ReadTelegramChannel { channel, query } => {
            println!("📰 read_telegram_channel: {channel}");
            log(format!("📰 read_telegram_channel: {channel}"));
            match crate::net::telegram_api::channel_posts(&channel, 12) {
                Ok(posts) => {
                    // Вопрос пользователя идёт в текст для модели: посты она
                    // пересказывает сама, отвечая на заданный вопрос.
                    let detail = match query.as_deref().filter(|q| !q.trim().is_empty()) {
                        Some(q) => format!("Вопрос: {q}\n\nПосты:\n{}", posts.join("\n\n———\n\n")),
                        None => posts.join("\n\n———\n\n"),
                    };
                    let speech = format!("В канале {channel} последние посты: {}", posts.len());
                    ToolOutcome::with_detail(speech, detail)
                }
                Err(reason) => ToolOutcome::fail(format!("Не прочитал канал: {reason}")),
            }
        }

        ToolCall::AddNote { title, body } => {
            println!("📝 add_note: {title}");
            log(format!("📝 add_note: {title}"));
            add_note_impl(&title, &body)
        }

        ToolCall::CreateEvent { title, date, time } => {
            println!("📅 create_event: {title} {date} {time}");
            log(format!("📅 create_event: {title} {date} {time}"));
            create_event_impl(&title, &date, &time)
        }

        ToolCall::MusicControl { action, app } => {
            println!(
                "🎵 music_control: {action} (браузер: {})",
                app.as_deref().unwrap_or("по умолчанию")
            );
            log(format!("🎵 music_control: {action}"));
            music_control_impl(&action, app.as_deref())
        }
    };

    outcome
}

//! Only a new local voice or chat turn can consume this one-use preview.
//! No planner action, model tool, URL handler or chat service calls this path.
use super::*;
use drive::{
    Bound, Desktop, Native,
    phone::{self, Pending, Request},
};

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
fn slot() -> std::sync::MutexGuard<'static, Option<Pending>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner())
}
pub(super) fn clear() {
    *slot() = None
}
pub(super) fn before_turn(text: &str) {
    if !matches!(
        phone::request(text),
        Some(Request::Confirm | Request::Cancel)
    ) {
        clear()
    }
}
pub(super) enum Command {
    Single(Request),
    Lookup(String),
}
pub(super) fn parse(text: &str) -> Option<Command> {
    if let Some(name) = phone::lookup_preview(text) {
        return Some(Command::Lookup(name));
    }
    let request = phone::request(text)?;
    if request == Request::Cancel && slot().is_none() {
        return None;
    }
    Some(Command::Single(request))
}
pub(super) fn run(
    command: Command,
    token: &AtomicBool,
    events: &EventTx,
) -> Result<String, String> {
    let os = Native::default();
    let stop = || token.load(Ordering::Acquire) || os.escape();
    // Take first. Exceptions, failed checks and duplicate confirmations must
    // never cause an automatic retry of AXPress.
    let previous = slot().take();
    if stop() {
        return Err("Звонок отменён.".into());
    }
    let (req, lookup) = match command {
        Command::Single(req) => (req, None),
        Command::Lookup(name) => {
            let plan = Plan {
                target: drive::Target::Phone,
                steps: vec![drive::Step::Contact(name.clone())],
            };
            super::execute(&plan, token, events)?;
            if stop() {
                return Err("Проверка отменена.".into());
            }
            let number = crate::platform::macos::unique_contact_number(&name)?;
            (Request::Preview, Some((name, number)))
        }
    };
    match req {
        Request::Inspect | Request::Preview => {
            let start = Instant::now();
            let choice = loop {
                if stop() {
                    return Err("Звонок отменён.".into());
                }
                let preview = match &lookup {
                    Some((name, number)) => Bound::preview_number(name, number),
                    None => Bound::preview_call(super::live::phone_frame),
                };
                match preview {
                    Ok(choice) => break choice,
                    Err(e)
                        if e.starts_with("Оставьте «Телефон»")
                            && start.elapsed() < Duration::from_secs(4) =>
                    {
                        publish(
                            &Cue {
                                step: 0,
                                mode: pilot::Mode::Guide,
                                line: "Выберите «Телефон»".into(),
                                point: None,
                            },
                            0,
                            false,
                            true,
                        );
                        std::thread::sleep(Duration::from_millis(85));
                    }
                    Err(e) => return Err(e),
                }
            };
            let name = choice.name().to_owned();
            let number = match lookup {
                Some((expected, number)) if expected.to_lowercase() == name.to_lowercase() => {
                    format!("Обычный звонок через Phone. Номер: {number}. ")
                }
                Some(_) => return Err("Выбран другой контакт. Звонок отменён.".into()),
                None => String::new(),
            };
            let point = choice.point();
            if req == Request::Inspect {
                if stop() {
                    return Err("Проверка отменена.".into());
                }
                publish(
                    &Cue {
                        step: 1,
                        mode: pilot::Mode::Guide,
                        line: "Кнопка аудиозвонка".into(),
                        point: Some(point),
                    },
                    0,
                    true,
                    false,
                );
                return Ok(format!(
                    "Нашёл кнопку аудиозвонка у контакта «{name}». Ничего не нажимал."
                ));
            }
            let mut state = slot();
            if stop() {
                return Err("Звонок отменён.".into());
            }
            *state = Some(Pending::new(choice));
            drop(state);
            // The exact reply is shown visually, not spoken by TTS.
            publish(
                &Cue {
                    step: 1,
                    mode: pilot::Mode::Background,
                    line: format!("{name} · Скажите «Подтверждаю звонок»"),
                    point: Some(point),
                },
                0,
                true,
                true,
            );
            Ok(format!(
                "{number}Аудиозвонок контакту «{name}»? Подтвердите звонок или скажите «Отмена»."
            ))
        }
        Request::Confirm => {
            let pending = previous
                .ok_or("Нет ожидающего звонка. Сначала скажите «Нажми кнопку Позвонить».")?;
            Bound::confirm_call(pending, stop, super::live::phone_frame)
        }
        Request::Cancel => Ok("Звонок отменён.".into()),
    }
}

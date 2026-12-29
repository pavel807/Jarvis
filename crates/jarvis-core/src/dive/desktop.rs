//! Only local, explicit commands reach this path. Bind once and keep the
//! original AX/UIA handle for every subsequent step.
use super::*;
use crate::{platform, tools::policy};
use drive::{App, Bound, Desktop, Native, Target};

pub(super) fn run(
    req: &controls::Request,
    token: &AtomicBool,
    events: &EventTx,
) -> Result<String, String> {
    let os = Native::default();
    let stop = || token.load(Ordering::Acquire) || os.escape();
    let show = |cue: Cue| {
        publish(&cue, 0, false, true);
        let _ = events.send(JarvisEvent::UiAction {
            action: "dive_progress".into(),
            target: Some(cue.line),
        });
    };
    let report = |line: String| {
        show(Cue {
            step: 0,
            mode: pilot::Mode::Background,
            point: None,
            line,
        })
    };
    let bound = select(req.app.as_deref(), &stop, report)?;
    if req.launch_only() {
        return Ok(format!("Окно {} на экране.", bound.process_name()));
    }
    run_bound(bound, req, stop, show, report)
}

pub(super) fn select(
    app: Option<&str>,
    stop: &impl Fn() -> bool,
    report: impl Fn(String),
) -> Result<Bound, String> {
    if stop() {
        return Err("Управление остановлено.".into());
    }
    if let Some(name) = app {
        if !policy::app_name(name) || !drive::application_allowed(name) || policy::browser(name) {
            return Err("Для этой команды выберите обычное приложение.".into());
        }
        let active = Bound::select()
            .is_ok_and(|front| controls::matches_process(name, front.process_name()));
        if !active {
            report(format!("Открываю {name}"));
            #[cfg(windows)]
            platform::activate_dive(name)?;
            #[cfg(not(windows))]
            {
                let installed = platform::app_lookup(name).filter(|n| {
                    controls::matches_process(name, n)
                        && policy::app_name(n)
                        && drive::application_allowed(n)
                        && !policy::browser(n)
                });
                let exact=installed.as_deref().or_else(||controls::known_app(name).then_some(name))
                    .ok_or_else(||format!("Не нашёл «{name}» в списке приложений. Откройте его и скажите «В текущем окне…»."))?;
                if stop() {
                    return Err("Управление остановлено.".into());
                }
                platform::app_open(exact)?;
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut warned = false;
    let mut tick = 0usize;
    loop {
        if stop() {
            return Err("Управление остановлено.".into());
        }
        let message = match Bound::select() {
            Ok(b) if app.is_none_or(|name| controls::matches_process(name, b.process_name())) => {
                return Ok(b);
            }
            Ok(_) => format!(
                "Выберите окно «{}». В другом окне ничего не нажимаю.",
                app.unwrap_or("приложение")
            ),
            Err(msg) => msg,
        };
        if Instant::now() >= deadline {
            return Err(message);
        }
        if !warned {
            report(match app {
                Some(name) => format!("Выберите окно {name}"),
                None => "Выберите окно приложения".into(),
            });
            warned = true;
        }
        std::thread::sleep(Duration::from_millis(
            [18, 30, 50, 80].get(tick).copied().unwrap_or(100),
        ));
        tick = tick.saturating_add(1);
    }
}

fn run_bound(
    mut bound: Bound,
    req: &controls::Request,
    stop: impl Fn() -> bool,
    show: impl Fn(Cue),
    report: impl Fn(String),
) -> Result<String, String> {
    if req.app.is_none() && Native::browser().is_some() {
        let (page, _) = bound.observe()?;
        if page.window.app == App::Browser {
            if req.steps.is_empty() {
                let list = page.controls();
                return if list.is_empty() {
                    Err("Вкладка не передаёт названия кнопок.".into())
                } else {
                    Ok(list.chars().take(360).collect())
                };
            }
            return drive::run_in_window(
                &mut Native::default(),
                &Plan {
                    target: Target::Browser(None),
                    steps: req.steps.clone(),
                },
                &page,
                &stop,
                &mut |s| report(s.to_owned()),
            );
        }
    }
    controls::run(bound, &req.steps, stop, show)
}

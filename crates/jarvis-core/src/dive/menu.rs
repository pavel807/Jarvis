use super::*;
use drive::{
    Bound, Desktop, Native,
    pilot::{
        View,
        menu::{Menu, Request},
    },
};
static LIST: Mutex<Option<Menu>> = Mutex::new(None);
fn take() -> Option<Menu> {
    LIST.lock().unwrap_or_else(|e| e.into_inner()).take()
}
pub(super) fn clear() {
    drop(take())
}
pub(super) fn before(text: &str) {
    if !matches!(
        pilot::menu::request(text),
        Some(Request::Choose(_) | Request::Next)
    ) {
        clear()
    }
}
pub(super) fn run(req: Request, token: &AtomicBool) -> Result<String, String> {
    let os = Native::default();
    let stop = || token.load(Ordering::Acquire) || os.escape();
    let previous = take();
    let start = Instant::now();
    let mut target = loop {
        if stop() {
            return Err("Остановлено.".into());
        }
        match Bound::select() {
            Ok(b) => break b,
            Err(e) if start.elapsed() >= Duration::from_secs(4) => return Err(e),
            Err(_) => {
                publish(
                    &Cue {
                        line: "Выберите окно приложения".into(),
                        step: 0,
                        mode: pilot::Mode::Guide,
                        point: None,
                    },
                    0,
                    false,
                    true,
                );
                std::thread::sleep(Duration::from_millis(75));
            }
        }
    };
    let read = |b: &mut Bound| -> Result<View, String> {
        if stop() {
            return Err("Остановлено.".into());
        }
        let (screen, rect) = b.observe()?;
        Ok(View {
            screen,
            rect,
            words: vec![],
        })
    };
    let view = read(&mut target)?;
    let pending = || previous.ok_or("Сначала скажите «Покажи кнопки».".to_string());
    let menu = match req {
        Request::Watch(wanted) => {
            let mut origin = None;
            pilot::check_page(&view.screen, &mut origin)?;
            let mut last = view;
            let mut revision = 1;
            let mut seen = false;
            let deadline = Instant::now() + Duration::from_secs(90);
            let interval = preferences().interval_ms.clamp(220, 850);
            while Instant::now() < deadline {
                let found = pilot::menu::has_text(&last, &wanted);
                if found && seen {
                    return Ok(format!("В окне появилась надпись «{wanted}»."));
                }
                seen = found;
                publish(
                    &Cue {
                        line: format!("Жду «{wanted}»"),
                        step: 1,
                        mode: pilot::Mode::Watch,
                        point: None,
                    },
                    revision,
                    false,
                    false,
                );
                let mut wait = if found { 85 } else { interval };
                while wait > 0 {
                    if stop() {
                        return Err("Остановлено.".into());
                    }
                    let d = wait.min(30);
                    std::thread::sleep(Duration::from_millis(d));
                    wait -= d;
                }
                let now = read(&mut target)?;
                if now.screen.window != last.screen.window {
                    return Err("Окно изменилось.".into());
                }
                pilot::check_page(&now.screen, &mut origin)?;
                if now.screen != last.screen || now.rect != last.rect {
                    revision += 1
                }
                last = now;
            }
            return Err("За 90 секунд надпись не появилась.".into());
        }
        Request::List => Menu::build(&view)?,
        Request::Next => {
            let mut list = pending()?;
            list.page(&view)?;
            list
        }
        Request::Locate(label) => {
            let (name, point) = pilot::menu::locate(&view, &label)?;
            if stop() {
                return Err("Остановлено.".into());
            }
            publish(
                &Cue {
                    line: name.clone(),
                    step: 1,
                    mode: pilot::Mode::Guide,
                    point: Some(point),
                },
                0,
                true,
                false,
            );
            return Ok(format!("Показываю «{name}». Ничего не нажимал."));
        }
        Request::Choose(n) => {
            let menu = pending()?;
            menu.choose(&view, n)?;
            let fresh = read(&mut target)?;
            let op = menu.choose(&fresh, n)?;
            if stop() || drive::recent_input(250) {
                return Err("Ручное управление. Нажатие отменено.".into());
            }
            let node = fresh.screen.nodes.get(op.id).ok_or("Пункт исчез.")?;
            target.apply_checked(&fresh.screen, &op, || stop() || drive::recent_input(250))?;
            return Ok(format!("Нажал «{}».", node.name));
        }
    };
    let msg = menu.describe();
    let mut slot = LIST.lock().unwrap_or_else(|e| e.into_inner());
    if stop() {
        return Err("Остановлено.".into());
    }
    *slot = Some(menu);
    Ok(msg)
}

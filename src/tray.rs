//! Tray-иконка в строке меню: постоянная точка входа в Джарвиса.
//!
//! Иконка рисуется на лету (векторный «реактор» в RGBA), чтобы приложение
//! не зависело от внешних файлов. Меню трея и сама иконка живут на главном
//! потоке — так требует AppKit, — а события меню читаются в отдельном потоке
//! и передаются в интерфейс через обычный канал.

use std::sync::mpsc::Sender;

use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

/// Команда, пришедшая из трея.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    /// Показать окно и поднять его наверх.
    Show,
    /// Свернуть окно.
    Hide,
    /// Закрыть приложение.
    Quit,
}

/// Идентификаторы пунктов меню трея.
const ID_SHOW: &str = "jarvis-show";
const ID_HIDE: &str = "jarvis-hide";
const ID_QUIT: &str = "jarvis-quit";

/// Создаёт иконку в строке меню. Вызывается на главном потоке.
///
/// Иконка намеренно живёт «вечно»: удерживаем её в куче до конца процесса —
/// иначе macOS уберёт статус-элемент из строки меню.
pub fn start(tx: Sender<TrayCommand>) -> anyhow::Result<()> {
    let show = MenuItem::with_id(MenuId(ID_SHOW.to_string()), "Показать Джарвиса", true, None);
    let hide = MenuItem::with_id(MenuId(ID_HIDE.to_string()), "Свернуть окно", true, None);
    let quit = MenuItem::with_id(MenuId(ID_QUIT.to_string()), "Выход", true, None);

    let menu = Menu::new();
    menu.append_items(&[&show, &hide, &quit])?;

    let icon = Icon::from_rgba(reactor_rgba(32), 32, 32)
        .map_err(|e| anyhow::anyhow!("иконка трея не собрана: {e}"))?;

    let builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        // Левый клик по иконке — это «показать окно», меню живёт справа.
        .with_menu_on_left_click(false)
        .with_menu_on_right_click(true)
        .with_tooltip("J.A.R.V.I.S — голосовой ассистент");

    // Шаблонная иконка: macOS сама красит её под тему строки меню. Метод
    // объявлен только под macOS, на остальных платформах ставим иконку как есть.
    #[cfg(target_os = "macos")]
    let builder = builder.with_icon_templated(icon);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(icon);

    let tray = builder.build()?;

    // Трей держит меню внутри себя, поэтому достаточно удержать сам трей.
    let _tray = Box::leak(Box::new(tray));

    // События меню приходят из muda отдельным каналом.
    let menu_tx = tx.clone();
    let receiver = MenuEvent::receiver().clone();
    std::thread::spawn(move || {
        for event in receiver.iter() {
            let Some(command) = command_for(&event) else {
                continue;
            };
            if menu_tx.send(command).is_err() {
                // Приложение закрыто — поток больше не нужен.
                break;
            }
        }
    });

    // Клики по самой иконке: показываем окно.
    let receiver = TrayIconEvent::receiver().clone();
    std::thread::spawn(move || {
        for event in receiver.iter() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = tx.send(TrayCommand::Show);
            }
        }
    });

    Ok(())
}

/// Преобразует событие меню в команду приложения.
fn command_for(event: &MenuEvent) -> Option<TrayCommand> {
    match event.id().as_ref() {
        ID_SHOW => Some(TrayCommand::Show),
        ID_HIDE => Some(TrayCommand::Hide),
        ID_QUIT => Some(TrayCommand::Quit),
        _ => None,
    }
}

/// Рисует «реактор» для строки меню: кольцо с разрывом и ядро.
///
/// Изображение монохромное (важен только альфа-канал): macOS сам перекрашивает
/// шаблонные иконки под светлую и тёмную тему строки меню.
pub fn reactor_rgba(size: u32) -> Vec<u8> {
    let n = (size.max(8)) as usize;
    let mut rgba = vec![0u8; n * n * 4];

    let c = n as f32 / 2.0;
    let r_outer = n as f32 * 0.42;
    let thickness = n as f32 * 0.11;
    let r_inner = r_outer - thickness;
    let r_core = n as f32 * 0.13;
    // Разрыв кольца сверху справа — как у дугового реактора.
    let gap_center = -std::f32::consts::FRAC_PI_4;
    let gap_half = std::f32::consts::FRAC_PI_3;

    // Сглаживание: 3x3 сэмпла на пиксель.
    const SS: usize = 3;
    for y in 0..n {
        for x in 0..n {
            let mut hits = 0.0f32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    let dx = px - c;
                    let dy = py - c;
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist <= r_core {
                        hits += 1.0;
                        continue;
                    }
                    if dist > r_outer || dist < r_inner {
                        continue;
                    }
                    let mut angle = dy.atan2(dx);
                    if angle < 0.0 {
                        angle += std::f32::consts::TAU;
                    }
                    let mut delta = (angle - gap_center).abs();
                    if delta > std::f32::consts::PI {
                        delta = std::f32::consts::TAU - delta;
                    }
                    if delta > gap_half {
                        hits += 1.0;
                    }
                }
            }
            let alpha = (hits / (SS * SS) as f32).clamp(0.0, 1.0);
            let idx = (y * n + x) * 4;
            rgba[idx] = 0;
            rgba[idx + 1] = 0;
            rgba[idx + 2] = 0;
            rgba[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn иконка_трея_имеет_нужный_размер() {
        let rgba = reactor_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
    }

    #[test]
    fn в_иконке_есть_непрозрачные_пиксели() {
        let rgba = reactor_rgba(32);
        assert!(rgba.chunks(4).any(|px| px[3] > 200));
    }

    #[test]
    fn пункты_меня_распознаются() {
        let show = MenuEvent {
            id: MenuId(ID_SHOW.to_string()),
        };
        assert_eq!(command_for(&show), Some(TrayCommand::Show));
        let unknown = MenuEvent {
            id: MenuId("что-то ещё".to_string()),
        };
        assert_eq!(command_for(&unknown), None);
    }
}

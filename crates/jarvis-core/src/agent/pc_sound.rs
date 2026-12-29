//! All reads/writes happen on the command worker, never in the render pass.
//! Keep muting separate from volume, including repeated requests and retries.
use super::pc_intent::Sound;

pub(crate) trait Output {
    fn snapshot(&self) -> (Option<u8>, Option<bool>);
    fn write_mute(&self, value: bool) -> Result<(), String>;
    fn write_level(&self, percent: u8) -> Result<(), String>;
}
fn after(
    device: &impl Output,
    matches: impl Fn((Option<u8>, Option<bool>)) -> bool,
) -> (Option<u8>, Option<bool>) {
    let mut actual = device.snapshot();
    for delay in [20, 45, 75] {
        if matches(actual) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(delay));
        actual = device.snapshot();
    }
    actual
}
pub(crate) fn apply(device: &impl Output, cmd: Sound) -> Result<String, String> {
    let (volume, mute) = device.snapshot();
    match cmd {
        Sound::Read => match (volume, mute) {
            (Some(p), Some(true)) => Ok(format!("Звук выключен. Громкость {p}%.")),
            (Some(p), _) => Ok(format!("Громкость {p}%.")),
            (None, Some(m)) => Ok(if m {
                "Звук выключен."
            } else {
                "Звук включён."
            }
            .into()),
            _ => Err("Этот аудиовыход не сообщает громкость.".into()),
        },
        Sound::Mute(_) | Sound::Toggle => {
            let value = if let Sound::Mute(v) = cmd {
                v
            } else {
                !mute.ok_or("Не могу проверить состояние звука.")?
            };
            let mut level = volume;
            if mute != Some(value) {
                device.write_mute(value)?;
                let (p, m) = after(device, |(_, m)| m == Some(value));
                if m != Some(value) {
                    return Err("Устройство не подтвердило переключение звука.".into());
                }
                level = p;
            }
            Ok(if value {
                "Системный звук выключен.".to_owned()
            } else if level == Some(0) {
                "Звук включён. Громкость на нуле.".to_owned()
            } else if let Some(p) = level {
                format!("Звук включён. Громкость {p}%.")
            } else {
                "Системный звук включён.".into()
            })
        }
        Sound::Set(_) | Sound::Step(_) => {
            let target = match cmd {
                Sound::Set(n) => n.min(100),
                Sound::Step(delta) => (i16::from(volume.ok_or("Текущая громкость недоступна.")?)
                    .saturating_add(delta))
                .clamp(0, 100) as u8,
                _ => unreachable!(),
            };
            if volume != Some(target) {
                device.write_level(target)?;
            }
            let (now, silent) = after(device, |(v, _)| v.is_some_and(|p| p.abs_diff(target) <= 1));
            let actual = now.ok_or("Устройство не подтвердило громкость.")?;
            if actual.abs_diff(target) > 2 {
                return Err(format!(
                    "Запрошено {target}%, устройство сообщает {actual}%."
                ));
            }
            Ok(if silent == Some(true) && actual != 0 {
                format!("Громкость {actual}%. Звук пока выключен.")
            } else {
                format!("Громкость {actual}%.")
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[derive(Default)]
    struct Mock {
        state: Cell<(Option<u8>, Option<bool>)>,
        writes: Cell<u8>,
        fail: bool,
    }
    impl Output for Mock {
        fn snapshot(&self) -> (Option<u8>, Option<bool>) {
            self.state.get()
        }
        fn write_mute(&self, v: bool) -> Result<(), String> {
            if self.fail {
                return Err("Нет доступа".into());
            }
            self.writes.set(self.writes.get() + 1);
            self.state.set((self.snapshot().0, Some(v)));
            Ok(())
        }
        fn write_level(&self, n: u8) -> Result<(), String> {
            self.writes.set(self.writes.get() + 1);
            self.state.set((Some(n), self.snapshot().1));
            Ok(())
        }
    }
    #[test]
    fn spoken_sequence_preserves_volume() {
        use super::super::pc_intent::{Intent, parse};
        let dev = Mock::default();
        dev.state.set((Some(44), Some(false)));
        for (command, p, mute) in [
            ("Джарвис, mute!", 44, true),
            ("мьют", 44, true),
            ("Верни звук", 44, false),
            ("unmute", 44, false),
            ("прибавь громкость на десять процентов", 54, false),
            ("тише", 49, false),
            ("Громкость на сорок четыре процента.", 44, false),
        ] {
            let Some(Intent::Audio(cmd)) = parse(command) else {
                panic!("{command}")
            };
            apply(&dev, cmd).unwrap();
            assert_eq!(dev.snapshot(), (Some(p), Some(mute)), "{command}");
        }
        assert_eq!(dev.writes.get(), 5);
    }
    #[test]
    fn repeat_mute_keeps_level() {
        let dev = Mock::default();
        dev.state.set((Some(44), Some(false)));
        for _ in 0..2 {
            apply(&dev, Sound::Mute(true)).unwrap();
        }
        assert_eq!(dev.writes.get(), 1);
        assert_eq!(dev.snapshot(), (Some(44), Some(true)));
        for _ in 0..2 {
            apply(&dev, Sound::Mute(false)).unwrap();
        }
        assert_eq!(dev.writes.get(), 2);
        assert_eq!(dev.snapshot(), (Some(44), Some(false)));
    }
    #[test]
    fn level_and_errors() {
        let dev = Mock::default();
        assert!(apply(&dev, Sound::Step(5)).is_err());
        assert!(apply(&dev, Sound::Toggle).is_err());
        assert_eq!(dev.writes.get(), 0);
        dev.state.set((Some(98), Some(false)));
        apply(&dev, Sound::Step(10)).unwrap();
        assert_eq!(dev.snapshot().0, Some(100));
        apply(&dev, Sound::Step(-120)).unwrap();
        assert_eq!(dev.snapshot().0, Some(0));
        assert!(
            apply(
                &Mock {
                    fail: true,
                    ..Default::default()
                },
                Sound::Mute(true)
            )
            .is_err()
        );
    }
}

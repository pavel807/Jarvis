//! One serialized output backend for UI, built-in and named volume commands.
use super::{pc_intent::Sound, pc_sound, tool_call::ToolOutcome};
use crate::platform;
use std::sync::{Mutex, OnceLock};
type Snapshot = fn() -> (Option<u8>, Option<bool>);
struct Native {
    read: Snapshot,
    volume: fn(Option<u8>, i16) -> bool,
    mute: fn(Option<bool>) -> bool,
}
static SOUND: OnceLock<Native> = OnceLock::new();
static SERIAL: Mutex<()> = Mutex::new(());
/// Provide the same native audio functions that power the island buttons.
/// Headless builds and devices missing a property use the platform adapter.
pub fn install_sound(
    read: Snapshot,
    volume: fn(Option<u8>, i16) -> bool,
    mute: fn(Option<bool>) -> bool,
) {
    let _ = SOUND.set(Native { read, volume, mute });
}
struct System;
impl pc_sound::Output for System {
    fn snapshot(&self) -> (Option<u8>, Option<bool>) {
        let (level, mute) = SOUND
            .get()
            .map(|driver| (driver.read)())
            .unwrap_or_default();
        (
            level.or_else(platform::get_volume),
            mute.or_else(platform::is_muted),
        )
    }
    fn write_mute(&self, value: bool) -> Result<(), String> {
        if SOUND.get().is_some_and(|driver| (driver.mute)(Some(value))) {
            return Ok(());
        }
        platform::set_mute(value).map(|_| ())
    }
    fn write_level(&self, level: u8) -> Result<(), String> {
        if SOUND
            .get()
            .is_some_and(|driver| (driver.volume)(Some(level), 0))
            || platform::set_volume(level)
        {
            Ok(())
        } else {
            Err("Не удалось изменить громкость этого выхода.".into())
        }
    }
}
pub(crate) fn outcome(r: Result<String, String>) -> ToolOutcome {
    match r {
        Ok(s) => ToolOutcome::ok(s),
        Err(s) => ToolOutcome::fail(s),
    }
}
pub(crate) fn sound(action: Sound) -> ToolOutcome {
    let _lock = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    outcome(pc_sound::apply(&System, action))
}
// Keep the named-tool fallback deliberately narrow. The full command surface
// (including power and radios) is reserved for direct local input.
pub(crate) fn named_sound(name: &str) -> Option<ToolOutcome> {
    sound_action(name).map(sound)
}
pub(crate) fn sound_action(name: &str) -> Option<Sound> {
    let action = match name.trim().to_ascii_lowercase().as_str() {
        "mute" | "sound_mute" | "volume_mute" | "mute_volume" | "mute_sound" | "mute_audio" => {
            Sound::Mute(true)
        }
        "unmute" | "sound_unmute" | "volume_unmute" | "unmute_volume" | "unmute_sound"
        | "unmute_audio" => Sound::Mute(false),
        "volume_up" | "sound_up" => Sound::Step(5),
        "volume_down" | "sound_down" => Sound::Step(-5),
        "get_volume" | "sound_read" => Sound::Read,
        _ => return None,
    };
    Some(action)
}

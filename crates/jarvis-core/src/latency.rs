//! Keep configured speech limits and verification independent of response timing.
use std::sync::OnceLock;

pub(crate) fn fast() -> bool {
    static FAST: OnceLock<bool> = OnceLock::new();
    *FAST.get_or_init(|| std::env::var("JARVIS_FAST").as_deref() != Ok("0"))
}

pub(crate) fn end_pause(seconds: f32, voiced: usize, rate: usize, fast: bool) -> usize {
    // Change only the stock 600 ms. Keep extra room for pauses in dictation.
    let pause = if fast && seconds == 0.6 && rate != 0 {
        let duration = voiced as f32 / rate as f32;
        0.44 + 0.16 * ((duration - 1.25) / 1.0).clamp(0., 1.)
    } else {
        seconds
    };
    (rate as f32 * pause) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_commands_end_earlier() {
        assert_eq!(end_pause(0.6, 16000, 16000, true), 7040);
        assert_eq!(end_pause(0.6, 16000, 16000, false), 9600);
        assert_eq!(end_pause(0.6, 48000, 16000, true), 9600);
        for n in 0..50_000 {
            assert!(end_pause(0.6, n, 16000, true) <= end_pause(0.6, n + 1, 16000, true));
        }
    }
    #[test]
    fn user_settings_win() {
        for s in [0.35, 0.5, 0.75, 1.2] {
            assert_eq!(
                end_pause(s, 7000, 16000, true),
                end_pause(s, 7000, 16000, false)
            );
        }
    }
}

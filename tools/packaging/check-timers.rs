//! Exercise the real timer scheduler without speakers or native drivers.
#![allow(dead_code)]
mod audio {
    pub mod tts {
        #[derive(Debug)]
        pub enum AudioMessage {
            PlayWav(String),
            SynthesizeAndPlay(String),
            Stop,
        }
        pub fn wav_duration_secs(_: &std::path::Path) -> Option<f64> {
            Some(0.01)
        }
    }
}
mod io {
    pub mod paths {
        pub fn resolve_data_path(s: &str) -> std::path::PathBuf {
            s.into()
        }
    }
}
mod store {
    pub mod events {
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub enum TimerKind {
            Alarm,
            Timer,
        }
        pub type EventTx = std::sync::mpsc::Sender<JarvisEvent>;
        pub enum JarvisEvent {
            TimerStarted {
                id: u64,
                label: String,
                seconds: u64,
                kind: TimerKind,
            },
            TimerFired {
                id: u64,
                label: String,
                seconds: u64,
                kind: TimerKind,
            },
            TimerStopped {
                id: u64,
                label: String,
            },
        }
    }
}
#[path = "../../crates/jarvis-core/src/io/timers.rs"]
mod timers;
#[test]
fn no_lost_alarm_or_future_cancellation() {
    use audio::tts::AudioMessage;
    use std::{sync::mpsc::channel, time::Duration};
    use store::events::{JarvisEvent, TimerKind as K};
    let (events, rx) = channel();
    let (sound, messages) = channel();
    let future = timers::start(&events, &sound, "завтра", 86400, K::Alarm);
    let timer = timers::start(&events, &sound, "чай", 3600, K::Timer);
    for i in 0..50 {
        let now = timers::start(&events, &sound, "сейчас", 0, K::Alarm);
        loop {
            if let JarvisEvent::TimerFired { id, .. } =
                rx.recv_timeout(Duration::from_secs(2)).unwrap()
            {
                assert_eq!(id, now);
                break;
            }
        }
        assert!(timers::alarm_ringing());
        if i % 2 == 0 {
            let item = timers::cancel(&events, &sound, Some(K::Alarm), None).unwrap();
            assert!(item.ringing && item.id == now);
        } else {
            assert!(timers::silence_alarm(&events, &sound));
        }
        assert!(!timers::alarm_ringing());
        assert!(matches!(
            messages.try_iter().last(),
            Some(AudioMessage::Stop)
        ));
        assert!(!timers::silence_alarm(&events, &sound));
        assert_eq!(
            timers::active().iter().map(|t| t.id).collect::<Vec<_>>(),
            [future, timer]
        );
    }
    std::thread::sleep(Duration::from_millis(150));
    assert!(messages.try_recv().is_err());
    assert!(timers::cancel(&events, &sound, Some(K::Timer), Some(future)).is_none());
    timers::_clear_for_tests();
}

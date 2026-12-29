//! A single serial worker for both surfaces. Never query HAL from a paint pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub level: Option<u8>,
    pub muted: Option<bool>,
    pub failed: bool,
}
impl State {
    pub fn label(self) -> String {
        if self.failed {
            return "Ошибка".into();
        }
        self.level
            .map(|v| format!("{v}%"))
            .unwrap_or_else(|| "—".into())
    }
}
#[derive(Clone, Copy)]
pub enum Change {
    Set(u8),
    Step(i16),
    Mute(Option<bool>),
}

#[derive(Default)]
pub struct Sound {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    worker: std::sync::OnceLock<Worker>,
}
impl Sound {
    pub fn read(&self) -> State {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            *self
                .worker
                .get_or_init(Worker::start)
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            State::default()
        }
    }
    pub fn send(&self, _change: Change) {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let _ = self.worker.get_or_init(Worker::start).tx.send(_change);
        }
    }
}
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
#[cfg(any(target_os = "macos", target_os = "windows"))]
struct Worker {
    snapshot: Arc<Mutex<State>>,
    tx: mpsc::Sender<Change>,
}
#[cfg(any(target_os = "macos", target_os = "windows"))]
impl Worker {
    fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let snapshot = Arc::new(Mutex::new(State::default()));
        let state = snapshot.clone();
        std::thread::Builder::new()
            .name("Jarvis Sound".into())
            .spawn(move || {
                let mut failed_until = Instant::now();
                let mut pending = None;
                loop {
                    let (level, muted) = island_macos::system_sound();
                    *state.lock().unwrap_or_else(|e| e.into_inner()) = State {
                        level,
                        muted,
                        failed: Instant::now() < failed_until,
                    };
                    let mut cmd = match pending
                        .take()
                        .map(Ok)
                        .unwrap_or_else(|| rx.recv_timeout(Duration::from_millis(450)))
                    {
                        Ok(c) => c,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    };
                    if matches!(cmd, Change::Set(_)) {
                        std::thread::sleep(Duration::from_millis(16));
                        while let Ok(next) = rx.try_recv() {
                            if matches!(next, Change::Set(_)) {
                                cmd = next;
                            } else {
                                pending = Some(next);
                                break;
                            }
                        }
                    }
                    let ok = match cmd {
                        Change::Set(n) => island_macos::change_volume(Some(n), 0),
                        Change::Step(delta) => island_macos::change_volume(None, delta),
                        Change::Mute(mute) => island_macos::system_mute(mute),
                    };
                    failed_until = if ok {
                        Instant::now()
                    } else {
                        Instant::now() + Duration::from_secs(2)
                    };
                }
            })
            .expect("Jarvis Sound worker");
        Self { snapshot, tx }
    }
}

// Background commands use the same OS endpoint as the volume slider.
#[cfg(any(windows, target_os = "macos"))]
pub use island_macos::{change_volume, system_mute, system_sound};

//! Single-threaded GPUI link. Neither side owns the other window or a second engine.
use gpui_kit::Hsla;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Idle,
    Listening,
    Thinking,
    Speaking,
    Paused,
    Offline,
}

impl Mode {
    pub fn motion(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Listening => 1,
            Self::Thinking => 2,
            Self::Speaking => 3,
            Self::Paused | Self::Offline => 4,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Готов",
            Self::Thinking => "Думаю",
            Self::Speaking => "Говорю",
            Self::Listening => "Слушаю",
            Self::Paused => "Пауза",
            Self::Offline => "Нет связи",
        }
    }
    pub fn active(self) -> bool {
        matches!(self, Self::Speaking | Self::Listening | Self::Thinking)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Activate,
    Show,
    Timer,
    Pause,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Signal {
    pub mode: Mode,
    pub level: f32,
}

#[derive(Clone, Copy)]
pub enum PanelRequest {
    Show(usize),
    Collapse,
}
#[derive(Clone, Copy)]
pub enum Transport {
    Play,
    Pause,
    Skip(i16),
    Previous,
    Toggle,
    Next,
}
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub seekable: bool,
    pub art: Option<std::sync::Arc<gpui_kit::Image>>,
}
#[derive(Default)]
struct HostSignals {
    sound: crate::sound::Sound,
    voice: Cell<Option<Signal>>,
    rotor: Cell<Option<crate::orbit::Frame>>,
    timer: Cell<Option<u64>>,
    request: Cell<Option<PanelRequest>>,
}

#[derive(Default)]
struct OverlayStatus {
    visible: Cell<bool>,
    colors: Cell<Option<(Hsla, Hsla)>>,
    music: Cell<f32>,
    track: RefCell<Option<Track>>,
}

#[derive(Default)]
struct Commands {
    transport: RefCell<VecDeque<Transport>>,
    queue: RefCell<VecDeque<Action>>,
}

impl OverlayStatus {
    fn reset(&self) {
        self.visible.set(false);
        self.track.take();
        self.colors.set(None);
        self.music.set(0.0);
    }
}

#[derive(Default)]
pub struct Channel {
    host: HostSignals,
    overlay: OverlayStatus,
    commands: Commands,
}
pub type Link = Rc<Channel>;

impl Channel {
    pub fn voice(&self) -> &Cell<Option<Signal>> {
        &self.host.voice
    }

    pub fn rotor(&self) -> &Cell<Option<crate::orbit::Frame>> {
        &self.host.rotor
    }

    pub fn colors(&self) -> &Cell<Option<(Hsla, Hsla)>> {
        &self.overlay.colors
    }

    pub fn track(&self) -> &RefCell<Option<Track>> {
        &self.overlay.track
    }

    pub fn sound(&self) -> &crate::sound::Sound {
        &self.host.sound
    }

    pub fn transport(&self) -> &RefCell<VecDeque<Transport>> {
        &self.commands.transport
    }

    pub fn timer(&self) -> &Cell<Option<u64>> {
        &self.host.timer
    }

    pub fn visible(&self) -> &Cell<bool> {
        &self.overlay.visible
    }

    pub fn request(&self) -> &Cell<Option<PanelRequest>> {
        &self.host.request
    }

    pub fn music(&self) -> &Cell<f32> {
        &self.overlay.music
    }

    pub(crate) fn closed(&self) {
        self.overlay.reset();
        self.commands.transport.take();
    }

    pub fn control(&self, action: Transport) {
        let mut q = self.commands.transport.borrow_mut();
        if q.len() < 16 {
            q.push_back(action);
        }
    }
    pub fn send(&self, action: Action) {
        let mut q = self.commands.queue.borrow_mut();
        if q.back() != Some(&action) && q.len() < 4 {
            q.push_back(action);
        }
    }
    pub fn take(&self) -> Option<Action> {
        self.commands.queue.borrow_mut().pop_front()
    }
}

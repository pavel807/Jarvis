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
pub struct Channel {
    pub voice: Cell<Option<Signal>>,
    pub rotor: Cell<Option<crate::orbit::Frame>>,
    pub colors: Cell<Option<(Hsla, Hsla)>>,
    pub track: RefCell<Option<Track>>,
    pub sound: crate::sound::Sound,
    pub transport: RefCell<VecDeque<Transport>>,
    pub timer: Cell<Option<u64>>,
    pub visible: Cell<bool>,
    pub request: Cell<Option<PanelRequest>>,
    pub music: Cell<f32>,
    queue: RefCell<VecDeque<Action>>,
}
pub type Link = Rc<Channel>;

impl Channel {
    pub fn control(&self, action: Transport) {
        let mut q = self.transport.borrow_mut();
        if q.len() < 16 {
            q.push_back(action);
        }
    }
    pub fn send(&self, action: Action) {
        let mut q = self.queue.borrow_mut();
        if q.back() != Some(&action) && q.len() < 4 {
            q.push_back(action);
        }
    }
    pub fn take(&self) -> Option<Action> {
        self.queue.borrow_mut().pop_front()
    }
}

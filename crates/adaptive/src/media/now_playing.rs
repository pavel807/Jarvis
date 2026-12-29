use super::{
    art::{Prepared, Processor},
    color,
    playback::{Playback, SleepTimer, shifted},
    routing::{self, Output, Selection},
    spectrum::{BANDS, Meter, Spectrum},
};
use crate::{animations::Crossfade, bridge::Transport, theme::ThemeColors};
#[cfg(target_os = "windows")]
use island_macos::remote::SystemStream;
#[cfg(target_os = "macos")]
use media_remote::{Controller, NowPlayingPerl as SystemStream, Subscription};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

pub struct Artwork {
    pub cover: Arc<gpui_kit::Image>,
    pub backdrop: Arc<gpui_kit::Image>,
    colors: Option<color::Colors>,
}

enum Command {
    Play,
    Toggle,
    Pause,
    Next,
    Previous,
    Seek(f64),
}

pub enum Scrub {
    Begin(Option<f32>),
    Drag(Option<f32>),
    Finish(Option<f32>),
    Cancel,
}

pub struct MediaState {
    stream: Arc<SystemStream>,
    commands: mpsc::Sender<Command>,
    detected: Arc<Mutex<Vec<Output>>>,
    outputs: Vec<Output>,
    selection: Selection,
    session: bool,
    output: Option<Output>,
    source: Option<String>,
    source_name: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    playback: Playback,
    sleep: SleepTimer,
    preview: Option<f32>,
    sampled_at: Instant,
    artwork: Crossfade<Option<Artwork>>,
    processor: Processor,
    cover_key: Option<(u32, u32, u64)>,
    fallback: Option<color::Colors>,
    spectrum: Option<Spectrum>,
    meter: Meter,
    capture_key: Option<(Vec<u32>, bool)>,
    eq_enabled: bool,
    manual_audio: bool,
    muted: bool,
    message: Option<(String, Instant)>,
}

impl MediaState {
    pub fn new() -> (
        Self,
        async_channel::Receiver<()>,
        async_channel::Receiver<Prepared>,
    ) {
        // Use the system stream adapter only. NowPlaying::new registers a
        // second, in-process MediaRemote callback even before any fallback
        // is needed. A denied query may pass a null CFDictionary to it.
        let (processor, ready) = Processor::new();
        let stream = Arc::new(SystemStream::new());
        let (tx, changes) = async_channel::bounded(1);
        let notify = tx.clone();
        stream.subscribe(move |_| {
            let _ = notify.try_send(());
        });
        let (commands, rx) = mpsc::channel();
        let remote = stream.clone();
        std::thread::Builder::new()
            .name("Jarvis Island".into())
            .spawn(move || {
                for cmd in rx {
                    match cmd {
                        Command::Play => {
                            remote.play();
                        }
                        Command::Pause => {
                            remote.pause();
                        }
                        Command::Toggle => {
                            remote.toggle();
                        }
                        Command::Previous => {
                            remote.previous();
                        }
                        Command::Next => {
                            remote.next();
                        }
                        Command::Seek(pos) => remote.set_elapsed_time(pos),
                    }
                }
            })
            .expect("Jarvis Island worker");
        // HAL discovery does not record audio. Two matching samples avoid
        // switching sources for a single notification sound.
        let detected = Arc::new(Mutex::new(Vec::new()));
        let shared = detected.clone();
        std::thread::Builder::new()
            .name("Jarvis Player".into())
            .spawn(move || {
                let mut last = Vec::new();
                while !tx.is_closed() {
                    let found = island_macos::outputs();
                    if found == last {
                        let mut visible = shared.lock().unwrap_or_else(|e| e.into_inner());
                        if *visible != found {
                            *visible = found.clone();
                            let _ = tx.try_send(());
                        }
                    }
                    last = found;
                    std::thread::sleep(Duration::from_millis(450));
                }
            })
            .expect("Jarvis Player worker");
        (
            Self {
                stream,
                commands,
                detected,
                outputs: vec![],
                selection: Selection::Auto,
                session: false,
                output: None,
                source: None,
                source_name: None,
                title: None,
                artist: None,
                album: None,
                playback: Playback::default(),
                sleep: SleepTimer::default(),
                preview: None,
                sampled_at: Instant::now(),
                artwork: Crossfade::new(None),
                cover_key: None,
                processor,
                fallback: None,
                spectrum: None,
                meter: Meter::default(),
                capture_key: None,
                eq_enabled: true,
                manual_audio: false,
                muted: false,
                message: None,
            },
            changes,
            ready,
        )
    }

    pub fn refresh(&mut self) {
        self.outputs = self
            .detected
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let stream = self.stream.get_info();
        // A missing session is valid. Keep the Core Audio source fallback.
        let info = stream.as_ref().filter(|i| {
            // Some macOS previews publish an empty system session too.
            !matches!(self.selection, Selection::Auto)
                || i.title.as_ref().is_some_and(|s| !s.trim().is_empty())
                || !routing::preview(
                    i.bundle_id.as_deref().unwrap_or_default(),
                    i.bundle_name.as_deref().unwrap_or_default(),
                )
        });
        let clean = |field: &Option<String>| field.clone().filter(|s| !s.trim().is_empty());
        let title = info.and_then(|i| clean(&i.title));
        let artist = info.and_then(|i| clean(&i.artist));
        let album = info.and_then(|i| clean(&i.album));
        let bundle = info.and_then(|i| clean(&i.bundle_id));
        let playback = info
            .map(|i| {
                Playback::from_session(i.is_playing, i.playback_rate, i.elapsed_time, i.duration)
            })
            .unwrap_or_default();
        self.session = playback.playing
            || title.is_some()
            || artist.is_some()
            || album.is_some()
            || playback.duration > 0.0
            || info.is_some_and(|i| i.album_cover.is_some());
        if matches!(&self.selection, Selection::Output(id) if !self.outputs.iter().any(|o|o.id==*id))
            || self.selection == Selection::Session && !self.session
        {
            self.selection = Selection::Auto;
        }
        let mute_pin = self
            .output
            .as_ref()
            .filter(|_| self.muted)
            .map(|o| Selection::Output(o.id.clone()));
        let output = routing::pick(
            mute_pin.as_ref().unwrap_or(&self.selection),
            self.session,
            playback.playing,
            bundle.as_deref(),
            &self.outputs,
        )
        .cloned();
        let switched = self.output.as_ref().map(|o| &o.id) != output.as_ref().map(|o| &o.id);
        if switched {
            self.preview = None;
            self.muted = false;
            self.message = None;
        }
        #[cfg(windows)]
        if switched || self.output != output {
            self.muted = output.as_ref().is_some_and(|o| o.muted);
        }
        self.output = output;
        if self.session || self.output.is_some() {
            self.manual_audio = false;
        }
        if let Some(o) = &self.output {
            let id = o.id.clone();
            let name = if routing::preview(&id, &o.name) {
                "Быстрый просмотр".to_owned()
            } else {
                o.name.clone()
            };
            drop(stream);
            if switched || self.source.as_deref() != Some(&id) {
                let icon = if id.starts_with("pid:") {
                    None
                } else {
                    #[cfg(target_os = "macos")]
                    {
                        media_remote::get_bundle_info(&id).and_then(|i| i.icon)
                    }
                    #[cfg(target_os = "windows")]
                    {
                        None
                    }
                };
                self.set_cover(icon);
            }
            self.cover_key = None;
            self.source = Some(id);
            self.source_name = Some(name);
            self.title = None;
            self.artist = None;
            self.album = None;
            self.playback = Playback::default();
        } else {
            let changed = switched
                || self.title != title
                || self.artist != artist
                || self.album != album
                || self.source != bundle;
            if changed {
                self.preview = None;
            }
            self.source = bundle;
            self.source_name = info
                .filter(|_| self.session)
                .and_then(|i| clean(&i.bundle_name));
            self.title = title;
            self.artist = artist;
            self.album = album;
            self.playback = playback;
            self.sampled_at = Instant::now();
            let cover = info.and_then(|i| i.album_cover.as_ref());
            let key = cover.map(cover_key);
            let same_sleeve = key.is_some() && self.cover_key == key;
            let replace = !same_sleeve && (changed || key.is_some() || !self.session);
            let image = if replace && self.session {
                cover
                    .or_else(|| info.and_then(|i| i.bundle_icon.as_ref()))
                    .cloned()
            } else {
                None
            };
            drop(stream);
            if replace {
                self.cover_key = key;
                self.set_cover(image);
            }
        }
        self.fallback = self
            .title
            .as_deref()
            .map(|title| color::from_track(title, self.artist.as_deref()));
        let owner = self
            .source
            .as_deref()
            .or(self.source_name.as_deref())
            .filter(|_| self.has_info());
        if self.sleep.cancel_if_changed(owner) {
            self.note("Таймер отменён".into());
        }
        self.sync_capture();
    }

    pub fn timer_left(&self) -> Option<u64> {
        self.sleep.remaining(Instant::now())
    }
    pub fn can_time(&self) -> bool {
        self.has_info() && (self.source.is_some() || self.source_name.is_some())
    }
    pub fn set_timer(&mut self, minutes: u32) {
        if minutes == 0 || self.can_time() {
            self.sleep.set(
                Instant::now(),
                minutes,
                self.source.as_deref().or(self.source_name.as_deref()),
            );
        }
    }
    pub fn check_timer(&mut self) {
        if self.timer_left() == Some(0) {
            // Confirm ownership once at expiry, including paused sessions.
            self.refresh();
            if self
                .sleep
                .fire(Instant::now(), self.is_playing() && self.has_info())
            {
                let _ = self.commands.send(Command::Pause);
                self.note("Таймер • запрос паузы".into());
            }
        }
    }
    pub fn transport(&self, action: Transport) {
        match action {
            Transport::Play => self.play(),
            Transport::Pause => self.pause(),
            Transport::Skip(delta) => self.skip(f64::from(delta)),
            Transport::Toggle => self.toggle(),
            Transport::Next => self.next(),
            Transport::Previous => self.previous(),
        }
    }

    fn skip(&self, seconds: f64) {
        if self.has_info()
            && let Some(pos) = shifted(self.elapsed(), seconds, self.duration())
        {
            let _ = self.commands.send(Command::Seek(pos));
        }
    }
    pub fn track_text(&self) -> Option<String> {
        let title = self.title()?;
        Some(match self.artist() {
            Some(artist) => format!("{artist} — {title}"),
            None => title.to_owned(),
        })
    }
    pub fn copied(&mut self) {
        self.note("Трек скопирован".into());
    }

    fn sync_capture(&mut self) {
        let processes = self
            .output
            .as_ref()
            .or_else(|| {
                self.outputs.iter().find(|o| {
                    self.source
                        .as_deref()
                        .is_some_and(|s| routing::same_app(s, &o.id))
                })
            })
            .map(|o| o.processes.clone())
            .unwrap_or_default();
        let wanted = if cfg!(windows) {
            !self.muted && self.eq_enabled && (self.is_playing() || self.audio_only())
        } else {
            self.muted || self.eq_enabled && (self.is_playing() || self.audio_only())
        };
        let key = wanted.then_some((processes, self.muted));
        if self.capture_key == key {
            return;
        }
        self.spectrum = None;
        self.capture_key = key;
        if let Some((ids, muted)) = &self.capture_key {
            let mut tap = Spectrum::start(ids, *muted);
            if !tap.active() && !*muted && !ids.is_empty() && self.output.is_none() {
                tap = Spectrum::start(&[], false);
            }
            self.spectrum = Some(tap);
        }
    }

    pub fn cycle(&mut self) {
        self.selection = routing::next(&self.selection, self.session, &self.outputs);
        self.manual_audio = false;
        self.muted = false;
        self.refresh();
    }
    pub fn selection_name(&self) -> &'static str {
        match self.selection {
            Selection::Auto => "Авто",
            Selection::Session => "Медиа",
            Selection::Output(_) => "Выход",
        }
    }
    pub fn can_cycle(&self) -> bool {
        !self.outputs.is_empty()
    }
    pub fn toggle_eq(&mut self) {
        if self.eq_failed() {
            self.capture_key = None;
        } else if !self.has_info() && self.output.is_none() {
            self.manual_audio = !self.manual_audio;
            self.eq_enabled = self.manual_audio;
        } else {
            self.eq_enabled = !self.eq_enabled;
        }
        self.sync_capture();
    }
    #[cfg(target_os = "windows")]
    pub fn toggle_mute(&mut self) {
        if let Some(o) = &self.output {
            if island_macos::mute_output(&o.processes, !self.muted) {
                self.muted = !self.muted;
                self.sync_capture();
            } else {
                self.note("Источник недоступен".into());
            }
        }
    }
    #[cfg(target_os = "macos")]
    pub fn toggle_mute(&mut self) {
        let Some(o) = &self.output else {
            return;
        };
        if !self.muted && !island_macos::outputs().contains(o) {
            self.note("Источник изменился".into());
            return;
        }
        self.muted = !self.muted;
        if !self.muted {
            self.refresh();
            return;
        }
        self.sync_capture();
        if self.muted && self.eq_failed() {
            self.muted = false;
            self.sync_capture();
            self.note("Не удалось отключить звук".into());
        }
    }
    fn play(&self) {
        let _ = self.commands.send(Command::Play);
    }
    fn pause(&self) {
        let _ = self.commands.send(Command::Pause);
    }
    fn note(&mut self, text: String) {
        self.message = Some((text, Instant::now()));
    }
    pub fn message(&self) -> Option<&str> {
        self.message
            .as_ref()
            .filter(|(_, t)| t.elapsed() < Duration::from_secs(3))
            .map(|(s, _)| s.as_str())
    }
    pub fn muted(&self) -> bool {
        self.muted
    }
    pub fn can_mute(&self) -> bool {
        self.output.is_some()
    }
    pub fn eq_failed(&self) -> bool {
        self.spectrum.as_ref().is_some_and(|s| !s.active())
    }
    pub fn eq_enabled(&self) -> bool {
        self.eq_enabled
    }
    pub fn live(&self) -> bool {
        self.eq_enabled && self.spectrum.as_ref().is_some_and(Spectrum::active)
    }
    pub fn audio_only(&self) -> bool {
        self.output.is_some() || self.manual_audio
    }
    pub fn update_bands(&mut self) -> bool {
        self.spectrum.as_mut().is_some_and(Spectrum::update)
    }
    pub fn art_layers(&self) -> (Option<&Artwork>, Option<&Artwork>, f32) {
        let (old, new, mix) = self.artwork.layers(Option::as_ref);
        (old.flatten(), new, mix)
    }

    pub fn cover_image(&self) -> Option<Arc<gpui_kit::Image>> {
        self.art_layers().1.map(|art| art.cover.clone())
    }

    pub fn animate_artwork(&mut self, now: Instant, reduce: bool) -> bool {
        self.artwork.frame(now, reduce)
    }

    pub fn preview(&self) -> Option<f32> {
        self.preview
    }

    pub fn scrub(&mut self, action: Scrub) -> bool {
        match action {
            Scrub::Begin(value) => self.preview = value,
            Scrub::Drag(value) if self.preview.is_some() => self.preview = value,
            Scrub::Finish(value) => {
                let Some(last) = self.preview.take() else {
                    return false;
                };
                self.seek(value.unwrap_or(last));
            }
            Scrub::Cancel => return self.preview.take().is_some(),
            Scrub::Drag(_) => return false,
        }
        true
    }

    pub fn animate_bands(&mut self, now: Instant, reduce: bool) -> bool {
        let target = self
            .spectrum
            .as_ref()
            .filter(|_| self.live())
            .map_or(&[0.0; BANDS], |s| &s.bands);
        self.meter.frame(now, target, reduce)
    }
    pub fn bands(&self) -> [f32; BANDS] {
        self.meter.levels
    }
    pub fn theme(&self, mut theme: ThemeColors) -> ThemeColors {
        let colors = self.art_layers().1.and_then(|a| a.colors);
        // Prefer track-specific colors over a generic player icon.
        let resolved = if self.cover_key.is_some() {
            colors.or(self.fallback)
        } else {
            self.fallback.or(colors)
        };
        if let Some(c) = resolved {
            theme.accent = gpui_kit::rgb(c.main).into();
            theme.flare = gpui_kit::rgb(c.detail).into();
            theme.ink = theme.on_accent.blend(theme.accent.opacity(0.23));
        }
        theme
    }
    pub fn is_playing(&self) -> bool {
        self.playback.playing
    }
    pub fn has_info(&self) -> bool {
        self.session && self.output.is_none()
    }
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }
    pub fn source_name(&self) -> Option<&str> {
        self.source_name.as_deref()
    }
    pub fn album(&self) -> Option<&str> {
        self.album.as_deref()
    }
    pub fn artist(&self) -> Option<&str> {
        self.artist.as_deref()
    }
    pub fn elapsed(&self) -> f64 {
        self.playback
            .position(self.sampled_at.elapsed().as_secs_f64())
    }
    pub fn duration(&self) -> f64 {
        self.playback.duration
    }
    pub fn progress_fraction(&self) -> f32 {
        self.playback
            .fraction(self.sampled_at.elapsed().as_secs_f64())
    }
    fn set_cover(&mut self, image: Option<image::DynamicImage>) {
        if image.is_none() {
            self.artwork = Crossfade::new(None);
        }
        self.processor.request(image);
    }
    pub fn apply_art(&mut self, result: Prepared) -> bool {
        if result.revision != self.processor.revision {
            return false;
        }
        let png = |bytes| {
            Arc::new(gpui_kit::Image::from_bytes(
                gpui_kit::ImageFormat::Png,
                bytes,
            ))
        };
        self.artwork.replace(result.art.map(|art| Artwork {
            cover: png(art.cover),
            backdrop: png(art.backdrop),
            colors: art.colors,
        }));
        true
    }
    fn toggle(&self) {
        if self.has_info() {
            let _ = self.commands.send(Command::Toggle);
        }
    }
    fn next(&self) {
        if self.has_info() {
            let _ = self.commands.send(Command::Next);
        }
    }
    fn previous(&self) {
        if self.has_info() {
            let _ = self.commands.send(Command::Previous);
        }
    }
    fn seek(&self, fraction: f32) {
        if self.has_info() && self.duration() > 0.0 && fraction.is_finite() {
            let _ = self.commands.send(Command::Seek(
                self.duration() * fraction.clamp(0.0, 1.0) as f64,
            ));
        }
    }
}
fn cover_key(img: &image::DynamicImage) -> (u32, u32, u64) {
    use std::hash::{DefaultHasher, Hasher};
    let mut hasher = DefaultHasher::new();
    hasher.write(img.as_bytes());
    (img.width(), img.height(), hasher.finish())
}

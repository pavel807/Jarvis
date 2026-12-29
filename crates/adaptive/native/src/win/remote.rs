//! GSMTC and thumbnails are read off the UI thread, with a single command queue.
use image::DynamicImage;
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Tags,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::DataReader,
    core::Result,
};

#[derive(Default)]
pub struct Info {
    pub title: Option<String>,
    pub album: Option<String>,
    pub artist: Option<String>,
    pub bundle_id: Option<String>,
    pub bundle_name: Option<String>,
    pub is_playing: Option<bool>,
    pub playback_rate: Option<f64>,
    pub elapsed_time: Option<f64>,
    pub duration: Option<f64>,
    pub album_cover: Option<DynamicImage>,
    pub bundle_icon: Option<DynamicImage>,
}
enum Action {
    Play,
    Pause,
    Toggle,
    Previous,
    Next,
    Seek(f64),
}
impl Action {
    fn run(self, s: &Session) -> Result<bool> {
        match self {
            Self::Play => s.TryPlayAsync()?,
            Self::Pause => s.TryPauseAsync()?,
            Self::Toggle => s.TryTogglePlayPauseAsync()?,
            Self::Next => s.TrySkipNextAsync()?,
            Self::Previous => s.TrySkipPreviousAsync()?,
            Self::Seek(pos) => {
                let start = s.GetTimelineProperties()?.StartTime()?.Duration;
                s.TryChangePlaybackPositionAsync(start.saturating_add((pos.max(0.) * 1e7) as i64))?
            }
        }
        .join()
    }
}
fn art(tags: &Tags) -> Option<DynamicImage> {
    let stream = tags.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if !(1..=8_388_608).contains(&size) {
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let n = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut bytes = vec![0; n as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(80 * 1024 * 1024);
    decoder.limits(limits);
    let image = decoder.decode().ok()?;
    Some(if image.width().max(image.height()) > 768 {
        image.thumbnail(768, 768)
    } else {
        image
    })
}
fn snapshot(s: &Session, prev: Option<&Info>, retry: bool) -> Result<Info> {
    let source = s.SourceAppUserModelId()?.to_string();
    let playback = s.GetPlaybackInfo()?;
    let playing = playback.PlaybackStatus()? == Status::Playing;
    let rate = playback
        .PlaybackRate()
        .and_then(|v| v.Value())
        .unwrap_or(1.);
    let tags = s.TryGetMediaPropertiesAsync()?.join()?;
    let title = tags.Title().ok().map(|t| t.to_string());
    let album = tags.AlbumTitle().ok().map(|t| t.to_string());
    let artist = tags.Artist().ok().map(|t| t.to_string());
    let old = prev.filter(|p| {
        p.bundle_id.as_ref() == Some(&source)
            && p.title == title
            && p.album == album
            && p.artist == artist
    });
    let cover = match old {
        Some(p) if p.album_cover.is_some() || !retry => p.album_cover.clone(),
        _ => art(&tags),
    };
    let mut info = Info {
        title,
        artist,
        album,
        bundle_name: Some(source.rsplit('!').next().unwrap_or(&source).to_owned()),
        bundle_id: Some(source),
        album_cover: cover,
        is_playing: Some(playing),
        playback_rate: Some(rate),
        ..Default::default()
    };
    if let Ok(t) = s.GetTimelineProperties() {
        let start = t.StartTime()?.Duration;
        let seconds = |n: i64| n.saturating_sub(start).max(0) as f64 / 1e7;
        let mut pos = seconds(t.Position()?.Duration);
        if playing && let Ok(update) = t.LastUpdatedTime() {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64()
                + 11644473600.;
            let age = now - update.UniversalTime as f64 / 1e7;
            if (0.0..86400.).contains(&age) {
                pos += age * rate.max(0.);
            }
        }
        info.elapsed_time = Some(pos);
        info.duration = Some(seconds(t.EndTime()?.Duration));
    }
    Ok(info)
}
pub struct SystemStream {
    info: Arc<Mutex<Option<Arc<Info>>>>,
    tx: mpsc::Sender<Action>,
    rx: Mutex<Option<mpsc::Receiver<Action>>>,
}
impl Default for SystemStream {
    fn default() -> Self {
        Self::new()
    }
}
impl SystemStream {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            info: Default::default(),
            tx,
            rx: Mutex::new(Some(rx)),
        }
    }
    pub fn get_info(&self) -> Option<Arc<Info>> {
        self.info.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn subscribe(&self, notify: impl Fn(()) + Send + 'static) {
        let Some(rx) = self.rx.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        let data = self.info.clone();
        std::thread::Builder::new()
            .name("Jarvis Media".into())
            .spawn(move || {
                super::init();
                let mut manager = None;
                let mut last_attempt = Instant::now();
                let mut misses = 0;
                loop {
                    if manager.is_none() {
                        manager = Manager::RequestAsync().and_then(|op| op.join()).ok();
                    }
                    let session = manager.as_ref().and_then(|m| m.GetCurrentSession().ok());
                    let prev = data.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let retry = last_attempt.elapsed() >= Duration::from_secs(3);
                    if retry {
                        last_attempt = Instant::now();
                    }
                    let snap = session
                        .as_ref()
                        .and_then(|s| snapshot(s, prev.as_deref(), retry).ok());
                    if snap.is_none() {
                        misses += 1;
                    } else {
                        misses = 0;
                    }
                    if misses > 5 {
                        manager = None;
                        misses = 2;
                    }
                    if snap.is_some() || (misses >= 2 && prev.is_some()) {
                        *data.lock().unwrap_or_else(|e| e.into_inner()) = snap.map(Arc::new);
                        notify(());
                    }
                    match rx.recv_timeout(Duration::from_millis(if session.is_some() {
                        600
                    } else {
                        1000
                    })) {
                        Ok(cmd) => {
                            if let Some(current) =
                                manager.as_ref().and_then(|m| m.GetCurrentSession().ok())
                            {
                                if !matches!(cmd.run(&current), Ok(true)) {
                                    eprintln!("GSMTC: команда не принята");
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            })
            .expect("Jarvis Media worker");
    }
    pub fn play(&self) {
        let _ = self.tx.send(Action::Play);
    }
    pub fn pause(&self) {
        let _ = self.tx.send(Action::Pause);
    }
    pub fn toggle(&self) {
        let _ = self.tx.send(Action::Toggle);
    }
    pub fn next(&self) {
        let _ = self.tx.send(Action::Next);
    }
    pub fn previous(&self) {
        let _ = self.tx.send(Action::Previous);
    }
    pub fn set_elapsed_time(&self, pos: f64) {
        let _ = self.tx.send(Action::Seek(pos));
    }
}

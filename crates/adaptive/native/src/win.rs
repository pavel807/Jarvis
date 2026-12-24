//! Windows boundary. COM objects stay on the thread that owns the apartment.
use super::output::Output;
use std::sync::{Arc, Mutex};
use windows::{
    Win32::{Media::Audio::*, System::Com::*},
    core::{Interface, Result},
};
pub mod overlay;
pub mod remote;
pub use jarvis_endpoint::{change_volume, system_mute, system_sound};
use jarvis_endpoint::{device, init};
fn sessions() -> Result<Vec<(u32, ISimpleAudioVolume)>> {
    let mut out = vec![];
    // SAFETY: all interfaces are kept in the calling apartment. Invalidated sessions are skipped.
    unsafe {
        let manager: IAudioSessionManager2 = device()?.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let Ok(s) = list.GetSession(i) else { continue };
            if s.GetState().ok() != Some(AudioSessionStateActive) {
                continue;
            }
            if let (Ok(pid), Ok(vol)) = (
                s.cast::<IAudioSessionControl2>()
                    .and_then(|c| c.GetProcessId()),
                s.cast::<ISimpleAudioVolume>(),
            ) && pid > 0
                && pid != std::process::id()
            {
                out.push((pid, vol));
            }
        }
    }
    Ok(out)
}
pub fn outputs() -> Vec<Output> {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::*};
    let mut out = std::collections::BTreeMap::new();
    for (pid, volume) in sessions().unwrap_or_default() {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: only query the image name for the current audio session, close the handle on both paths.
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                continue;
            };
            let ok = QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(h);
            if ok.is_err() {
                continue;
            }
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let name = std::path::Path::new(&path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        // SAFETY: this is a live session reference owned by the discovery thread.
        let muted = unsafe { volume.GetMute() }.is_ok_and(|v| v.as_bool());
        out.entry(pid)
            .and_modify(|o: &mut Output| o.muted &= muted)
            .or_insert(Output {
                id: format!("{name}:{pid}"),
                name,
                muted,
                processes: vec![pid],
            });
    }
    out.into_values().collect()
}
pub fn mute_output(ids: &[u32], value: bool) -> bool {
    let mut changed = false;
    for (pid, v) in sessions().unwrap_or_default() {
        if ids.contains(&pid) {
            // SAFETY: the caller selected this audio session, event GUID is optional.
            changed |= unsafe { v.SetMute(value, std::ptr::null()) }.is_ok();
        }
    }
    changed
}
// WASAPI capture on a render device is loopback, never microphone capture.
pub struct AudioCapture {
    ring: Arc<Mutex<super::pcm::Ring>>,
    rate: f64,
    _stream: cpal::Stream,
}
impl AudioCapture {
    pub fn start(_ids: &[u32], muted: bool) -> Option<Self> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        if muted {
            return None;
        }
        let device = cpal::default_host().default_output_device()?;
        let config = device.default_output_config().ok()?.config();
        let rate = config.sample_rate as f64;
        let channels = usize::from(config.channels);
        let ring = Arc::new(Mutex::new(super::pcm::Ring::default()));
        let shared = ring.clone();
        let stream = device
            .build_input_stream(
                config,
                move |samples: &[f32], _| {
                    if let Ok(mut r) = shared.try_lock() {
                        r.push_interleaved(samples, channels);
                    }
                },
                |e| eprintln!("WASAPI: {e}"),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(Self {
            ring,
            rate,
            _stream: stream,
        })
    }
    pub fn sample_rate(&self) -> f64 {
        self.rate
    }
    pub fn take(&self) -> Option<([f32; super::FFT_SIZE], usize)> {
        self.ring.try_lock().ok()?.take()
    }
}

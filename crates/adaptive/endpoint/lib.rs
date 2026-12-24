//! Shared Windows audio and device bindings. Keep COM values on the calling thread.
#![cfg(windows)]
use windows::{
    Win32::{
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::{Com::*, WinRT::*},
    },
    core::Result,
};
struct Runtime(bool);
impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: thread-local drop runs on the initializing thread.
        if self.0 {
            unsafe { RoUninitialize() }
        }
    }
}
thread_local! {
 static COM: Runtime=Runtime({
    // SAFETY: no borrowed resources, paired with RoUninitialize on success.
    unsafe{RoInitialize(RO_INIT_MULTITHREADED)}.is_ok()
 });
}
pub fn init() {
    COM.with(|_| ());
}
pub fn device() -> Result<IMMDevice> {
    init();
    // SAFETY: local COM pointers are RAII-managed and never cross apartments.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(eRender, eMultimedia)
    }
}
fn volume() -> Result<IAudioEndpointVolume> {
    // SAFETY: the generic interface ID is supplied by the windows binding.
    unsafe { device()?.Activate(CLSCTX_ALL, None) }
}
pub fn system_sound() -> (Option<u8>, Option<bool>) {
    let Ok(v) = volume() else { return (None, None) };
    // SAFETY: v remains alive until both reads complete.
    unsafe {
        (
            v.GetMasterVolumeLevelScalar()
                .ok()
                .map(|x| (x.clamp(0., 1.) * 100.).round() as u8),
            v.GetMute().ok().map(|x| x.as_bool()),
        )
    }
}
pub fn change_volume(set: Option<u8>, step: i16) -> bool {
    let Ok(v) = volume() else { return false };
    // SAFETY: volume is bounded, event context is optional.
    unsafe {
        let Ok(prev) = v.GetMasterVolumeLevelScalar() else {
            return false;
        };
        let n = set.map_or(prev + step as f32 / 100., |x| x as f32 / 100.);
        v.SetMasterVolumeLevelScalar(n.clamp(0., 1.), std::ptr::null())
            .is_ok()
    }
}
pub fn system_mute(set: Option<bool>) -> bool {
    let Ok(v) = volume() else { return false };
    // SAFETY: v owns the endpoint reference, context is optional.
    unsafe {
        let Ok(prev) = v.GetMute() else { return false };
        v.SetMute(set.unwrap_or(!prev.as_bool()), std::ptr::null())
            .is_ok()
    }
}
pub fn radio(wifi: bool, change: Option<bool>) -> Option<bool> {
    use windows::Devices::Radios::*;
    init();
    let kind = if wifi {
        RadioKind::WiFi
    } else {
        RadioKind::Bluetooth
    };
    let all = Radio::GetRadiosAsync().ok()?.join().ok()?;
    let device = (0..all.Size().ok()?)
        .filter_map(|i| all.GetAt(i).ok())
        .find(|r| r.Kind().ok() == Some(kind))?;
    if let Some(on) = change {
        if Radio::RequestAccessAsync().ok()?.join().ok()? != RadioAccessStatus::Allowed {
            return None;
        }
        let wanted = if on { RadioState::On } else { RadioState::Off };
        if device.SetStateAsync(wanted).ok()?.join().ok()? != RadioAccessStatus::Allowed {
            return None;
        }
        for _ in 0..15 {
            if device.State().ok()? == wanted {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }
    match device.State().ok()? {
        RadioState::On => Some(true),
        RadioState::Off => Some(false),
        _ => None,
    }
}

pub fn foreground() -> Option<(String, String)> {
    use windows::{
        Win32::{Foundation::CloseHandle, System::Threading::*, UI::WindowsAndMessaging::*},
        core::PWSTR,
    };
    // SAFETY: query only the foreground process. The opened process handle is
    // closed before any early return. Buffers live through each Win32 call.
    unsafe {
        let h = GetForegroundWindow();
        if h.0.is_null() {
            return None;
        }
        let mut id = 0;
        GetWindowThreadProcessId(h, Some(&mut id));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        let ok =
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        ok.ok()?;
        let file = String::from_utf16_lossy(&path[..len as usize]);
        let name = std::path::Path::new(&file)
            .file_stem()?
            .to_string_lossy()
            .to_string();
        let mut title = vec![0u16; 4096];
        let n = GetWindowTextW(h, &mut title);
        if h != GetForegroundWindow() {
            return None;
        }
        Some((
            name,
            format!(
                "{} · {} · {}",
                id,
                h.0 as usize,
                String::from_utf16_lossy(&title[..n as usize])
            ),
        ))
    }
}
pub mod input;

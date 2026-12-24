//! Core Audio hardware properties. No automation, player APIs, or key events.
use super::output::{Output, same_app};
use core_foundation::{
    base::TCFType,
    string::{CFString, CFStringRef},
};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use std::{collections::BTreeMap, ffi::c_void, ptr};

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}
fn property(key: &[u8; 4], scope: &[u8; 4]) -> Address {
    Address {
        selector: u32::from_be_bytes(*key),
        scope: u32::from_be_bytes(*scope),
        element: 0,
    }
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        id: u32,
        addr: *const Address,
        qsize: u32,
        qual: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        id: u32,
        addr: *const Address,
        qsize: u32,
        qual: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        id: u32,
        addr: *const Address,
        qsize: u32,
        qual: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> i32;
}

fn scalar(id: u32, address: &Address) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    // SAFETY: this helper reads only four-byte HAL properties into a u32.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            address,
            0,
            ptr::null(),
            &mut size,
            (&raw mut value).cast(),
        )
    };
    (status == 0 && size == 4).then_some(value)
}

fn process_ids() -> Vec<u32> {
    let address = property(b"prs#", b"glob");
    let mut size = 0;
    // SAFETY: the size query writes one u32, with no qualifier.
    let status = unsafe { AudioObjectGetPropertyDataSize(1, &address, 0, ptr::null(), &mut size) };
    if status != 0 || size == 0 || size > 1024 * 1024 || !size.is_multiple_of(4) {
        return vec![];
    }
    let mut ids = vec![0u32; (size / 4) as usize];
    // SAFETY: size is the exact byte capacity of ids. Core Audio receives
    // that bound as its in/out size even if the process list changes.
    let status = unsafe {
        AudioObjectGetPropertyData(
            1,
            &address,
            0,
            ptr::null(),
            &mut size,
            ids.as_mut_ptr().cast(),
        )
    };
    if status != 0 || !size.is_multiple_of(4) || size as usize > ids.len() * 4 {
        return vec![];
    }
    ids.truncate((size / 4) as usize);
    ids
}

fn bundle(id: u32) -> Option<String> {
    let mut value: CFStringRef = ptr::null();
    let mut size = size_of::<CFStringRef>() as u32;
    // SAFETY: pbid returns an owned CFStringRef in pointer-sized storage.
    unsafe {
        if AudioObjectGetPropertyData(
            id,
            &property(b"pbid", b"glob"),
            0,
            ptr::null(),
            &mut size,
            (&raw mut value).cast(),
        ) != 0
            || size as usize != size_of::<CFStringRef>()
            || value.is_null()
        {
            return None;
        }
        Some(CFString::wrap_under_create_rule(value).to_string())
    }
}

fn process_name(pid: u32) -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: proc_name receives the exact capacity of the writable buffer.
    let length =
        unsafe { libc::proc_name(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 {
        return None;
    }
    Some(
        String::from_utf8_lossy(&buffer[..(length as usize).min(buffer.len())])
            .trim_end_matches('\0')
            .to_string(),
    )
}

pub fn outputs() -> Vec<Output> {
    autoreleasepool(|_| {
        let mut map = BTreeMap::new();
        let mut regular = Vec::new();
        for object in process_ids() {
            if scalar(object, &property(b"piro", b"glob")) != Some(1) {
                continue;
            }
            let Some(pid) = scalar(object, &property(b"ppid", b"glob")) else {
                continue;
            };
            if pid == std::process::id() || pid == 0 {
                continue;
            }
            let process = NSRunningApplication::runningApplicationWithProcessIdentifier(pid as i32);
            let bundle = bundle(object)
                .filter(|s| !s.is_empty())
                .or_else(|| process.as_ref()?.bundleIdentifier().map(|s| s.to_string()))
                .unwrap_or_else(|| format!("pid:{pid}"));
            // A browser audio process can have a helper bundle with a suffix.
            if regular.is_empty() {
                let running = NSWorkspace::sharedWorkspace().runningApplications();
                for app in running.iter() {
                    if app.activationPolicy() == NSApplicationActivationPolicy::Regular
                        && let Some(id) = app.bundleIdentifier()
                    {
                        regular.push((
                            id.to_string(),
                            app.localizedName()
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| id.to_string()),
                        ));
                    }
                }
            }
            let owner = regular
                .iter()
                .filter(|(id, _)| same_app(id, &bundle))
                .max_by_key(|(id, _)| id.len());
            let (id, name) = if let Some(pair) = owner {
                pair.clone()
            } else {
                // A command-line or menu bar player may have no regular
                // application window. Use its OS process name in that case.
                let Some(name) = process
                    .and_then(|p| p.localizedName().map(|s| s.to_string()))
                    .or_else(|| process_name(pid))
                else {
                    continue;
                };
                if matches!(
                    name.as_str(),
                    "coreaudiod" | "audioiod" | "audiomxd" | "SystemUIServer" | "usernoted"
                ) {
                    continue;
                }
                (bundle, name)
            };
            let output = map.entry(id.clone()).or_insert_with(|| Output {
                id,
                name,
                processes: vec![],
            });
            output.processes.push(object);
        }
        let mut list: Vec<_> = map.into_values().collect();
        for out in &mut list {
            out.processes.sort_unstable();
        }
        list
    })
}

fn level(device: u32, addr: &Address) -> Option<f32> {
    scalar(device, addr)
        .map(f32::from_bits)
        .filter(|v| (0.0..=1.0).contains(v))
}
pub fn system_sound() -> (Option<u8>, Option<bool>) {
    let Some(device) = scalar(1, &property(b"dOut", b"glob")) else {
        return (None, None);
    };
    let level = [b"vmvc", b"volm"]
        .iter()
        .find_map(|k| level(device, &property(k, b"outp")));
    let mute = scalar(device, &property(b"mute", b"outp")).map(|v| v != 0);
    (level.map(|v| (v * 100.).round() as u8), mute)
}

fn set_scalar(device: u32, addr: &Address, value: u32) -> bool {
    // SAFETY: the HAL selectors below accept exactly four bytes (Float32
    // volume or UInt32 mute). The stack value lives through the call.
    let status = unsafe {
        AudioObjectSetPropertyData(device, addr, 0, ptr::null(), 4, (&raw const value).cast())
    };
    status == 0
}
pub fn system_mute(value: Option<bool>) -> bool {
    let Some(device) = scalar(1, &property(b"dOut", b"glob")) else {
        return false;
    };
    let addr = property(b"mute", b"outp");
    let Some(old) = scalar(device, &addr) else {
        return false;
    };
    let target = value.unwrap_or(old == 0);
    (old != 0) == target || set_scalar(device, &addr, u32::from(target))
}
pub fn change_volume(absolute: Option<u8>, delta: i16) -> bool {
    let Some(device) = scalar(1, &property(b"dOut", b"glob")) else {
        return false;
    };
    for k in [b"vmvc", b"volm"] {
        let addr = property(k, b"outp");
        let Some(old) = level(device, &addr) else {
            continue;
        };
        let next = absolute
            .map_or(old + delta as f32 / 100., |v| v as f32 / 100.)
            .clamp(0., 1.);
        if set_scalar(device, &addr, next.to_bits()) {
            return true;
        }
    }
    false
}

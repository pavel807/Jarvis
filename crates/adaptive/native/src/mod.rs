//! Safe surface of the macOS bridge. FFI is confined to the three bindings.
#![deny(
    unsafe_code,
    unsafe_op_in_unsafe_fn,
    clippy::undocumented_unsafe_blocks
)]

pub mod output;
mod pcm;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod capture;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod hal;
#[allow(unsafe_code)]
pub mod window;

#[cfg(target_os = "macos")]
pub use capture::AudioCapture;
#[cfg(target_os = "macos")]
pub use hal::{change_volume, outputs, system_mute, system_sound};
pub use pcm::FFT_SIZE;

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod win;
#[cfg(target_os = "windows")]
pub use win::{
    AudioCapture, change_volume, mute_output, outputs, remote, system_mute, system_sound,
};

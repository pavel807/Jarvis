//! Cross-platform screen capture: one JPEG-encoded frame of the main display.
//!
//! - macOS: `screencapture -x -t jpg`
//! - Windows: PowerShell `System.Drawing` `CopyFromScreen`
//! - Linux: `grim` (Wayland) → `gnome-screenshot` → `scrot` → `import` (ImageMagick)
//!
//! No external crates: only `std::process::Command`. The host can override
//! with a native GPU-backed source via the `FrameSource` trait.

use std::path::PathBuf;

use crate::types::{DisplayGeometry, Frame};

/// A source of screen frames (ring buffer).
pub trait FrameSource: Send + Sync {
    /// Last `n` frames (newest last).
    fn latest(&self, n: usize) -> Vec<Frame>;
    /// Most recent frame, if any.
    fn newest(&self) -> Option<Frame>;
}

/// Capture one JPEG frame of the main display.
pub fn capture_frame() -> Frame {
    let jpeg = capture_raw();
    let (w, h) = jpeg_dimensions(&jpeg);
    let geom = DisplayGeometry {
        display_id: 0,
        x: 0.0,
        y: 0.0,
        width_pt: f64::from(w),
        height_pt: f64::from(h),
        scale: if cfg!(target_os = "macos") { 2.0 } else { 1.0 },
        is_main: true,
    };
    Frame {
        jpeg,
        width: w,
        height: h,
        t: now_secs(),
        seq: next_seq(),
        display: Some(geom),
        changed: true,
        diff: 0.0,
        label: String::new(),
        meta: serde_json::Value::Null,
    }
}

/// Read (width, height) from a JPEG SOF marker — no image crate needed.
///
/// Parses segment lengths with bounds checks and fails back to 1280x720 on
/// malformed, truncated or non-JPEG data.
fn jpeg_dimensions(jpeg: &[u8]) -> (i32, i32) {
    const FALLBACK: (i32, i32) = (1280, 720);
    if jpeg.get(..2) != Some(&[0xFF, 0xD8]) {
        return FALLBACK;
    }
    let mut i = 2usize;
    while let Some(&byte) = jpeg.get(i) {
        if byte != 0xFF {
            i += 1;
            continue;
        }
        // Skip fill bytes; a marker is 0xFF followed by a nonzero code.
        let mut j = i + 1;
        while jpeg.get(j) == Some(&0xFF) {
            j += 1;
        }
        let Some(&marker) = jpeg.get(j) else {
            break;
        };
        i = j + 1;
        // Standalone markers carry no length field.
        if matches!(marker, 0x00 | 0x01 | 0xD0..=0xD9) {
            continue;
        }
        let Some(&b0) = jpeg.get(i) else { break };
        let Some(&b1) = jpeg.get(i + 1) else { break };
        let len = usize::from(u16::from_be_bytes([b0, b1]));
        if len < 2 {
            break;
        }
        let Some(seg_end) = i.checked_add(len) else {
            break;
        };
        if seg_end > jpeg.len() {
            break;
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            // SOF payload: precision(1), height(2), width(2) after the length.
            let Some(hb) = jpeg.get(i + 3..i + 5) else {
                break;
            };
            let Some(wb) = jpeg.get(i + 5..i + 7) else {
                break;
            };
            let h = i32::from(u16::from_be_bytes([hb[0], hb[1]]));
            let w = i32::from(u16::from_be_bytes([wb[0], wb[1]]));
            if w > 0 && h > 0 {
                return (w, h);
            }
            break;
        }
        i = seg_end;
    }
    FALLBACK
}

/// Minimal JPEG header — model sees a blank frame.
fn blank_jpeg() -> Vec<u8> {
    vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00,
    ]
}

/// Unique, owner-only temp path for one capture. Creating the file up front
/// with `create_new` keeps a local attacker from pre-planting a symlink or
/// racing another capture's output.
fn temp_capture_path() -> Option<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "freefall-frame-{}-{nanos}-{n}.jpg",
        std::process::id()
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(&path).ok()?;
    Some(path)
}

/// Read a finished capture and remove the temp file.
#[cfg(any(windows, test, target_os = "macos"))]
fn read_capture(tmp: &std::path::Path) -> Vec<u8> {
    let bytes = std::fs::read(tmp).unwrap_or_default();
    let _ = std::fs::remove_file(tmp);
    if bytes.is_empty() {
        blank_jpeg()
    } else {
        bytes
    }
}

// ---------------------------------------------------------------- macOS
#[cfg(target_os = "macos")]
fn capture_raw() -> Vec<u8> {
    let Some(tmp) = temp_capture_path() else {
        return blank_jpeg();
    };
    let tmp_arg = tmp.to_string_lossy().into_owned();
    let status = std::process::Command::new("screencapture")
        .args(["-x", "-m", "-t", "jpg", tmp_arg.as_str()])
        .status();
    match status {
        Ok(s) if s.success() => read_capture(&tmp),
        _ => {
            let _ = std::fs::remove_file(&tmp);
            blank_jpeg()
        }
    }
}

// ---------------------------------------------------------------- Windows
#[cfg(target_os = "windows")]
fn capture_raw() -> Vec<u8> {
    let Some(tmp) = temp_capture_path() else {
        return blank_jpeg();
    };
    let tmp_arg = tmp.to_string_lossy().into_owned();
    // PowerShell single-quoted string: only `'` needs doubling.
    let tmp_s = tmp_arg.replace('\'', "''");
    let script = format!(
        r#"Add-Type -AssemblyName System.Windows.Forms,System.Drawing;
Add-Type -Namespace Dive -Name Dpi -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();';
[Dive.Dpi]::SetProcessDPIAware() | Out-Null;
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds;
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height;
$g = [System.Drawing.Graphics]::FromImage($bmp);
$g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size);
$bmp.Save('{tmp_s}', [System.Drawing.Imaging.ImageFormat]::Jpeg);
$g.Dispose(); $bmp.Dispose()"#
    );
    use std::os::windows::process::CommandExt;
    let status = std::process::Command::new("powershell")
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-Command", &script])
        .status();
    match status {
        Ok(s) if s.success() => read_capture(&tmp),
        _ => {
            let _ = std::fs::remove_file(&tmp);
            blank_jpeg()
        }
    }
}

// ---------------------------------------------------------------- Linux
#[cfg(target_os = "linux")]
fn capture_raw() -> Vec<u8> {
    let Some(tmp) = temp_capture_path() else {
        return blank_jpeg();
    };
    let tmp_arg = tmp.to_string_lossy().into_owned();
    let tmp_s = tmp_arg.as_str();
    // Try Wayland-first tools, then X11 ones, then ImageMagick.
    let attempts: &[(&str, &[&str])] = &[
        ("grim", &[tmp_s]),
        ("gnome-screenshot", &["-f", tmp_s]),
        ("scrot", &[tmp_s]),
        ("import", &["-window", "root", tmp_s]),
        (
            "ffmpeg",
            &["-y", "-f", "x11grab", "-i", ":0", "-frames:v", "1", tmp_s],
        ),
    ];
    for (cmd, args) in attempts {
        if let Ok(s) = std::process::Command::new(cmd).args(*args).status()
            && s.success()
            && let Ok(bytes) = std::fs::read(&tmp)
            && bytes.len() > 100
        {
            let _ = std::fs::remove_file(&tmp);
            return bytes;
        }
    }
    let _ = std::fs::remove_file(&tmp);
    blank_jpeg()
}

// ---------------------------------------------------------------- fallback
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn capture_raw() -> Vec<u8> {
    let _ = temp_capture_path();
    blank_jpeg()
}

/// A `FrameSource` that captures on every `newest()` call.
pub struct LiveSource;

impl FrameSource for LiveSource {
    fn latest(&self, n: usize) -> Vec<Frame> {
        (0..n).map(|_| capture_frame()).collect()
    }

    fn newest(&self) -> Option<Frame> {
        Some(capture_frame())
    }
}

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

static SEQ: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
fn next_seq() -> i64 {
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sof_jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        // APP0 segment with a 4-byte payload.
        v.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x06, 1, 2, 3, 4]);
        // SOF0: length 17, precision 8, height, width, 3 components.
        v.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        v.extend_from_slice(&[0xFF, 0xD9]);
        v
    }

    #[test]
    fn parses_sof_dimensions() {
        assert_eq!(jpeg_dimensions(&sof_jpeg(1920, 1080)), (1920, 1080));
        assert_eq!(jpeg_dimensions(&sof_jpeg(1, 2)), (1, 2));
    }

    #[test]
    fn malformed_jpeg_falls_back_without_panicking() {
        let (fw, fh) = (1280, 720);
        assert_eq!(jpeg_dimensions(&[]), (fw, fh));
        assert_eq!(jpeg_dimensions(&[0xFF]), (fw, fh));
        assert_eq!(jpeg_dimensions(&blank_jpeg()), (fw, fh));
        // Wrong magic.
        assert_eq!(jpeg_dimensions(&[0, 0, 0xFF, 0xC0, 0, 17]), (fw, fh));
        // SOF length points past the end of the buffer.
        assert_eq!(
            jpeg_dimensions(&[0xFF, 0xD8, 0xFF, 0xC0, 0x10, 0x00, 0, 1, 0, 1]),
            (fw, fh)
        );
        // Segment length below the minimum.
        assert_eq!(
            jpeg_dimensions(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 0, 0]),
            (fw, fh)
        );
        // SOF segment is complete but carries zero dimensions.
        assert_eq!(jpeg_dimensions(&sof_jpeg(0, 0)), (fw, fh));
    }

    #[test]
    fn temp_capture_paths_are_unique_and_private() {
        let a = temp_capture_path().expect("temp file a");
        let b = temp_capture_path().expect("temp file b");
        assert_ne!(a, b);
        assert!(a.exists() && b.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&a).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(read_capture(&a), blank_jpeg());
        assert!(!a.exists());
        let _ = std::fs::remove_file(&b);
    }
}

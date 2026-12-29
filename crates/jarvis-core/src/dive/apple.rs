//! Window-only ScreenCaptureKit and Apple Vision. Never captures a display.
use super::{Frame, Rect, Target};
use block2::RcBlock;
use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_foundation::{NSRect, NSString};
use std::ffi::c_void;
use std::sync::mpsc;
use std::time::Duration;

type Raw = *mut AnyObject;
type Ref = *const c_void;
#[repr(C)]
struct CGImage {
    _private: [u8; 0],
}
// SAFETY: this opaque type is used only as CGImageRef in Objective-C signatures.
unsafe impl objc2::encode::RefEncode for CGImage {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGImage", &[]));
}
#[link(name = "ScreenCaptureKit", kind = "framework")]
unsafe extern "C" {}
#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGImageGetWidth(image: Ref) -> usize;
    fn CGImageGetHeight(image: Ref) -> usize;
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGColorSpaceRelease(space: Ref);
    fn CGBitmapContextCreate(
        bytes: *mut c_void,
        w: usize,
        h: usize,
        bits: usize,
        row: usize,
        space: Ref,
        flags: u32,
    ) -> Ref;
    fn CGContextDrawImage(ctx: Ref, rect: NSRect, image: Ref);
    fn CGContextRelease(ctx: Ref);
}
fn rgb(image: Ref) -> Result<Vec<u8>, String> {
    // SAFETY: ScreenCaptureKit owns the non-null CGImage throughout this completion handler.
    // Buffer sizes are bounded and the context is released before returning.
    unsafe {
        let w = CGImageGetWidth(image);
        let h = CGImageGetHeight(image);
        if !(1..=1440).contains(&w) || !(1..=1440).contains(&h) {
            return Err("Размер изображения вне допустимого диапазона.".into());
        }
        let mut bytes = vec![0u8; w * h * 4];
        let color = CGColorSpaceCreateDeviceRGB();
        if color.is_null() {
            return Err("Нет цветового пространства.".into());
        }
        let ctx = CGBitmapContextCreate(bytes.as_mut_ptr().cast(), w, h, 8, w * 4, color, 5);
        CGColorSpaceRelease(color);
        if ctx.is_null() {
            return Err("Не удалось создать кадр.".into());
        }
        let mut r = NSRect::default();
        r.size.width = w as f64;
        r.size.height = h as f64;
        CGContextDrawImage(ctx, r, image);
        CGContextRelease(ctx);
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|b| [b[0], b[1], b[2]])
            .collect())
    }
}
fn recognize(image: Ref) -> Result<Vec<String>, String> {
    // SAFETY: native ImageRequestHandler runs synchronously. All Objective-C
    // objects are borrowed in the completion pool or held by Retained.
    unsafe {
        let req: Retained<AnyObject> = msg_send![class!(VNRecognizeTextRequest), new];
        let _: () = msg_send![&*req,setRecognitionLevel:0isize];
        let _: () = msg_send![&*req,setUsesLanguageCorrection:Bool::NO];
        let _: () = msg_send![&*req,setAutomaticallyDetectsLanguage:Bool::YES];
        let opts: Retained<AnyObject> = msg_send![class!(NSDictionary), new];
        let alloc: objc2::rc::Allocated<AnyObject> =
            msg_send![class!(VNImageRequestHandler), alloc];
        let handler: Option<Retained<AnyObject>> =
            msg_send![alloc,initWithCGImage:image.cast::<CGImage>(), options:&*opts];
        let handler = handler.ok_or("Vision не создал обработчик.")?;
        let requests: Retained<AnyObject> = msg_send![class!(NSArray),arrayWithObject:&*req];
        let mut err: Raw = std::ptr::null_mut();
        let ok: Bool = msg_send![&*handler,performRequests:&*requests, error:&mut err];
        if !ok.as_bool() {
            return Err("Vision не распознал окно.".into());
        }
        let observations: Option<Retained<AnyObject>> = msg_send![&*req, results];
        let mut lines = vec![];
        if let Some(obs) = observations {
            let count: usize = msg_send![&*obs, count];
            for i in 0..count.min(90) {
                let item: Retained<AnyObject> = msg_send![&*obs,objectAtIndex:i];
                let best: Retained<AnyObject> = msg_send![&*item,topCandidates:1usize];
                let candidate: Option<Retained<AnyObject>> = msg_send![&*best, firstObject];
                if let Some(hit) = candidate {
                    let confidence: f32 = msg_send![&*hit, confidence];
                    if confidence < 0.42 {
                        continue;
                    }
                    let label: Retained<NSString> = msg_send![&*hit, string];
                    lines.push(label.to_string().chars().take(120).collect())
                }
            }
        }
        Ok(lines)
    }
}
fn matches(r: NSRect, expected: Rect) -> bool {
    (r.origin.x - expected.x as f64).abs() < 3.0
        && (r.origin.y - expected.y as f64).abs() < 3.0
        && (r.size.width - expected.width as f64).abs() < 3.0
        && (r.size.height - expected.height as f64).abs() < 3.0
}
fn schedule(
    content: Raw,
    target: Target,
    old: Option<u32>,
    pixels: bool,
    tx: mpsc::Sender<Result<(Frame, u32), String>>,
) -> Result<(), String> {
    // SAFETY: SCShareableContent is borrowed from its completion block. Bind
    // a unique PID + frame once, then require exactly the same CGWindowID.
    unsafe {
        let windows: Retained<AnyObject> = msg_send![content, windows];
        let count: usize = msg_send![&*windows, count];
        let mut matched = None;
        for i in 0..count {
            let win: Retained<AnyObject> = msg_send![&*windows,objectAtIndex:i];
            let app: Option<Retained<AnyObject>> = msg_send![&*win, owningApplication];
            let Some(app) = app else { continue };
            let pid: i32 = msg_send![&*app, processID];
            if pid as u32 != target.pid {
                continue;
            }
            let id: u32 = msg_send![&*win, windowID];
            let rect: NSRect = msg_send![&*win, frame];
            if old.is_some_and(|o| o != id) || !matches(rect, target.rect) {
                continue;
            }
            if matched.is_some() {
                return Err("У нескольких окон одинаковое положение. Раздвиньте их.".into());
            }
            matched = Some((win, id))
        }
        let (win, id) = matched.ok_or(
            "Не нашёл выбранное окно в ScreenCaptureKit. Проверьте разрешение на запись экрана.",
        )?;
        let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class!(SCContentFilter), alloc];
        let filter: Option<Retained<AnyObject>> =
            msg_send![alloc,initWithDesktopIndependentWindow:&*win];
        let filter = filter.ok_or("Не удалось ограничить кадр выбранным окном.")?;
        let config: Retained<AnyObject> = msg_send![class!(SCStreamConfiguration), new];
        let (w, h) = target.size();
        let _: () = msg_send![&*config,setWidth:w as usize];
        let _: () = msg_send![&*config,setHeight:h as usize];
        let _: () = msg_send![&*config,setShowsCursor:Bool::NO];
        let _: () = msg_send![&*config,setIgnoreShadowsSingleWindow:Bool::YES];
        let block = RcBlock::new(move |image: Ref, error: Raw| {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || -> Result<(Frame, u32), String> {
                    if !error.is_null() || image.is_null() {
                        return Err("Не удалось получить изображение окна.".into());
                    }
                    let width = CGImageGetWidth(image) as u32;
                    let height = CGImageGetHeight(image) as u32;
                    let words = if pixels { vec![] } else { recognize(image)? };
                    let data = if pixels { rgb(image)? } else { vec![] };
                    Ok((
                        Frame {
                            width,
                            height,
                            data,
                            words,
                        },
                        id,
                    ))
                },
            ))
            .unwrap_or_else(|_| Err("Сбой распознавания окна.".into()));
            let _ = tx.send(result);
        });
        let _: () = msg_send![class!(SCScreenshotManager),captureImageWithFilter:&*filter, configuration:&*config, completionHandler:&*block];
        Ok(())
    }
}
pub fn capture(target: Target, window_id: &mut Option<u32>, pixels: bool) -> Result<Frame, String> {
    let old = *window_id;
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |content: Raw, error: Raw| {
        if !error.is_null() || content.is_null() {
            let _ = tx.send(Err(
                "Разрешите Jarvis запись экрана и перезапустите приложение.".into(),
            ));
            return;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            schedule(content, target, old, pixels, tx.clone())
        }))
        .unwrap_or_else(|_| Err("Сбой ScreenCaptureKit.".into()));
        if let Err(e) = result {
            let _ = tx.send(Err(e));
        }
    });
    // SAFETY: ScreenCaptureKit copies the completion block. All captured state
    // is owned; late completions after timeout drop the frame.
    unsafe {
        let _: () = msg_send![class!(SCShareableContent),getShareableContentExcludingDesktopWindows:Bool::YES, onScreenWindowsOnly:Bool::NO, completionHandler:&*block];
    }
    let (frame, id) = rx
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| "ScreenCaptureKit не ответил.")??;
    *window_id = Some(id);
    Ok(frame)
}

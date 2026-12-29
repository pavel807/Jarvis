#![forbid(unsafe_code)]
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn main() {
    use gpui_kit::*;
    gpui_kit::application().run(|cx| {
        gpui_kit::base::init(cx);
        #[cfg(target_os = "macos")]
        cx.set_activation_policy(ActivationPolicy::Accessory);
        jarvis_island::open(cx, jarvis_island::bridge::Link::default());
    });
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn main() {
    eprintln!("Для музыкального острова нужна macOS или Windows.");
}

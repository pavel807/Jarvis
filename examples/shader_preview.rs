//! Превью WGSL-фона в PNG без запуска окна.
//!
//! ```sh
//! cargo run --example shader_preview
//! ```

fn main() {
    let time: f32 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(4.0);
    let path = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "/tmp/jarvis_wgsl.png".to_string());
    if let Err(error) = jarvis::shader3d::render_preview(&path, time) {
        eprintln!("✗ shader: {error}");
        std::process::exit(1);
    }
    println!("✓ {path}");
}

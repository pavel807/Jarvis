//! Превью-рендер реактора в PNG без запуска окна.
//!
//! ```sh
//! cargo run --example reactor_preview
//! ```
//!
//! Кладёт два кадра в /tmp: спокойный и горящий. Нужен, чтобы глазами
//! проверить текстуры и свечение ядра, не запуская интерфейс.

fn main() {
    let quiet = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/reactor_quiet.png".to_string());
    let lit = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "/tmp/reactor_lit.png".to_string());
    if let Err(e) = jarvis::core3d::render_preview(&quiet, 0.0) {
        eprintln!("✗ покой: {e}");
        std::process::exit(1);
    }
    if let Err(e) = jarvis::core3d::render_preview(&lit, 1.0) {
        eprintln!("✗ горящий: {e}");
        std::process::exit(1);
    }
    println!("✓ {quiet}");
    println!("✓ {lit}");
}

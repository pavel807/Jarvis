//! Превью WGSL-спрайтов в PNG без запуска окна.
//!
//! Пекарня работает в своём headless-контексте `wgpu`, поэтому все глифы,
//! кольцо, ореол и небо можно испечь и положить в файлы — без окна и без
//! GPUI. Это быстрый способ увидеть, что шейдер не сломался.
//!
//! ```sh
//! cargo run --example sprite_preview
//! ```

use image::RgbaImage;
use jarvis::scene::Scene;
use jarvis::shader_sprite::{IconId, Spec, bake_to_rgba};

use gpui_kit::Hsla;

/// Цвет из hex-значения 0xRRGGBB.
fn color(hex: u32) -> Hsla {
    Hsla::from(gpui_kit::rgba(hex))
}

/// Тёмный фон, на котором неон читается.
const BG: [u8; 3] = [7, 7, 15];

/// Наложить спрайт на фон: альфа спрайта смешивается с подложкой.
fn blit(dst: &mut [u8], dst_w: usize, x: usize, y: usize, src: &[u8], src_w: usize, src_h: usize) {
    for row in 0..src_h {
        for col in 0..src_w {
            let s = (row * src_w + col) * 4;
            let d = ((y + row) * dst_w + (x + col)) * 4;
            let a = src[s + 3] as f32 / 255.0;
            for channel in 0..3 {
                let base = BG[channel] as f32;
                let value = src[s + channel] as f32;
                dst[d + channel] = (base * (1.0 - a) + value * a).round().clamp(0.0, 255.0) as u8;
            }
            dst[d + 3] = 255;
        }
    }
}

/// Сохранить кадр в PNG.
fn save(path: &str, width: usize, height: usize, pixels: &[u8]) {
    let image = RgbaImage::from_raw(width as u32, height as u32, pixels.to_vec())
        .unwrap_or_else(|| panic!("не собрался кадр {width}×{height}"));
    image.save(path).unwrap_or_else(|e| panic!("не сохранился {path}: {e}"));
    println!("✓ {path} ({width}×{height})");
}

fn main() {
    let prefix = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/jarvis_sprites".to_string());

    let accent = color(0x22e1ff);
    let light = color(0xb8f7ff);
    let magenta = color(0xff2e88);
    let track = color(0x1b2740);

    // ── Лист глифов ────────────────────────────────────────────────────
    let cell = 72usize;
    let cols = 7usize;
    let rows = 2usize;
    let sheet_w = cell * cols;
    let sheet_h = cell * rows;
    let mut sheet = vec![0u8; sheet_w * sheet_h * 4];
    for (index, id) in IconId::ALL.iter().enumerate() {
        let pixels = bake_to_rgba(&Spec::icon(*id, accent), cell as u32, cell as u32)
            .unwrap_or_else(|e| panic!("глиф {}: {e}", id.name()));
        let x = (index % cols) * cell;
        let y = (index / cols) * cell;
        blit(&mut sheet, sheet_w, x, y, &pixels, cell, cell);
        println!("  глиф {} готов", id.name());
    }
    save(&format!("{prefix}_icons.png"), sheet_w, sheet_h, &sheet);

    // ── Те же глифы в реальном размере ────────────────────────────────
    // 18 логических пикселей при dpr 2 — так глифы видны в панели вкладок.
    let small = 36usize;
    let pad = 10usize;
    let small_cell = small + pad * 2;
    let small_w = small_cell * cols;
    let small_h = small_cell * rows;
    let mut small_sheet = vec![0u8; small_w * small_h * 4];
    for (index, id) in IconId::ALL.iter().enumerate() {
        let pixels = bake_to_rgba(&Spec::icon(*id, accent), small as u32, small as u32)
            .unwrap_or_else(|e| panic!("глиф {}: {e}", id.name()));
        let x = (index % cols) * small_cell + pad;
        let y = (index / cols) * small_cell + pad;
        blit(&mut small_sheet, small_w, x, y, &pixels, small, small);
    }
    save(
        &format!("{prefix}_icons_small.png"),
        small_w,
        small_h,
        &small_sheet,
    );

    // ── Кольцо прогресса ───────────────────────────────────────────────
    let ring = bake_to_rgba(&Spec::ring(72, light, accent, track), 160, 160)
        .unwrap_or_else(|e| panic!("кольцо: {e}"));
    let mut frame = vec![0u8; 160 * 160 * 4];
    blit(&mut frame, 160, 0, 0, &ring, 160, 160);
    save(&format!("{prefix}_ring.png"), 160, 160, &frame);

    // ── Ореол ──────────────────────────────────────────────────────────
    let glow = bake_to_rgba(&Spec::glow(magenta), 256, 256)
        .unwrap_or_else(|e| panic!("ореол: {e}"));
    let mut halo = vec![0u8; 256 * 256 * 4];
    blit(&mut halo, 256, 0, 0, &glow, 256, 256);
    save(&format!("{prefix}_glow.png"), 256, 256, &halo);

    // ── Небо сцен ──────────────────────────────────────────────────────
    for scene in Scene::ALL {
        let width = 480usize;
        let height = 270usize;
        let sky = bake_to_rgba(&Spec::sky(scene), width as u32, height as u32)
            .unwrap_or_else(|e| panic!("небо {}: {e}", scene.name()));
        let mut frame = vec![0u8; width * height * 4];
        blit(&mut frame, width, 0, 0, &sky, width, height);
        save(&format!("{prefix}_sky_{}.png", scene.name()), width, height, &frame);
    }

    // ── Дек ────────────────────────────────────────────────────────────
    let deck = bake_to_rgba(&Spec::deck(), 480, 120).unwrap_or_else(|e| panic!("дек: {e}"));
    let mut strip = vec![0u8; 480 * 120 * 4];
    blit(&mut strip, 480, 0, 0, &deck, 480, 120);
    save(&format!("{prefix}_deck.png"), 480, 120, &strip);
}

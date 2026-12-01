//! 3D-реактор: софтверный PBR-рендер GLB в два кадра (покой / свечение).
//!
//! Гарантия отсутствия обрезки: подгонка камеры делается в ДВА прохода по
//! фактическим экранным координатам вершин, поэтому вся модель всегда лежит
//! внутри кадра с полями — независимо от трансформов узлов и пропорций.

use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::{App, AppContext as _, ImageSource, RenderImage, Window};
use image::{Frame as ImageFrame, ImageBuffer, Rgba};
use rayon::prelude::*;
use serde_json::Value;

pub const FRAME_W: usize = 960;
pub const FRAME_H: usize = 786;

const SSAA: usize = 2;
const SUPER_W: usize = FRAME_W * SSAA;
const SUPER_H: usize = FRAME_H * SSAA;
/// Поля кадра: модель никогда не касается краёв. Поля широкие — нижняя
/// грань корпуса должна «дышать», иначе реактор читается срезанным.
const MARGIN: f32 = 0.10;
const PI: f32 = std::f32::consts::PI;

// ===========================================================================
// Состояние запекания
// ===========================================================================

enum Bake {
    /// Запекание идёт: прогресс в процентах и подпись текущего этапа.
    Loading {
        progress: u8,
        label: String,
    },
    Ready {
        frames: Vec<Arc<RenderImage>>,
    },
    Missing,
    Failed(String),
}

fn state() -> &'static Mutex<Bake> {
    static STATE: OnceLock<Mutex<Bake>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(Bake::Loading {
            progress: 0,
            label: "Инициализация реактора…".into(),
        })
    })
}

/// Отчёт о ходе запекания: идёт из фонового потока, поэтому состояние
/// обновляется под мьютексом, а интерфейс забирает снимок по тику.
fn report_progress(progress: u8, label: &str) {
    let mut guard = state().lock().expect("bake state");
    if let Bake::Loading {
        progress: slot,
        label: text,
    } = &mut *guard
    {
        *slot = progress;
        *text = label.to_string();
    }
}

pub fn start(cx: &mut App) {
    {
        let guard = state().lock().expect("bake state");
        if !matches!(*guard, Bake::Loading { .. }) {
            return;
        }
    }
    cx.spawn(async move |cx| {
        let outcome = cx
            .background_spawn(async move { bake(&report_progress) })
            .await;
        let next = match outcome {
            Ok(frames) if frames.is_empty() => Bake::Failed("нет кадров".into()),
            Ok(frames) => Bake::Ready { frames },
            Err(message) if message == "missing" => Bake::Missing,
            Err(message) => Bake::Failed(message),
        };
        {
            let mut guard = state().lock().expect("bake state");
            if matches!(*guard, Bake::Loading { .. }) {
                *guard = next;
            }
        }
        cx.refresh();
    })
    .detach();
}

pub fn is_ready() -> bool {
    matches!(*state().lock().expect("bake state"), Bake::Ready { .. })
}

/// Запекание завершилось — успешно или нет: крутить кольцо больше не нужно.
pub fn is_finished() -> bool {
    matches!(
        &*state().lock().expect("bake state"),
        Bake::Ready { .. } | Bake::Missing | Bake::Failed(_)
    )
}

/// Реальный прогресс запекания в процентах.
pub fn progress() -> u8 {
    match &*state().lock().expect("bake state") {
        Bake::Loading { progress, .. } => *progress,
        _ => 100,
    }
}

pub fn state_label() -> Option<String> {
    match &*state().lock().expect("bake state") {
        Bake::Loading { label, .. } => Some(label.clone()),
        Bake::Missing => Some("Жду модель: assets/models/reactor.glb".into()),
        Bake::Failed(message) => Some(format!("Модель не разобрана: {message}")),
        Bake::Ready { .. } => None,
    }
}

pub fn source(lit: bool) -> ImageSource {
    ImageSource::Custom(Arc::new(move |_window: &mut Window, _app: &mut App| {
        let guard = state().lock().ok()?;
        match &*guard {
            Bake::Ready { frames } => {
                let idx = if lit && frames.len() > 1 { 1 } else { 0 };
                frames.get(idx).cloned().map(Ok)
            }
            _ => None,
        }
    }))
}

// ===========================================================================
// Текстура: мипы + трилинейная фильтрация + sRGB-LUT
// ===========================================================================

fn srgb_to_linear(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn srgb_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)))
}

struct Texture {
    levels: Vec<ImageBuffer<Rgba<u8>, Vec<u8>>>,
}

impl Texture {
    fn from_image(img: ImageBuffer<Rgba<u8>, Vec<u8>>) -> Self {
        let mut levels = vec![img];
        loop {
            let prev = levels.last().unwrap();
            let (w, h) = prev.dimensions();
            if w <= 1 && h <= 1 {
                break;
            }
            let nw = (w / 2).max(1);
            let nh = (h / 2).max(1);
            let mut next = ImageBuffer::new(nw, nh);
            for y in 0..nh {
                for x in 0..nw {
                    let mut acc = [0u32; 4];
                    for dy in 0..2u32 {
                        for dx in 0..2u32 {
                            let p =
                                prev.get_pixel((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                            for c in 0..4 {
                                acc[c] += p[c] as u32;
                            }
                        }
                    }
                    let mut out = [0u8; 4];
                    for c in 0..4 {
                        out[c] = ((acc[c] + 2) / 4) as u8;
                    }
                    next.put_pixel(x, y, Rgba(out));
                }
            }
            levels.push(next);
        }
        Self { levels }
    }

    fn base_dims(&self) -> (u32, u32) {
        self.levels[0].dimensions()
    }

    fn level_bilinear(&self, lvl: usize, u: f32, v: f32, srgb: bool) -> [f32; 4] {
        let tex = &self.levels[lvl.min(self.levels.len() - 1)];
        let (w, h) = tex.dimensions();
        if w == 0 || h == 0 {
            return [1.0; 4];
        }
        let u = u - u.floor();
        let v = v - v.floor();
        let fx = u * w as f32 - 0.5;
        let fy = v * h as f32 - 0.5;
        let x0 = fx.floor() as i32;
        let y0 = fy.floor() as i32;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let lut = srgb_lut();
        let tap = |x: i32, y: i32| -> [f32; 4] {
            let p = tex.get_pixel(x.rem_euclid(w as i32) as u32, y.rem_euclid(h as i32) as u32);
            if srgb {
                [
                    lut[p[0] as usize],
                    lut[p[1] as usize],
                    lut[p[2] as usize],
                    p[3] as f32 / 255.0,
                ]
            } else {
                [
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                    p[3] as f32 / 255.0,
                ]
            }
        };
        let s00 = tap(x0, y0);
        let s10 = tap(x0 + 1, y0);
        let s01 = tap(x0, y0 + 1);
        let s11 = tap(x0 + 1, y0 + 1);
        let mut out = [0.0f32; 4];
        for c in 0..4 {
            let a = s00[c] * (1.0 - tx) + s10[c] * tx;
            let b = s01[c] * (1.0 - tx) + s11[c] * tx;
            out[c] = a * (1.0 - ty) + b * ty;
        }
        out
    }

    fn sample(&self, u: f32, v: f32, lod: f32, srgb: bool) -> [f32; 4] {
        if self.levels.is_empty() {
            return [1.0; 4];
        }
        let last = self.levels.len() - 1;
        let lod = lod.clamp(0.0, last as f32);
        let l0 = lod.floor() as usize;
        let l1 = (l0 + 1).min(last);
        let f = lod - l0 as f32;
        let a = self.level_bilinear(l0, u, v, srgb);
        if f < 1e-3 || l0 == l1 {
            return a;
        }
        let b = self.level_bilinear(l1, u, v, srgb);
        let mut out = [0.0f32; 4];
        for c in 0..4 {
            out[c] = a[c] * (1.0 - f) + b[c] * f;
        }
        out
    }
}

fn sample_color(tex: &Texture, u: f32, v: f32, lod: f32) -> [f32; 4] {
    tex.sample(u, v, lod, true)
}
fn sample_data(tex: &Texture, u: f32, v: f32, lod: f32) -> [f32; 4] {
    tex.sample(u, v, lod, false)
}

// ===========================================================================
// Материал и модель
// ===========================================================================

#[derive(Clone, Copy)]
struct TexRef {
    slot: usize,
    scale: [f32; 2],
    rotation: f32,
    offset: [f32; 2],
}

impl Default for TexRef {
    fn default() -> Self {
        Self {
            slot: 0,
            scale: [1.0, 1.0],
            rotation: 0.0,
            offset: [0.0, 0.0],
        }
    }
}

impl TexRef {
    fn apply(&self, uv: [f32; 2]) -> [f32; 2] {
        let u = uv[0] * self.scale[0];
        let v = uv[1] * self.scale[1];
        let (s, c) = self.rotation.sin_cos();
        [
            u * c - v * s + self.offset[0],
            v * c + u * s + self.offset[1],
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlphaMode {
    Opaque,
    Mask,
    Blend,
}

#[derive(Clone, Copy)]
struct Material {
    base_color: [f32; 3],
    base_color_tex: Option<TexRef>,
    mr_tex: Option<TexRef>,
    normal_tex: Option<TexRef>,
    occlusion_tex: Option<TexRef>,
    emissive: [f32; 3],
    emissive_tex: Option<TexRef>,
    metallic: f32,
    roughness: f32,
    normal_scale: f32,
    alpha_mode: AlphaMode,
    alpha_cutoff: f32,
    double_sided: bool,
    unlit: bool,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            base_color: [1.0, 1.0, 1.0],
            base_color_tex: None,
            mr_tex: None,
            normal_tex: None,
            occlusion_tex: None,
            emissive: [0.0; 3],
            emissive_tex: None,
            metallic: 1.0,
            roughness: 1.0,
            normal_scale: 1.0,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            unlit: false,
        }
    }
}

struct Model {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    idx: Vec<u32>,
    uv: Vec<[f32; 2]>,
    tri_mat: Vec<usize>,
    tex: Vec<Option<Texture>>,
    mats: Vec<Material>,
}

type Mat4 = [f32; 16];

fn mat_identity() -> Mat4 {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            let mut sum = 0.0;
            for k in 0..4 {
                sum += a[k * 4 + r] * b[c * 4 + k];
            }
            out[c * 4 + r] = sum;
        }
    }
    out
}

fn mat_apply(m: &Mat4, v: [f32; 3]) -> [f32; 3] {
    let w = m[3] * v[0] + m[7] * v[1] + m[11] * v[2] + m[15];
    let mut out = [
        m[0] * v[0] + m[4] * v[1] + m[8] * v[2] + m[12],
        m[1] * v[0] + m[5] * v[1] + m[9] * v[2] + m[13],
        m[2] * v[0] + m[6] * v[1] + m[10] * v[2] + m[14],
    ];
    if w != 0.0 && w != 1.0 {
        for x in &mut out {
            *x /= w;
        }
    }
    out
}

/// Кофакторная матрица: нормали корректны при non-uniform scale.
fn normal_matrix(m: &Mat4) -> [f32; 9] {
    let a = [m[0], m[4], m[8], m[1], m[5], m[9], m[2], m[6], m[10]];
    [
        a[4] * a[8] - a[5] * a[7],
        a[5] * a[6] - a[3] * a[8],
        a[3] * a[7] - a[4] * a[6],
        a[7] * a[2] - a[1] * a[8],
        a[0] * a[8] - a[2] * a[6],
        a[1] * a[6] - a[0] * a[7],
        a[1] * a[5] - a[2] * a[4],
        a[2] * a[3] - a[0] * a[5],
        a[0] * a[4] - a[1] * a[3],
    ]
}

fn nrm_apply(c: &[f32; 9], v: [f32; 3]) -> [f32; 3] {
    norm([
        c[0] * v[0] + c[1] * v[1] + c[2] * v[2],
        c[3] * v[0] + c[4] * v[1] + c[5] * v[2],
        c[6] * v[0] + c[7] * v[1] + c[8] * v[2],
    ])
}

fn mat_trs(node: &Value) -> Mat4 {
    if let Some(m) = node.get("matrix").and_then(Value::as_array) {
        if m.len() == 16 {
            let mut out = [0.0f32; 16];
            for (i, v) in m.iter().enumerate() {
                out[i] = v.as_f64().unwrap_or(0.0) as f32;
            }
            return out;
        }
    }
    let vec3 = |key: &str, def: [f32; 3]| -> [f32; 3] {
        node.get(key)
            .and_then(Value::as_array)
            .filter(|a| a.len() == 3)
            .map(|a| {
                [
                    a[0].as_f64().unwrap_or(def[0] as f64) as f32,
                    a[1].as_f64().unwrap_or(def[1] as f64) as f32,
                    a[2].as_f64().unwrap_or(def[2] as f64) as f32,
                ]
            })
            .unwrap_or(def)
    };
    let t = vec3("translation", [0.0; 3]);
    let s = vec3("scale", [1.0; 3]);
    let q = node
        .get("rotation")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 4)
        .map(|a| {
            [
                a[0].as_f64().unwrap_or(0.0) as f32,
                a[1].as_f64().unwrap_or(0.0) as f32,
                a[2].as_f64().unwrap_or(0.0) as f32,
                a[3].as_f64().unwrap_or(1.0) as f32,
            ]
        })
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let [x, y, z, w] = q;
    let r = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
    ];
    let mut m = mat_identity();
    for c in 0..3 {
        for row in 0..3 {
            m[c * 4 + row] = r[c * 3 + row] * s[c];
        }
    }
    m[12] = t[0];
    m[13] = t[1];
    m[14] = t[2];
    m
}

// ---------- Аксессоры ----------

fn read_vec3(accs: &[Value], views: &[Value], bin: &[u8], index: usize) -> Option<Vec<[f32; 3]>> {
    let acc = accs.get(index)?;
    if acc.get("componentType").and_then(Value::as_u64) != Some(5126)
        || acc.get("type").and_then(Value::as_str) != Some("VEC3")
    {
        return None;
    }
    let count = acc.get("count").and_then(Value::as_u64)? as usize;
    if count == 0 {
        return None;
    }
    let v = views.get(acc.get("bufferView").and_then(Value::as_u64)? as usize)?;
    if v.get("buffer").and_then(Value::as_u64) != Some(0) {
        return None;
    }
    let base = v.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
        + acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let stride = v
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|s| s as usize)
        .unwrap_or(12);
    if stride < 12 || base + stride * (count - 1) + 12 > bin.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let at = base + i * stride;
        let mut p = [0.0f32; 3];
        for (k, x) in p.iter_mut().enumerate() {
            *x = f32::from_le_bytes(bin[at + k * 4..at + k * 4 + 4].try_into().ok()?);
        }
        out.push(p);
    }
    Some(out)
}

fn read_vec2(accs: &[Value], views: &[Value], bin: &[u8], index: usize) -> Option<Vec<[f32; 2]>> {
    let acc = accs.get(index)?;
    if acc.get("componentType").and_then(Value::as_u64) != Some(5126)
        || acc.get("type").and_then(Value::as_str) != Some("VEC2")
    {
        return None;
    }
    let count = acc.get("count").and_then(Value::as_u64)? as usize;
    if count == 0 {
        return None;
    }
    let v = views.get(acc.get("bufferView").and_then(Value::as_u64)? as usize)?;
    if v.get("buffer").and_then(Value::as_u64) != Some(0) {
        return None;
    }
    let base = v.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
        + acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let stride = v
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|s| s as usize)
        .unwrap_or(8);
    if stride < 8 || base + stride * (count - 1) + 8 > bin.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let at = base + i * stride;
        let mut p = [0.0f32; 2];
        for (k, x) in p.iter_mut().enumerate() {
            *x = f32::from_le_bytes(bin[at + k * 4..at + k * 4 + 4].try_into().ok()?);
        }
        out.push(p);
    }
    Some(out)
}

fn read_indices(accs: &[Value], views: &[Value], bin: &[u8], index: usize) -> Option<Vec<u32>> {
    let acc = accs.get(index)?;
    let count = acc.get("count").and_then(Value::as_u64)? as usize;
    let v = views.get(acc.get("bufferView").and_then(Value::as_u64)? as usize)?;
    if v.get("buffer").and_then(Value::as_u64) != Some(0) {
        return None;
    }
    let base = v.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
        + acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let (size, def_stride) = match acc.get("componentType").and_then(Value::as_u64)? {
        5121 => (1usize, 1usize),
        5123 => (2, 2),
        5125 => (4, 4),
        _ => return None,
    };
    let stride = v
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|s| s as usize)
        .unwrap_or(def_stride);
    if stride < size || base + stride * (count - 1) + size > bin.len() {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let at = base + i * stride;
        let v = match size {
            1 => bin[at] as u32,
            2 => u16::from_le_bytes(bin[at..at + 2].try_into().ok()?) as u32,
            _ => u32::from_le_bytes(bin[at..at + 4].try_into().ok()?),
        };
        out.push(v);
    }
    Some(out)
}

fn decode_textures(json: &Value, views: &[Value], bin: &[u8]) -> Vec<Option<Texture>> {
    let Some(images) = json.get("images").and_then(Value::as_array) else {
        return Vec::new();
    };
    images
        .iter()
        .enumerate()
        .map(|(k, image)| {
            let v = image
                .get("bufferView")
                .and_then(Value::as_u64)
                .and_then(|i| views.get(i as usize))?;
            if v.get("buffer").and_then(Value::as_u64) != Some(0) {
                return None;
            }
            let base = v.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let len = v.get("byteLength").and_then(Value::as_u64).unwrap_or(0) as usize;
            if len == 0 || base + len > bin.len() {
                return None;
            }
            match image::load_from_memory(&bin[base..base + len]) {
                Ok(decoded) => Some(Texture::from_image(decoded.to_rgba8())),
                Err(e) => {
                    eprintln!("🧊 Реактор: изображение {k} не декодировано: {e}");
                    None
                }
            }
        })
        .collect()
}

fn tex_ref(info: &Value, textures: &[Value]) -> Option<TexRef> {
    let index = info.get("index").and_then(Value::as_u64)?;
    let texture = textures.get(index as usize)?;
    let slot = texture.get("source").and_then(Value::as_u64)? as usize;
    let t = info
        .get("extensions")
        .and_then(|e| e.get("KHR_texture_transform"));
    let f2 = |key: &str, def: [f32; 2]| -> [f32; 2] {
        t.and_then(|t| t.get(key))
            .and_then(Value::as_array)
            .filter(|a| a.len() >= 2)
            .map(|a| {
                [
                    a[0].as_f64().unwrap_or(def[0] as f64) as f32,
                    a[1].as_f64().unwrap_or(def[1] as f64) as f32,
                ]
            })
            .unwrap_or(def)
    };
    Some(TexRef {
        slot,
        scale: f2("scale", [1.0, 1.0]),
        rotation: t
            .and_then(|t| t.get("rotation"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
        offset: f2("offset", [0.0, 0.0]),
    })
}

fn parse_material(m: &Value, textures: &[Value]) -> Material {
    let pbr = m.get("pbrMetallicRoughness");
    let vec3 = |v: Option<&Value>, def: [f32; 3]| -> [f32; 3] {
        v.and_then(Value::as_array)
            .filter(|a| a.len() >= 3)
            .map(|a| {
                [
                    a[0].as_f64().unwrap_or(def[0] as f64) as f32,
                    a[1].as_f64().unwrap_or(def[1] as f64) as f32,
                    a[2].as_f64().unwrap_or(def[2] as f64) as f32,
                ]
            })
            .unwrap_or(def)
    };
    let f1 =
        |v: Option<&Value>, def: f32| v.and_then(Value::as_f64).map(|x| x as f32).unwrap_or(def);
    let mut emissive = vec3(m.get("emissiveFactor"), [0.0, 0.0, 0.0]);
    let strength = m
        .get("extensions")
        .and_then(|e| e.get("KHR_materials_emissive_strength"))
        .and_then(|e| e.get("emissiveStrength"))
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(1.0);
    for x in &mut emissive {
        *x *= strength;
    }
    let alpha_mode = match m.get("alphaMode").and_then(Value::as_str) {
        Some("MASK") => AlphaMode::Mask,
        Some("BLEND") => AlphaMode::Blend,
        _ => AlphaMode::Opaque,
    };
    Material {
        base_color: vec3(pbr.and_then(|p| p.get("baseColorFactor")), [1.0, 1.0, 1.0]),
        base_color_tex: pbr
            .and_then(|p| p.get("baseColorTexture"))
            .and_then(|t| tex_ref(t, textures)),
        mr_tex: pbr
            .and_then(|p| p.get("metallicRoughnessTexture"))
            .and_then(|t| tex_ref(t, textures)),
        normal_tex: m.get("normalTexture").and_then(|t| tex_ref(t, textures)),
        occlusion_tex: m.get("occlusionTexture").and_then(|t| tex_ref(t, textures)),
        emissive,
        emissive_tex: m.get("emissiveTexture").and_then(|t| tex_ref(t, textures)),
        metallic: f1(pbr.and_then(|p| p.get("metallicFactor")), 1.0),
        roughness: f1(pbr.and_then(|p| p.get("roughnessFactor")), 1.0),
        normal_scale: m
            .get("normalTexture")
            .and_then(|t| t.get("scale"))
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .unwrap_or(1.0),
        alpha_mode,
        alpha_cutoff: f1(m.get("alphaCutoff"), 0.5),
        double_sided: m
            .get("doubleSided")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        unlit: m
            .get("extensions")
            .and_then(|e| e.get("KHR_materials_unlit"))
            .is_some(),
    }
}

// ===========================================================================
// Разбор GLB
// ===========================================================================

fn parse_glb(bytes: &[u8]) -> Result<Model, String> {
    if bytes.len() < 20 {
        return Err("файл слишком мал".into());
    }
    if u32::from_le_bytes(bytes[0..4].try_into().unwrap()) != 0x4654_6C67 {
        return Err("это не glTF-binary".into());
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if version != 2 {
        return Err(format!("версия glTF {version}, нужна 2"));
    }
    let mut at = 12usize;
    let mut json: Option<Value> = None;
    let mut bin: Option<&[u8]> = None;
    while at + 8 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap());
        let start = at + 8;
        let end = (start + len).min(bytes.len());
        match kind {
            0x4E4F_534A => {
                json = Some(serde_json::from_slice(&bytes[start..end]).map_err(|e| e.to_string())?)
            }
            0x004E_4942 => bin = Some(&bytes[start..end]),
            _ => {}
        }
        at = start + len;
    }
    let json = json.ok_or("нет JSON-чанка")?;
    let bin = bin.ok_or("нет бинарного чанка")?;

    let accessors: Vec<Value> = json
        .get("accessors")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let views: Vec<Value> = json
        .get("bufferViews")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let meshes = json
        .get("meshes")
        .and_then(Value::as_array)
        .ok_or("нет meshes")?;
    let nodes: Vec<Value> = json
        .get("nodes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let materials_json: Vec<Value> = json
        .get("materials")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let textures: Vec<Value> = json
        .get("textures")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let decoded = decode_textures(&json, &views, bin);
    let mats: Vec<Material> = materials_json
        .iter()
        .map(|m| parse_material(m, &textures))
        .collect();
    let scene = json.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let roots: Vec<Value> = json
        .get("scenes")
        .and_then(Value::as_array)
        .and_then(|s| s.get(scene))
        .and_then(|s| s.get("nodes"))
        .and_then(Value::as_array)
        .cloned()
        .ok_or("нет сцены")?;

    let mut model = Model {
        pos: Vec::new(),
        nrm: Vec::new(),
        idx: Vec::new(),
        uv: Vec::new(),
        tri_mat: Vec::new(),
        tex: decoded,
        mats: Vec::new(),
    };

    #[allow(clippy::too_many_arguments)]
    fn walk(
        node: &Value,
        parent: &Mat4,
        meshes: &[Value],
        nodes: &[Value],
        accessors: &[Value],
        views: &[Value],
        bin: &[u8],
        mats: &[Material],
        out: &mut Model,
    ) {
        let world = mat_mul(parent, &mat_trs(node));
        let nm = normal_matrix(&world);
        if let Some(mi) = node.get("mesh").and_then(Value::as_u64) {
            if let Some(mesh) = meshes.get(mi as usize) {
                if let Some(prims) = mesh.get("primitives").and_then(Value::as_array) {
                    for prim in prims {
                        let attrs = prim.get("attributes");
                        let Some(pi) = attrs
                            .and_then(|a| a.get("POSITION"))
                            .and_then(Value::as_u64)
                        else {
                            continue;
                        };
                        let Some(prim_pos) = read_vec3(accessors, views, bin, pi as usize) else {
                            continue;
                        };
                        let prim_nrm = attrs
                            .and_then(|a| a.get("NORMAL"))
                            .and_then(Value::as_u64)
                            .and_then(|v| read_vec3(accessors, views, bin, v as usize));
                        let prim_idx = prim
                            .get("indices")
                            .and_then(Value::as_u64)
                            .and_then(|v| read_indices(accessors, views, bin, v as usize))
                            .unwrap_or_else(|| (0..prim_pos.len() as u32).collect());
                        let prim_uv = attrs
                            .and_then(|a| a.get("TEXCOORD_0"))
                            .and_then(Value::as_u64)
                            .and_then(|v| read_vec2(accessors, views, bin, v as usize));
                        let mat_index = prim
                            .get("material")
                            .and_then(Value::as_u64)
                            .map(|v| v as usize)
                            .unwrap_or(usize::MAX);
                        let base = out.pos.len() as u32;
                        for v in &prim_pos {
                            out.pos.push(mat_apply(&world, *v));
                        }
                        match &prim_uv {
                            Some(uvs) if uvs.len() == prim_pos.len() => {
                                out.uv.extend(uvs.iter().copied())
                            }
                            _ => out.uv.extend((0..prim_pos.len()).map(|_| [0.0, 0.0])),
                        }
                        match &prim_nrm {
                            Some(n) if n.len() == prim_pos.len() => {
                                for value in n {
                                    out.nrm.push(nrm_apply(&nm, *value));
                                }
                            }
                            _ => out.nrm.extend((0..prim_pos.len()).map(|_| [0.0; 3])),
                        }
                        for tri in prim_idx.chunks_exact(3) {
                            let (a, b, c) = (tri[0], tri[1], tri[2]);
                            if (a as usize) < prim_pos.len()
                                && (b as usize) < prim_pos.len()
                                && (c as usize) < prim_pos.len()
                            {
                                out.idx.push(base + a);
                                out.idx.push(base + b);
                                out.idx.push(base + c);
                                out.tri_mat.push(mat_index);
                            }
                        }
                    }
                }
            }
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                if let Some(cn) = nodes.get(child.as_u64().unwrap_or(u64::MAX) as usize) {
                    walk(cn, &world, meshes, nodes, accessors, views, bin, mats, out);
                }
            }
        }
    }

    let root = mat_identity();
    for rn in &roots {
        if let Some(node) = nodes.get(rn.as_u64().unwrap_or(u64::MAX) as usize) {
            walk(
                node, &root, meshes, &nodes, &accessors, &views, bin, &mats, &mut model,
            );
        }
    }
    model.mats = mats;
    if model.idx.is_empty() {
        return Err("в модели нет треугольников".into());
    }

    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for v in &model.pos {
        for k in 0..3 {
            min[k] = min[k].min(v[k]);
            max[k] = max[k].max(v[k]);
        }
    }
    let center = [
        (min[0] + max[0]) * 0.5,
        (min[1] + max[1]) * 0.5,
        (min[2] + max[2]) * 0.5,
    ];
    let mut radius = 0.0f32;
    for v in &model.pos {
        let d = [v[0] - center[0], v[1] - center[1], v[2] - center[2]];
        radius = radius.max((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
    }
    if radius < 1e-6 {
        return Err("модель вырождена".into());
    }
    for v in &mut model.pos {
        *v = [
            (v[0] - center[0]) / radius,
            (v[1] - center[1]) / radius,
            (v[2] - center[2]) / radius,
        ];
    }
    Ok(model)
}

// ===========================================================================
// Камера: ДВУХПРОХОДНАЯ подгонка по фактическим экранным координатам
// ===========================================================================

struct Cam {
    eye: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    forward: [f32; 3],
    focal: f32,
    proj_cx: f32,
    proj_cy: f32,
}

fn norm(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-9 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 0.0, 0.0]
    }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

const TILT: f32 = -0.05;

fn setup_camera(model: &Model, angle: f32) -> (Cam, Vec<[f32; 3]>) {
    let eye = [0.0f32, 0.16, 2.65];
    let target = [0.0f32, 0.0, 0.0];
    let up_w = [0.0f32, 1.0, 0.0];
    let forward = norm([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]]);
    let right = norm(cross(forward, up_w));
    let up = cross(right, forward);

    let (sa, ca) = angle.sin_cos();
    let (st, ct) = TILT.sin_cos();
    let rot = |v: [f32; 3]| -> [f32; 3] {
        let y = ct * v[1] - st * v[2];
        let z = st * v[1] + ct * v[2];
        [ca * v[0] + sa * z, y, -sa * v[0] + ca * z]
    };
    let count = model.pos.len();
    let mut view_pos = vec![[0.0f32; 3]; count];
    for i in 0..count {
        view_pos[i] = rot(model.pos[i]);
    }

    // Проход 1: нормализованные проекции (focal = 1, центр = 0).
    let mut min_nx = f32::MAX;
    let mut max_nx = f32::MIN;
    let mut min_ny = f32::MAX;
    let mut max_ny = f32::MIN;
    for p in &view_pos {
        let rel = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
        let zv = dot(rel, forward);
        if zv < 0.1 {
            continue;
        }
        let nx = dot(rel, right) / zv;
        let ny = dot(rel, up) / zv;
        min_nx = min_nx.min(nx);
        max_nx = max_nx.max(nx);
        min_ny = min_ny.min(ny);
        max_ny = max_ny.max(ny);
    }
    let span_nx = (max_nx - min_nx).max(1e-4);
    let span_ny = (max_ny - min_ny).max(1e-4);
    let mw = SUPER_W as f32 * (1.0 - 2.0 * MARGIN);
    let mh = SUPER_H as f32 * (1.0 - 2.0 * MARGIN);
    let focal = (mw / span_nx).min(mh / span_ny);
    let mid_nx = (min_nx + max_nx) * 0.5;
    let mid_ny = (min_ny + max_ny) * 0.5;
    let proj_cx = SUPER_W as f32 * 0.5 - mid_nx * focal;
    let proj_cy = SUPER_H as f32 * 0.5 + mid_ny * focal;

    (
        Cam {
            eye,
            right,
            up,
            forward,
            focal,
            proj_cx,
            proj_cy,
        },
        view_pos,
    )
}

// ===========================================================================
// Растеризация
// ===========================================================================

struct Vertex {
    screen: [f32; 2],
    inv_depth: f32,
    normal: [f32; 3],
    uv: [f32; 2],
    view_pos: [f32; 3],
}

struct TriData {
    idx: [u32; 3],
    mat: usize,
    bbox: (usize, usize, usize, usize),
    tangent: [f32; 3],
    bitangent_sign: f32,
    has_tangent: bool,
    n_geo: [f32; 3],
    front_facing: bool,
    lod: f32,
}

struct Prepared<'a> {
    verts: &'a [Vertex],
    model: &'a Model,
    cam: &'a Cam,
}

/// Студийный IBL: тёмная база + два софтбокса, размытие шероховатостью.
fn env_color(n: [f32; 3], rough: f32) -> [f32; 3] {
    let up = (0.5 + 0.5 * n[1]).clamp(0.0, 1.0);
    // Отражение от пола: снизу подсвечиваем фосфорным. Без этого низ корпуса
    // уходит в чёрное и реактор выглядит срезанным по горизонтали.
    let down = (1.0 - up).clamp(0.0, 1.0);
    let base = [
        0.012 + 0.070 * up + 0.020 * down,
        0.026 + 0.095 * up + 0.060 * down,
        0.016 + 0.080 * up + 0.028 * down,
    ];
    let softbox = |d: [f32; 3], sharp: f32, gain: f32, col: [f32; 3]| -> [f32; 3] {
        let c = dot(n, d).max(0.0);
        let sh = sharp / (1.0 + rough * 6.0);
        let w = c.powf(sh) * gain * (1.0 - rough * 0.45);
        [col[0] * w, col[1] * w, col[2] * w]
    };
    let key_box = softbox(norm([-0.42, 0.68, 0.60]), 24.0, 1.5, [1.0, 0.97, 0.92]);
    let rim_box = softbox(norm([0.75, 0.15, 0.30]), 40.0, 0.85, [0.55, 1.0, 0.70]);
    [
        base[0] + key_box[0] + rim_box[0],
        base[1] + key_box[1] + rim_box[1],
        base[2] + key_box[2] + rim_box[2],
    ]
}

fn schlick_f0(f0: [f32; 3], vdh: f32) -> [f32; 3] {
    let f = (1.0 - vdh).max(0.0).powi(5);
    [
        f0[0] + (1.0 - f0[0]) * f,
        f0[1] + (1.0 - f0[1]) * f,
        f0[2] + (1.0 - f0[2]) * f,
    ]
}

fn ggx_dist(ndh: f32, rough: f32) -> f32 {
    let a = rough * rough;
    let a2 = a * a;
    let dd = ndh * ndh * (a2 - 1.0) + 1.0;
    a2 / (PI * dd * dd).max(1e-6)
}

fn smith_g1(ndl: f32, rough: f32) -> f32 {
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    ndl / (ndl * (1.0 - k) + k)
}

#[allow(clippy::too_many_arguments)]
fn shade_direct(
    n: [f32; 3],
    v: [f32; 3],
    light: [f32; 3],
    light_color: [f32; 3],
    intensity: f32,
    albedo: [f32; 3],
    metal: f32,
    rough: f32,
    f0: [f32; 3],
) -> [f32; 3] {
    let ndl = dot(n, light).max(0.0);
    if ndl <= 0.0 {
        return [0.0; 3];
    }
    let h = norm([light[0] + v[0], light[1] + v[1], light[2] + v[2]]);
    let ndv = dot(n, v).max(0.001);
    let ndh = dot(n, h).max(0.0);
    let vdh = dot(v, h).max(0.0);
    let d = ggx_dist(ndh, rough);
    let gl = smith_g1(ndl, rough);
    let gv = smith_g1(ndv, rough);
    let f = schlick_f0(f0, vdh);
    let diff = 1.0 - metal;
    let mut out = [0.0f32; 3];
    for k in 0..3 {
        let spec = d * gl * gv * f[k] / (4.0 * ndv * ndl).max(1e-4) * ndl;
        let diffuse = albedo[k] * diff / PI * ndl;
        out[k] = (spec + diffuse) * light_color[k] * intensity;
    }
    out
}

const BAYER: [[f32; 2]; 2] = [[0.0, 0.5], [0.75, 0.25]];

fn render_frame(model: &Model, angle: f32, glow: f32) -> Vec<u8> {
    let (cam, view_pos) = setup_camera(model, angle);
    let count = model.pos.len();

    let rot_n = {
        let (sa, ca) = angle.sin_cos();
        let (st, ct) = TILT.sin_cos();
        move |v: [f32; 3]| -> [f32; 3] {
            let y = ct * v[1] - st * v[2];
            let z = st * v[1] + ct * v[2];
            [ca * v[0] + sa * z, y, -sa * v[0] + ca * z]
        }
    };

    let mut verts: Vec<Vertex> = Vec::with_capacity(count);
    for i in 0..count {
        let p = view_pos[i];
        let rel = [p[0] - cam.eye[0], p[1] - cam.eye[1], p[2] - cam.eye[2]];
        let zv = dot(rel, cam.forward).max(0.1);
        let sx = cam.proj_cx + dot(rel, cam.right) / zv * cam.focal;
        let sy = cam.proj_cy - dot(rel, cam.up) / zv * cam.focal;
        let normal = if model.nrm.len() == count {
            rot_n(model.nrm[i])
        } else {
            [0.0; 3]
        };
        verts.push(Vertex {
            screen: [sx, sy],
            inv_depth: 1.0 / zv,
            normal,
            uv: model.uv[i],
            view_pos: p,
        });
    }

    let tri_count = model.idx.len() / 3;
    let mut tris: Vec<TriData> = Vec::with_capacity(tri_count);
    for t in 0..tri_count {
        let ia = model.idx[t * 3] as usize;
        let ib = model.idx[t * 3 + 1] as usize;
        let ic = model.idx[t * 3 + 2] as usize;
        let a = &verts[ia];
        let b = &verts[ib];
        let c = &verts[ic];
        let mat_idx = model.tri_mat[t];
        let mat = model.mats.get(mat_idx).copied().unwrap_or_default();

        let e1 = [
            b.view_pos[0] - a.view_pos[0],
            b.view_pos[1] - a.view_pos[1],
            b.view_pos[2] - a.view_pos[2],
        ];
        let e2 = [
            c.view_pos[0] - a.view_pos[0],
            c.view_pos[1] - a.view_pos[1],
            c.view_pos[2] - a.view_pos[2],
        ];
        let n_geo = norm(cross(e1, e2));
        let centroid = [
            (a.view_pos[0] + b.view_pos[0] + c.view_pos[0]) / 3.0,
            (a.view_pos[1] + b.view_pos[1] + c.view_pos[1]) / 3.0,
            (a.view_pos[2] + b.view_pos[2] + c.view_pos[2]) / 3.0,
        ];
        let to_eye = [
            cam.eye[0] - centroid[0],
            cam.eye[1] - centroid[1],
            cam.eye[2] - centroid[2],
        ];
        let facing = dot(n_geo, to_eye) > 0.0;
        if !mat.double_sided && !facing {
            continue;
        }
        let n_geo_final = if facing {
            n_geo
        } else {
            [-n_geo[0], -n_geo[1], -n_geo[2]]
        };

        // bbox clamp, а не skip: частично видимые треугольники рисуются.
        let x_min = (a.screen[0]
            .min(b.screen[0])
            .min(c.screen[0])
            .floor()
            .max(0.0) as usize)
            .min(SUPER_W - 1);
        let x_max = (a.screen[0]
            .max(b.screen[0])
            .max(c.screen[0])
            .ceil()
            .max(0.0) as usize)
            .min(SUPER_W - 1);
        let y_min = (a.screen[1]
            .min(b.screen[1])
            .min(c.screen[1])
            .floor()
            .max(0.0) as usize)
            .min(SUPER_H - 1);
        let y_max = (a.screen[1]
            .max(b.screen[1])
            .max(c.screen[1])
            .ceil()
            .max(0.0) as usize)
            .min(SUPER_H - 1);

        let px_area = ((b.screen[0] - a.screen[0]) * (c.screen[1] - a.screen[1])
            - (c.screen[0] - a.screen[0]) * (b.screen[1] - a.screen[1]))
            .abs()
            * 0.5;

        let mut tangent = [0.0f32; 3];
        let mut bitangent_sign = 1.0f32;
        let mut has_tangent = false;
        if let Some(uv_ref) = mat.normal_tex {
            let uva = uv_ref.apply(model.uv[ia]);
            let uvb = uv_ref.apply(model.uv[ib]);
            let uvc = uv_ref.apply(model.uv[ic]);
            let dp1 = [
                model.pos[ib][0] - model.pos[ia][0],
                model.pos[ib][1] - model.pos[ia][1],
                model.pos[ib][2] - model.pos[ia][2],
            ];
            let dp2 = [
                model.pos[ic][0] - model.pos[ia][0],
                model.pos[ic][1] - model.pos[ia][1],
                model.pos[ic][2] - model.pos[ia][2],
            ];
            let duv1 = [uvb[0] - uva[0], uvb[1] - uva[1]];
            let duv2 = [uvc[0] - uva[0], uvc[1] - uva[1]];
            let r = duv1[0] * duv2[1] - duv2[0] * duv1[1];
            if r.abs() > 1e-9 {
                let inv = 1.0 / r;
                let t_model = [
                    (dp1[0] * duv2[1] - dp2[0] * duv1[1]) * inv,
                    (dp1[1] * duv2[1] - dp2[1] * duv1[1]) * inv,
                    (dp1[2] * duv2[1] - dp2[2] * duv1[1]) * inv,
                ];
                let t_view = rot_n(t_model);
                let tl =
                    (t_view[0] * t_view[0] + t_view[1] * t_view[1] + t_view[2] * t_view[2]).sqrt();
                if tl > 1e-9 {
                    tangent = [t_view[0] / tl, t_view[1] / tl, t_view[2] / tl];
                    bitangent_sign = if r < 0.0 { -1.0 } else { 1.0 };
                    has_tangent = true;
                }
            }
        }

        let lod = {
            let base = mat
                .base_color_tex
                .and_then(|r| model.tex.get(r.slot))
                .and_then(|t| t.as_ref());
            match base {
                Some(tex) => {
                    let (tw, th) = tex.base_dims();
                    let uva = mat
                        .base_color_tex
                        .map(|r| r.apply(model.uv[ia]))
                        .unwrap_or(model.uv[ia]);
                    let uvb = mat
                        .base_color_tex
                        .map(|r| r.apply(model.uv[ib]))
                        .unwrap_or(model.uv[ib]);
                    let uvc = mat
                        .base_color_tex
                        .map(|r| r.apply(model.uv[ic]))
                        .unwrap_or(model.uv[ic]);
                    let duv1 = [uvb[0] - uva[0], uvb[1] - uva[1]];
                    let duv2 = [uvc[0] - uva[0], uvc[1] - uva[1]];
                    let uv_area = (duv1[0] * duv2[1] - duv1[1] * duv2[0]).abs();
                    let tpp = uv_area * (tw * th) as f32 / px_area.max(1e-4);
                    (0.5 * tpp.max(1.0).log2()).max(0.0)
                }
                None => 0.0,
            }
        };

        tris.push(TriData {
            idx: [ia as u32, ib as u32, ic as u32],
            mat: mat_idx,
            bbox: (x_min, y_min, x_max, y_max),
            tangent,
            bitangent_sign,
            has_tangent,
            n_geo: n_geo_final,
            front_facing: facing,
            lod,
        });
    }

    if tris.is_empty() {
        return vec![0u8; FRAME_W * FRAME_H * 4];
    }

    let mut row_tris: Vec<Vec<u32>> = vec![Vec::new(); SUPER_H];
    for (ti, tri) in tris.iter().enumerate() {
        for y in tri.bbox.1..=tri.bbox.3 {
            row_tris[y].push(ti as u32);
        }
    }

    let mut color = vec![0u8; SUPER_W * SUPER_H * 4];
    let mut depth = vec![f32::INFINITY; SUPER_W * SUPER_H];
    let prepared = Prepared {
        verts: &verts,
        model,
        cam: &cam,
    };
    color
        .par_chunks_mut(SUPER_W * 4)
        .zip(depth.par_chunks_mut(SUPER_W))
        .enumerate()
        .for_each(|(y, (row_color, row_depth))| {
            for &ti in &row_tris[y] {
                rasterize_tri_row(&prepared, &tris[ti as usize], y, row_color, row_depth, glow);
            }
        });

    if glow > 0.0 {
        bloom(&mut color, SUPER_W, SUPER_H, glow * 0.42);
    }
    post_process(&mut color, SUPER_W, SUPER_H);
    downsample(&color, SUPER_W, SUPER_H, FRAME_W, FRAME_H)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_tri_row(
    p: &Prepared,
    tri: &TriData,
    py: usize,
    row_color: &mut [u8],
    row_depth: &mut [f32],
    glow: f32,
) {
    let [ia, ib, ic] = tri.idx;
    let a = &p.verts[ia as usize];
    let b = &p.verts[ib as usize];
    let c = &p.verts[ic as usize];
    let (ax, ay) = (a.screen[0], a.screen[1]);
    let (bx, by) = (b.screen[0], b.screen[1]);
    let (cx, cy) = (c.screen[0], c.screen[1]);
    let area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
    if area.abs() < 1e-6 {
        return;
    }
    let inv_area = 1.0 / area;
    let mat = p.model.mats.get(tri.mat).copied().unwrap_or_default();

    let slot_tex = |r: Option<TexRef>| -> Option<&Texture> {
        r.and_then(|r| p.model.tex.get(r.slot))
            .and_then(|t| t.as_ref())
    };
    let base_tex = slot_tex(mat.base_color_tex);
    let mr_tex = slot_tex(mat.mr_tex);
    let normal_tex = slot_tex(mat.normal_tex);
    let occlusion_tex = slot_tex(mat.occlusion_tex);
    let emissive_tex = slot_tex(mat.emissive_tex);

    let x0 = tri.bbox.0;
    let x1 = tri.bbox.2;
    let fy = py as f32 + 0.5;
    for x in x0..=x1 {
        let fx = x as f32 + 0.5;
        let wa_s = ((cx - bx) * (fy - by) - (cy - by) * (fx - bx)) * inv_area;
        let wb_s = ((ax - cx) * (fy - cy) - (ay - cy) * (fx - cx)) * inv_area;
        let wc_s = 1.0 - wa_s - wb_s;
        if wa_s < 0.0 || wb_s < 0.0 || wc_s < 0.0 {
            continue;
        }
        let inv_sum = wa_s * a.inv_depth + wb_s * b.inv_depth + wc_s * c.inv_depth;
        if inv_sum <= 0.0 {
            continue;
        }
        let z = 1.0 / inv_sum;
        if z >= row_depth[x] {
            continue;
        }
        let wa = wa_s * a.inv_depth / inv_sum;
        let wb = wb_s * b.inv_depth / inv_sum;
        let wc = wc_s * c.inv_depth / inv_sum;
        let u_raw = wa * a.uv[0] + wb * b.uv[0] + wc * c.uv[0];
        let v_raw = wa * a.uv[1] + wb * b.uv[1] + wc * c.uv[1];

        let mut albedo = mat.base_color;
        let mut alpha = 1.0f32;
        if let (Some(tex), Some(r)) = (base_tex, mat.base_color_tex) {
            let uv = r.apply([u_raw, v_raw]);
            let s = sample_color(tex, uv[0], uv[1], tri.lod);
            alpha = s[3];
            albedo = [
                mat.base_color[0] * s[0],
                mat.base_color[1] * s[1],
                mat.base_color[2] * s[2],
            ];
        }
        match mat.alpha_mode {
            AlphaMode::Opaque => {}
            AlphaMode::Mask => {
                if alpha < mat.alpha_cutoff {
                    continue;
                }
            }
            AlphaMode::Blend => {
                if alpha <= BAYER[py % 2][x % 2] {
                    continue;
                }
            }
        }

        let mut rr = mat.roughness.clamp(0.04, 1.0);
        let mut mm = mat.metallic.clamp(0.0, 1.0);
        if let (Some(tex), Some(r)) = (mr_tex, mat.mr_tex) {
            let uv = r.apply([u_raw, v_raw]);
            let s = sample_data(tex, uv[0], uv[1], tri.lod);
            rr = (mat.roughness * s[1]).clamp(0.04, 1.0);
            mm = (mat.metallic * s[2]).clamp(0.0, 1.0);
        }
        // Микро-вариация шероховатости: металл «дышит».
        let noise = ((x as f32 * 127.1 + py as f32 * 311.7).sin() * 43758.5453)
            .fract()
            .abs();
        rr = (rr * (0.92 + 0.16 * noise)).clamp(0.04, 1.0);

        // F0 из итогового albedo и металличности — после текстур.
        let f0 = [
            0.04 + (albedo[0] - 0.04) * mm,
            0.04 + (albedo[1] - 0.04) * mm,
            0.04 + (albedo[2] - 0.04) * mm,
        ];

        let mut ao = 1.0f32;
        if let (Some(tex), Some(r)) = (occlusion_tex, mat.occlusion_tex) {
            let uv = r.apply([u_raw, v_raw]);
            ao = sample_data(tex, uv[0], uv[1], tri.lod)[0].clamp(0.0, 1.0);
        }

        let ni = [
            wa * a.normal[0] + wb * b.normal[0] + wc * c.normal[0],
            wa * a.normal[1] + wb * b.normal[1] + wc * c.normal[1],
            wa * a.normal[2] + wb * b.normal[2] + wc * c.normal[2],
        ];
        let nl = ni[0] * ni[0] + ni[1] * ni[1] + ni[2] * ni[2];
        let mut n = if nl > 1e-12 { norm(ni) } else { tri.n_geo };
        if !tri.front_facing {
            n = [-n[0], -n[1], -n[2]];
        }

        if let (Some(tex), Some(r), true) = (normal_tex, mat.normal_tex, tri.has_tangent) {
            let uv = r.apply([u_raw, v_raw]);
            let s = sample_data(tex, uv[0], uv[1], tri.lod);
            let (tx, ty, tz) = (s[0] * 2.0 - 1.0, s[1] * 2.0 - 1.0, s[2] * 2.0 - 1.0);
            let sc = mat.normal_scale;
            let bt = cross(n, tri.tangent);
            n = norm([
                tri.tangent[0] * tx * sc + bt[0] * ty * sc * tri.bitangent_sign + n[0] * tz,
                tri.tangent[1] * tx * sc + bt[1] * ty * sc * tri.bitangent_sign + n[1] * tz,
                tri.tangent[2] * tx * sc + bt[2] * ty * sc * tri.bitangent_sign + n[2] * tz,
            ]);
        }

        let nx = (fx - p.cam.proj_cx) / p.cam.focal;
        let ny = (p.cam.proj_cy - fy) / p.cam.focal;
        let ray = [
            p.cam.forward[0] + p.cam.right[0] * nx + p.cam.up[0] * ny,
            p.cam.forward[1] + p.cam.right[1] * nx + p.cam.up[1] * ny,
            p.cam.forward[2] + p.cam.right[2] * nx + p.cam.up[2] * ny,
        ];
        let rl = (ray[0] * ray[0] + ray[1] * ray[1] + ray[2] * ray[2]).sqrt();
        let vdir = [-ray[0] / rl, -ray[1] / rl, -ray[2] / rl];

        let mut lit = [0.0f32; 3];
        if mat.unlit {
            lit = albedo;
        } else {
            let key = shade_direct(
                n,
                vdir,
                norm([-0.42, 0.68, 0.60]),
                [1.0, 0.96, 0.90],
                1.75,
                albedo,
                mm,
                rr,
                f0,
            );
            let fill = shade_direct(
                n,
                vdir,
                norm([0.70, -0.12, 0.35]),
                [0.42, 0.58, 0.82],
                0.45,
                albedo,
                mm,
                rr,
                f0,
            );
            let rim = shade_direct(
                n,
                vdir,
                norm([0.15, 0.25, -0.95]),
                [0.60, 0.86, 1.0],
                0.95,
                albedo,
                mm,
                rr,
                f0,
            );
            let bounce = shade_direct(
                n,
                vdir,
                norm([0.0, -0.85, 0.35]),
                [0.30, 0.24, 0.34],
                0.45,
                albedo,
                mm,
                rr,
                f0,
            );
            // Подсветка снизу: усиливается к нижней четверти корпуса, чтобы
            // «срезанный» низ реактора читался целым, а не провалом в темноту.
            let frag_y = wa * a.view_pos[1] + wb * b.view_pos[1] + wc * c.view_pos[1];
            let low = ((0.06 - frag_y) / 0.28).clamp(0.0, 1.0);
            let under = shade_direct(
                n,
                vdir,
                norm([0.10, -0.72, 0.68]),
                [0.55, 1.0, 0.65],
                0.30 + 1.05 * low,
                albedo,
                mm,
                rr,
                f0,
            );
            let ndv = dot(n, vdir).max(0.001);
            let refl = [
                2.0 * ndv * n[0] - vdir[0],
                2.0 * ndv * n[1] - vdir[1],
                2.0 * ndv * n[2] - vdir[2],
            ];
            let env_r = env_color(refl, rr);
            let env_n = env_color(n, 1.0);
            let fres = schlick_f0(f0, ndv);
            let refl_amount = (1.0 - rr).powi(2);
            for k in 0..3 {
                lit[k] = key[k] + fill[k] + rim[k] + bounce[k] + under[k];
                lit[k] += env_r[k] * fres[k] * (0.4 + 0.6 * refl_amount) * ao;
                lit[k] += env_n[k] * albedo[k] * (1.0 - mm) * ao;
            }
        }

        let mut em = mat.emissive;
        if let (Some(tex), Some(r)) = (emissive_tex, mat.emissive_tex) {
            let uv = r.apply([u_raw, v_raw]);
            let s = sample_color(tex, uv[0], uv[1], tri.lod);
            em = [
                mat.emissive[0] * s[0],
                mat.emissive[1] * s[1],
                mat.emissive[2] * s[2],
            ];
        }
        // Тема — фосфорный терминал: розовое ядро перекрашиваем в
        // зелёное, сохраняя его яркость (цвет — часть свечения, не
        // освещения).
        let peak = em[0].max(em[1]).max(em[2]);
        if peak > 0.001 {
            em = [peak * 0.12, peak, peak * 0.32];
        }
        // Свечение ядра: в «горящем» кадре сила была завышена — кадр
        // выгорал в белый. Держим запас до пересвета.
        let glow_gain = 0.62 + glow * 1.05;
        // Светящийся материал (ядро реактора): приглушаем диффузный отклик,
        // иначе белое сияние забивает цвет и ядро выглядит пустым листом.
        if em[0] + em[1] + em[2] > 0.001 {
            for k in 0..3 {
                lit[k] *= 0.38;
            }
        }
        for k in 0..3 {
            lit[k] += em[k] * glow_gain;
        }

        row_depth[x] = z;
        let base4 = x * 4;
        for k in 0..3 {
            let xx = lit[k].max(0.0);
            let mapped = (xx * (2.51 * xx + 0.03)) / (xx * (2.43 * xx + 0.59) + 0.14);
            row_color[base4 + k] = (linear_to_srgb(mapped) * 255.0) as u8;
        }
        row_color[base4 + 3] = 255;
    }
}

// ===========================================================================
// Bloom (half-res) + пост + даунсемпл
// ===========================================================================

fn gaussian_kernel(radius: usize) -> Vec<f32> {
    let sigma = radius as f32 / 2.5;
    let mut k = Vec::with_capacity(radius * 2 + 1);
    let mut sum = 0.0f32;
    for i in -(radius as i32)..=(radius as i32) {
        let x = i as f32;
        let v = (-x * x / (2.0 * sigma * sigma)).exp();
        k.push(v);
        sum += v;
    }
    for v in &mut k {
        *v /= sum;
    }
    k
}

fn gaussian_blur(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let kernel = gaussian_kernel(radius);
    let mut tmp = vec![0.0f32; src.len()];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for (ki, &k) in kernel.iter().enumerate() {
                let sx =
                    (x as isize + ki as isize - radius as isize).clamp(0, w as isize - 1) as usize;
                let at = (y * w + sx) * 3;
                for c in 0..3 {
                    acc[c] += src[at + c] * k;
                }
            }
            let at = (y * w + x) * 3;
            for c in 0..3 {
                tmp[at + c] = acc[c];
            }
        }
    }
    let mut dst = vec![0.0f32; src.len()];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for (ki, &k) in kernel.iter().enumerate() {
                let sy =
                    (y as isize + ki as isize - radius as isize).clamp(0, h as isize - 1) as usize;
                let at = (sy * w + x) * 3;
                for c in 0..3 {
                    acc[c] += tmp[at + c] * k;
                }
            }
            let at = (y * w + x) * 3;
            for c in 0..3 {
                dst[at + c] = acc[c];
            }
        }
    }
    dst
}

fn bloom(color: &mut [u8], w: usize, h: usize, strength: f32) {
    let bw = (w / 2).max(1);
    let bh = (h / 2).max(1);
    let mut bright = vec![0.0f32; bw * bh * 3];
    for by in 0..bh {
        for bx in 0..bw {
            let mut acc = [0.0f32; 4];
            for dy in 0..2 {
                for dx in 0..2 {
                    let at = (((by * 2 + dy).min(h - 1)) * w + (bx * 2 + dx).min(w - 1)) * 4;
                    for k in 0..4 {
                        acc[k] += color[at + k] as f32;
                    }
                }
            }
            let r = acc[0] / 1020.0;
            let g = acc[1] / 1020.0;
            let b = acc[2] / 1020.0;
            let a = acc[3] / 1020.0;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let over = ((luma - 0.42).max(0.0) / 0.58).min(1.0);
            let gain = over * over * a;
            let at = (by * bw + bx) * 3;
            bright[at] = r * gain;
            bright[at + 1] = g * gain;
            bright[at + 2] = b * gain;
        }
    }
    let blurred = gaussian_blur(&bright, bw, bh, 10);
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) * 4;
            let bt = ((y / 2).min(bh - 1) * bw + (x / 2).min(bw - 1)) * 3;
            for k in 0..3 {
                let v = color[at + k] as f32 + blurred[bt + k] * strength * 230.0;
                color[at + k] = v.min(255.0) as u8;
            }
            let g = (blurred[bt] + blurred[bt + 1] + blurred[bt + 2]) / 3.0;
            let alpha = (color[at + 3] as f32 / 255.0).max((g * strength * 2.2).min(1.0));
            color[at + 3] = (alpha * 255.0) as u8;
        }
    }
}

/// Виньетка + filmic grade + контактная тень под моделью.
fn post_process(color: &mut [u8], w: usize, h: usize) {
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.945;
    let rx = w as f32 * 0.40;
    let ry = h as f32 * 0.022;
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) * 4;
            if color[at + 3] > 0 {
                let dx = (x as f32 - w as f32 * 0.5) / (w as f32 * 0.5);
                let dy = (y as f32 - h as f32 * 0.5) / (h as f32 * 0.5);
                let r2 = (dx * dx + dy * dy).min(2.0) / 2.0;
                let mult = 1.0 - 0.16 * r2;
                let r = color[at] as f32 * mult;
                let g = color[at + 1] as f32 * mult;
                let b = color[at + 2] as f32 * mult;
                let l = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
                let sh = (1.0 - l) * (1.0 - l) * 0.05;
                let hi = l * l * 0.04;
                color[at] = (r + hi * 14.0 - sh * 4.0).clamp(0.0, 255.0) as u8;
                color[at + 1] = (g + hi * 6.0 + sh * 3.0).clamp(0.0, 255.0) as u8;
                color[at + 2] = (b + sh * 10.0).clamp(0.0, 255.0) as u8;
            } else {
                // Контактная тень: раньше здесь был чистый чёрный эллипс —
                // на тёмном фоне он читался как дыра. Теперь это мягкий
                // зеленоватый отсвет с малым непрозрачным краем.
                let dx = (x as f32 - cx) / rx;
                let dy = (y as f32 - cy) / ry;
                let d2 = dx * dx + dy * dy;
                if d2 < 1.0 {
                    let a = 0.13 * (1.0 - d2) * (1.0 - d2);
                    color[at] = 6;
                    color[at + 1] = 12;
                    color[at + 2] = 8;
                    color[at + 3] = (a * 255.0) as u8;
                }
            }
        }
    }
}

fn downsample(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let sx = (sw / dw).max(1);
    let sy = (sh / dh).max(1);
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        for x in 0..dw {
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for dy in 0..sy {
                for dx in 0..sx {
                    let at = (((y * sy + dy).min(sh - 1)) * sw + (x * sx + dx).min(sw - 1)) * 4;
                    for c in 0..4 {
                        acc[c] += src[at + c] as u32;
                    }
                    n += 1;
                }
            }
            let at = (y * dw + x) * 4;
            for c in 0..4 {
                out[at + c] = ((acc[c] + n / 2) / n) as u8;
            }
        }
    }
    out
}

// ===========================================================================
// Запекание и превью
// ===========================================================================

fn load_model_bytes() -> Option<Vec<u8>> {
    for root in crate::asset_roots() {
        if let Ok(data) = std::fs::read(root.join("models/reactor.glb")) {
            return Some(data);
        }
    }
    None
}

fn bake(report: &(dyn Fn(u8, &str) + Send + Sync)) -> Result<Vec<Arc<RenderImage>>, String> {
    report(14, "Читаю модель реактора…");
    let bytes = load_model_bytes().ok_or_else(|| "missing".to_string())?;
    let model = parse_glb(&bytes)?;
    report(38, "Рассчитываю кадры…");
    let (quiet, lit) = rayon::join(
        || {
            let frame = render_frame(&model, 0.0, 0.0);
            report(64, "Спокойный кадр готов");
            frame
        },
        || {
            let frame = render_frame(&model, 0.0, 1.0);
            report(92, "Горящий кадр готов");
            frame
        },
    );
    report(99, "Готово");
    let mut frames = Vec::with_capacity(2);
    for mut rgba in [quiet, lit] {
        // GPUI хранит пиксели в BGRA: свап R↔B обязателен.
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let buffer =
            ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(FRAME_W as u32, FRAME_H as u32, rgba)
                .ok_or("буфер кадра не сошёлся")?;
        frames.push(Arc::new(RenderImage::new(vec![ImageFrame::new(buffer)])));
    }
    Ok(frames)
}

pub fn render_preview(path: &str, glow: f32) -> Result<(), String> {
    let bytes = load_model_bytes().ok_or("нет models/reactor.glb")?;
    let model = parse_glb(&bytes)?;
    let rgba = render_frame(&model, 0.0, glow);
    let buffer = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(FRAME_W as u32, FRAME_H as u32, rgba)
        .ok_or("буфер кадра не сошёлся")?;
    buffer.save(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod preview_test {
    #[test]
    fn preview_disk() {
        super::render_preview("reactor_preview.png", 0.0).expect("preview");
        println!("saved reactor_preview.png");
    }
}

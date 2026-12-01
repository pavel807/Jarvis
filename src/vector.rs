//! Векторный рендеринг SVG: растр считается ровно под фактический кадр.
//!
//! Растеризация идёт в фоне; пока новый кадр считается, отдаётся предыдущий
//! готовый кадр той же картинки — ресайз не мигает. Одновременно считается
//! не больше одного кадра на картинку.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash as _, Hasher as _};
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::{
    App, AppContext as _, DevicePixels, Hsla, ImageCacheError, ImageSource, ParsedSvg, RenderImage,
    SharedString, SvgSize, Window, size,
};

/// Сколько готовых растров держим.
const CACHE_CAPACITY: usize = 24;
/// Сколько разобранных SVG держим.
const PARSED_CAPACITY: usize = 192;
/// Предел стороны растра.
const MAX_DEVICE_SIDE: u32 = 8192;

#[derive(Clone, PartialEq, Eq, Hash)]
struct ExactKey {
    logical: SharedString,
    content: u64,
    width: u32,
    height: u32,
}

struct RasterCache {
    order: VecDeque<ExactKey>,
    images: HashMap<ExactKey, Arc<RenderImage>>,
    latest: HashMap<SharedString, ExactKey>,
    pending: HashSet<SharedString>,
    failed: HashSet<u64>,
    parsed_order: VecDeque<u64>,
    parsed: HashMap<u64, Arc<ParsedSvg>>,
}

impl RasterCache {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            images: HashMap::new(),
            latest: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            parsed_order: VecDeque::new(),
            parsed: HashMap::new(),
        }
    }

    fn get(&mut self, key: &ExactKey) -> Option<Arc<RenderImage>> {
        let image = self.images.get(key).cloned()?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        Some(image)
    }

    fn stale(&self, logical: &SharedString) -> Option<Arc<RenderImage>> {
        let key = self.latest.get(logical)?;
        self.images.get(key).cloned()
    }

    fn insert(&mut self, key: ExactKey, image: Arc<RenderImage>) -> Vec<Arc<RenderImage>> {
        self.images.insert(key.clone(), image);
        self.order.push_back(key.clone());
        self.latest.insert(key.logical.clone(), key);
        let mut evicted = Vec::new();
        while self.order.len() > CACHE_CAPACITY {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(image) = self.images.remove(&old) {
                evicted.push(image);
            }
            if self.latest.get(&old.logical) == Some(&old) {
                self.latest.remove(&old.logical);
            }
        }
        evicted
    }

    fn parsed(&self, hash: u64) -> Option<Arc<ParsedSvg>> {
        self.parsed.get(&hash).cloned()
    }

    fn insert_parsed(&mut self, hash: u64, parsed: Arc<ParsedSvg>) {
        if self.parsed.insert(hash, parsed).is_none() {
            self.parsed_order.push_back(hash);
        }
        while self.parsed_order.len() > PARSED_CAPACITY {
            let Some(old) = self.parsed_order.pop_front() else {
                break;
            };
            self.parsed.remove(&old);
        }
    }
}

fn state() -> &'static Mutex<RasterCache> {
    static STATE: OnceLock<Mutex<RasterCache>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(RasterCache::new()))
}

fn device(logical: f32, scale: f32) -> u32 {
    let value = (logical * scale).round();
    if !value.is_finite() {
        return 1;
    }
    value.clamp(1.0, MAX_DEVICE_SIDE as f32) as u32
}

fn hash_svg(svg: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    svg.hash(&mut hasher);
    hasher.finish()
}

/// Как SVG занимает кадр — уходит в `preserveAspectRatio`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    /// Растянуть.
    Stretch,
    /// Вписать, пропорции сохраняются.
    Square,
    /// Заполнить с обрезкой, привязка к верху.
    Sky,
    /// Заполнить с обрезкой, привязка к центру.
    Center,
    /// Заполнить с обрезкой, привязка к низу.
    Band,
}

impl Fit {
    fn aspect(self) -> &'static str {
        match self {
            Self::Stretch => "none",
            Self::Square => "xMidYMid meet",
            Self::Sky => "xMidYMin slice",
            Self::Center => "xMidYMid slice",
            Self::Band => "xMidYMax slice",
        }
    }
}

/// Векторная картинка под фактический размер кадра.
#[derive(Clone, Debug)]
pub struct VectorImage {
    logical: SharedString,
    svg: SharedString,
    content: u64,
    width: f32,
    height: f32,
}

impl VectorImage {
    fn build(
        id: impl Into<SharedString>,
        svg: impl Into<SharedString>,
        width: f32,
        height: f32,
        fit: Fit,
    ) -> Self {
        let svg: SharedString = preserve_aspect(&svg.into(), fit.aspect()).into();
        let content = hash_svg(&svg);
        Self {
            logical: id.into(),
            svg,
            content,
            width: width.max(1.0),
            height: height.max(1.0),
        }
    }

    /// Квадратный кадр, пропорции сохраняются.
    pub fn square(id: impl Into<SharedString>, svg: impl Into<SharedString>, size: f32) -> Self {
        Self::build(id, svg, size, size, Fit::Square)
    }

    /// Небо: заполнить с обрезкой, привязка к верху.
    pub fn sky(id: impl Into<SharedString>, svg: impl Into<SharedString>, w: f32, h: f32) -> Self {
        Self::build(id, svg, w, h, Fit::Sky)
    }

    /// Ширина кадра в логических пикселях.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Высота кадра в логических пикселях.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Источник для `img()`.
    pub fn source(&self) -> ImageSource {
        let logical = self.logical.clone();
        let svg = self.svg.clone();
        let content = self.content;
        let width = self.width;
        let height = self.height;
        ImageSource::Custom(Arc::new(move |window: &mut Window, app: &mut App| {
            let scale = window.scale_factor();
            let exact = ExactKey {
                logical: logical.clone(),
                content,
                width: device(width, scale),
                height: device(height, scale),
            };
            let Ok(mut cache) = state().lock() else {
                return None;
            };
            if let Some(image) = cache.get(&exact) {
                return Some(Ok(image));
            }
            let stale = cache.stale(&logical);
            if cache.pending.contains(&logical) || cache.failed.contains(&content) {
                return stale.map(Ok);
            }
            cache.pending.insert(logical.clone());
            let parsed = cache.parsed(content);
            drop(cache);
            let renderer = app.svg_renderer();
            let bytes = svg.clone();
            let target = SvgSize::ExactSize(size(
                DevicePixels(exact.width as i32),
                DevicePixels(exact.height as i32),
            ));
            let done_key = exact;
            let done_logical = logical.clone();
            app.spawn(async move |cx| {
                let outcome = cx
                    .background_spawn(async move {
                        let parsed = match parsed {
                            Some(parsed) => parsed,
                            None => Arc::new(
                                renderer
                                    .parse_svg(bytes.as_bytes())
                                    .map_err(|e| ImageCacheError::Usvg(Arc::new(e)))?,
                            ),
                        };
                        let image = renderer
                            .render_parsed(&parsed, target)
                            .map_err(|e| ImageCacheError::Usvg(Arc::new(e)))?;
                        Ok::<_, ImageCacheError>((parsed, image))
                    })
                    .await;
                cx.update(|app| {
                    let Ok(mut cache) = state().lock() else {
                        return;
                    };
                    cache.pending.remove(&done_logical);
                    match outcome {
                        Ok((parsed, image)) => {
                            cache.insert_parsed(content, parsed);
                            for evicted in cache.insert(done_key, image) {
                                app.drop_image(evicted, None);
                            }
                        }
                        Err(_) => {
                            cache.failed.insert(content);
                        }
                    }
                });
                cx.refresh();
            })
            .detach();
            stale.map(Ok)
        }))
    }
}

/// Кэш прочитанных SVG-файлов.
fn svg_content(relative: &str) -> Option<SharedString> {
    static CACHE: OnceLock<Mutex<HashMap<String, SharedString>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(text) = guard.get(relative) {
            return Some(text.clone());
        }
    }
    let mut found = None;
    for root in crate::asset_roots() {
        if let Ok(bytes) = std::fs::read(root.join(relative)) {
            found = Some(SharedString::from(
                String::from_utf8_lossy(&bytes).into_owned(),
            ));
            break;
        }
    }
    if let (Some(text), Ok(mut guard)) = (found, cache.lock()) {
        guard.insert(relative.to_string(), text.clone());
        return Some(text);
    }
    None
}

/// Прочитать SVG с диска и приготовить картинку нужного размера.
pub fn from_disk(
    id: impl Into<SharedString>,
    relative: &str,
    width: f32,
    height: f32,
    fit: Fit,
) -> Option<VectorImage> {
    let content = svg_content(relative)?;
    // Фоны нарисованы в старой неоновой палитре. Тема по умолчанию —
    // фосфорный терминал, поэтому перекрашиваем их на лету: исходники
    // остаются нетронутыми, а смена палитры живёт в одном месте (theme.rs).
    let content = if relative.starts_with("backgrounds/") {
        SharedString::from(crate::theme::Theme::phosphor_svg(&content))
    } else {
        content
    };
    Some(VectorImage::build(id, content, width, height, fit))
}

/// Фон-обложка: привязка к центру.
pub fn cover_center(
    id: impl Into<SharedString>,
    relative: &str,
    width: f32,
    height: f32,
) -> Option<VectorImage> {
    from_disk(id, relative, width, height, Fit::Center)
}

/// Фон-полоса: привязка к низу.
pub fn band(
    id: impl Into<SharedString>,
    relative: &str,
    width: f32,
    aspect: f32,
) -> Option<VectorImage> {
    from_disk(id, relative, width, width * aspect, Fit::Band)
}

/// Задать `preserveAspectRatio`, заменив существующее значение.
///
/// Работает с любыми кавычками, пробелами вокруг `=` и `<svg` без хвостового
/// пробела (перенос строки, таб) — прошлая версия на этом ломалась.
pub fn preserve_aspect(svg: &str, value: &str) -> String {
    // Атрибут уже есть — меняем только значение.
    if let Some(start) = svg.find("preserveAspectRatio") {
        let rest = &svg[start..];
        if let Some(eq) = rest.find('=') {
            let after = &rest[eq + 1..];
            let trimmed = after.trim_start();
            if let Some(quote) = trimmed.chars().next() {
                if quote == '"' || quote == '\'' {
                    let pad = after.len() - trimmed.len();
                    if let Some(end) = trimmed[1..].find(quote) {
                        let value_start = start + eq + 1 + pad + 1;
                        let value_end = value_start + end;
                        let mut out = String::with_capacity(svg.len());
                        out.push_str(&svg[..value_start]);
                        out.push_str(value);
                        out.push_str(&svg[value_end..]);
                        return out;
                    }
                }
            }
        }
    }
    // Атрибута нет — вставляем сразу после "<svg".
    if let Some(start) = svg.find("<svg") {
        let at = start + 4;
        let next = svg[at..].chars().next();
        if matches!(next, Some(c) if c.is_whitespace() || c == '>') {
            let mut out = String::with_capacity(svg.len() + 40);
            out.push_str(&svg[..at]);
            out.push_str(&format!(r#" preserveAspectRatio="{value}""#));
            out.push_str(&svg[at..]);
            return out;
        }
    }
    svg.to_string()
}

/// Подставить цвета в SVG.
pub fn tint(svg: &str, main: Hsla, dark: Hsla) -> String {
    svg.replace("currentColorDark", &hex(dark))
        .replace("currentColor", &hex(main))
}

/// Цвет строкой `#rrggbb` либо `#rrggbbaa`.
pub fn hex(color: Hsla) -> String {
    let rgb = color.to_rgb();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (r, g, b) = (channel(rgb.r), channel(rgb.g), channel(rgb.b));
    if rgb.a >= 1.0 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{:02x}", channel(rgb.a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_attribute_after_svg_without_space() {
        let svg = "<svg\nxmlns=\"http://www.w3.org/2000/svg\"></svg>";
        let out = preserve_aspect(svg, "none");
        assert!(out.contains("preserveAspectRatio=\"none\""));
    }

    #[test]
    fn replaces_existing_value_any_quotes() {
        let svg = r#"<svg preserveAspectRatio='xMidYMid meet'></svg>"#;
        let out = preserve_aspect(svg, "none");
        assert!(out.contains("preserveAspectRatio='none'"));
        assert!(!out.contains("meet"));
    }

    #[test]
    fn replaces_with_spaces_around_eq() {
        let svg = r#"<svg preserveAspectRatio = "xMidYMid slice"></svg>"#;
        let out = preserve_aspect(svg, "none");
        assert!(out.contains("\"none\""));
        assert!(!out.contains("slice"));
    }
}

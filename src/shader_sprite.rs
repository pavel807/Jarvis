//! WGSL-пекарня спрайтов: иконки, кольцо, ореол, небо и дек.
//!
//! GPUI не пускает свой WGSL в пайплайн окна, поэтому спрайты печатаются в
//! отдельном headless-контексте `wgpu`, читаются обратно и отдаются как
//! `Arc<RenderImage>` — ровно так же, как это делает фоновый рендерер в
//! [crate::shader3d]. Фоновый шейдер при этом не трогаем: у него своя
//! жизнь, свой тайминг и своя палитра.
//!
//! Контракт отказа (обязателен, иначе ошибка WGSL уронит приложение на
//! старте): любая проблема — адаптер, устройство, компиляция шейдера,
//! readback — не паникует, а логируется и отключает пекарню. Интерфейс в
//! этом случае рисует заглушки вместо спрайтов и продолжает работать.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gpui_kit::{
    AnyElement, App, Hsla, ImageSource, IntoElement, ObjectFit, Rgba, RenderImage, Styled,
    StyledImage as _, Window, div, img, px,
};
use image::{Frame as ImageFrame, ImageBuffer, Rgba as ImageRgba};

use crate::scene::Scene;

// ===========================================================================
// Что именно печатаем
// ===========================================================================

/// Вид спрайта — по нему выбирается пайплайн.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Icon,
    Ring,
    Glow,
    Sky,
    Deck,
    /// Сканлайн-оверлей поверх панелей.
    Scanlines,
}

/// Глифы интерфейса. Свои, не силуэты Lucide: угловатые неоновые фигуры
/// на сетке 24×24.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum IconId {
    /// Шестигранная рамка, кольцо и спицы — фирменный знак реактора.
    Core,
    Mic,
    MicOff,
    /// Рамка терминала с приглашением.
    Terminal,
    TaskList,
    /// Гексагон-ядро с узлами графа.
    NeuralCore,
    /// Шестигранная гайка-диск с насечкой.
    Config,
    BracketLeft,
    BracketRight,
    BracketDown,
    /// Столбики энергии.
    Signal,
    /// Осциллограмма.
    Waveform,
    OkMark,
    /// Крест в угловых скобках.
    Close,
}

impl IconId {
    /// Все глифы — по ним прогревается кэш.
    pub const ALL: [IconId; 14] = [
        IconId::Core,
        IconId::Mic,
        IconId::MicOff,
        IconId::Terminal,
        IconId::TaskList,
        IconId::NeuralCore,
        IconId::Config,
        IconId::BracketLeft,
        IconId::BracketRight,
        IconId::BracketDown,
        IconId::Signal,
        IconId::Waveform,
        IconId::OkMark,
        IconId::Close,
    ];

    /// Номер глифа — по нему шейдер выбирает фигуру.
    pub fn index(self) -> u32 {
        IconId::ALL.iter().position(|id| *id == self).unwrap_or(0) as u32
    }

    /// Имя глифа — для ключа кэша и сообщений.
    pub fn name(self) -> &'static str {
        match self {
            IconId::Core => "core",
            IconId::Mic => "mic",
            IconId::MicOff => "mic-off",
            IconId::Terminal => "terminal",
            IconId::TaskList => "task-list",
            IconId::NeuralCore => "neural-core",
            IconId::Config => "config",
            IconId::BracketLeft => "bracket-left",
            IconId::BracketRight => "bracket-right",
            IconId::BracketDown => "bracket-down",
            IconId::Signal => "signal",
            IconId::Waveform => "waveform",
            IconId::OkMark => "ok-mark",
            IconId::Close => "close",
        }
    }
}

/// Полное описание спрайта: из него собираются uniform'ы и ключ кэша.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub kind: Kind,
    /// Номер глифа или сцены.
    pub mode: u32,
    pub color: Hsla,
    pub color2: Hsla,
    pub color3: Hsla,
    /// Шаг прогресса кольца (проценты, кратно двум).
    pub param: u32,
}

impl Spec {
    /// Спрайт-иконка: основной цвет и его светлая версия для градиента.
    pub fn icon(id: IconId, color: Hsla) -> Self {
        Self {
            kind: Kind::Icon,
            mode: id.index(),
            color,
            color2: lighten(color),
            color3: color,
            param: 0,
        }
    }

    /// Кольцо прогресса: трек, дуга и её светлый край.
    pub fn ring(step: u8, light: Hsla, accent: Hsla, track: Hsla) -> Self {
        let step = (step.min(100) / 2) * 2;
        Self {
            kind: Kind::Ring,
            mode: 0,
            color: accent,
            color2: light,
            color3: track,
            param: step as u32,
        }
    }

    /// Ореол реактора.
    pub fn glow(color: Hsla) -> Self {
        Self {
            kind: Kind::Glow,
            mode: 0,
            color,
            color2: color,
            color3: color,
            param: 0,
        }
    }

    /// Небо сцены.
    pub fn sky(scene: Scene) -> Self {
        Self {
            kind: Kind::Sky,
            mode: sky_index(scene),
            color: gpui_kit::black(),
            color2: gpui_kit::black(),
            color3: gpui_kit::black(),
            param: 0,
        }
    }

    /// Сканлайн-оверлей поверх панелей.
    pub fn scanlines() -> Self {
        Self {
            kind: Kind::Scanlines,
            mode: 0,
            color: gpui_kit::black(),
            color2: gpui_kit::black(),
            color3: gpui_kit::black(),
            param: 0,
        }
    }

    /// Дек сцены.
    pub fn deck() -> Self {
        Self {
            kind: Kind::Deck,
            mode: 0,
            color: gpui_kit::black(),
            color2: gpui_kit::black(),
            color3: gpui_kit::black(),
            param: 0,
        }
    }
}

/// Длина блока одной сцены в буфере неба:
/// флаг сцены (1) + 4 стопа базы (20) + 3 заливки (30 каждая) + 7 туманностей
/// (25 каждая).
const PER_SCENE_FLOATS: u32 = 286;

/// Индекс сцены в таблице данных неба.
fn sky_index(scene: Scene) -> u32 {
    crate::sky_data::SKIES
        .iter()
        .position(|sky| sky.name == scene.name())
        .unwrap_or(0) as u32
}

/// Осветлить цвет — для градиента глифа.
fn lighten(color: Hsla) -> Hsla {
    let rgb = color.to_rgb();
    let lift = |value: f32| (value + (1.0 - value) * 0.28).clamp(0.0, 1.0);
    Hsla::from(Rgba {
        r: lift(rgb.r),
        g: lift(rgb.g),
        b: lift(rgb.b),
        a: rgb.a,
    })
}

/// Упаковать цвет в u32 — часть ключа кэша.
fn pack(color: Hsla) -> u32 {
    let rgb = color.to_rgb();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    (channel(rgb.r) << 24) | (channel(rgb.g) << 16) | (channel(rgb.b) << 8) | channel(rgb.a)
}

// ===========================================================================
// Ключи и кэш
// ===========================================================================

/// Семейство спрайта: всё, кроме шага прогресса. По нему отдаётся
/// протухающий кадр, пока печётся новый, — иначе кольцо прогресса
/// мигало бы на каждом шаге.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Family {
    kind: Kind,
    mode: u32,
    color: u32,
    color2: u32,
    color3: u32,
}

/// Точный ключ кэша: семейство плюс шаг прогресса и размер кадра.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Logical {
    family: Family,
    param: u32,
}

impl Family {
    fn of(spec: &Spec) -> Self {
        Self {
            kind: spec.kind,
            mode: spec.mode,
            color: pack(spec.color),
            color2: pack(spec.color2),
            color3: pack(spec.color3),
        }
    }
}

impl Logical {
    fn of(spec: &Spec) -> Self {
        Self {
            family: Family::of(spec),
            param: spec.param,
        }
    }
}

/// Точный ключ: логика плюс размер кадра в device-пикселях.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Key {
    logical: Logical,
    width: u32,
    height: u32,
    /// Плотность пикселей: 1 или 2.
    dpr: u32,
}

/// Сколько спрайтов держим в памяти.
const CACHE_CAPACITY: usize = 96;

/// Холст кольца прогресса в логических пикселях.
///
/// Диск загрузки растёт от нуля до полного размера, и на каждом кадре
/// анимации менялся бы размер текстуры: это десятки выпечек и растянутый
/// (мыльный) кадр вместо текущего. Геометрия дуги от размера не зависит,
/// поэтому кольцо печётся один раз в фиксированном холсте, а экран просто
/// показывает его в нужном размере.
const RING_CANVAS: f32 = 256.;

#[derive(Default)]
struct Cache {
    order: VecDeque<Key>,
    images: HashMap<Key, Arc<RenderImage>>,
    /// Последний готовый кадр семейства — протухающий, но годный.
    latest: HashMap<Family, Key>,
    /// Какие кадры уже заказаны и печатаются.
    pending: HashSet<Key>,
    failed: HashSet<Key>,
    /// Образцы, вытесненные из кэша: их нужно отпустить на UI-потоке.
    evicted: Vec<Arc<RenderImage>>,
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Arc<RenderImage>> {
        let image = self.images.get(key).cloned()?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        Some(image)
    }

    /// Протухающий кадр: последний готовый кадр того же семейства.
    ///
    /// Кадр другого размера годится только для мягких спрайтов: растянутое
    /// небо незаметно, растянутая иконка — мыло. Поэтому для иконок берём
    /// только кадр того же размера, для неба, дека и сканлайнов — любой.
    fn stale(&self, key: &Key) -> Option<Arc<RenderImage>> {
        let mut fallback: Option<Arc<RenderImage>> = None;
        for candidate in self.order.iter().rev() {
            if candidate.logical.family != key.logical.family {
                continue;
            }
            let Some(image) = self.images.get(candidate) else {
                continue;
            };
            if candidate.width == key.width && candidate.height == key.height {
                return Some(image.clone());
            }
            if matches!(
                key.logical.family.kind,
                Kind::Sky | Kind::Deck | Kind::Scanlines
            ) {
                fallback = Some(image.clone());
            }
        }
        fallback
    }

    fn insert(&mut self, key: Key, image: Arc<RenderImage>) {
        self.images.insert(key.clone(), image);
        self.order.push_back(key.clone());
        self.latest.insert(key.logical.family.clone(), key.clone());
        while self.order.len() > CACHE_CAPACITY {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(image) = self.images.remove(&old) {
                self.evicted.push(image);
            }
            if self.latest.get(&old.logical.family) == Some(&old) {
                self.latest.remove(&old.logical.family);
            }
        }
    }
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

// ===========================================================================
// Очередь выпечки
// ===========================================================================

fn requests() -> &'static Mutex<Option<std::sync::mpsc::Sender<Key>>> {
    static REQUESTS: OnceLock<Mutex<Option<std::sync::mpsc::Sender<Key>>>> = OnceLock::new();
    REQUESTS.get_or_init(|| Mutex::new(None))
}

/// Заказы, поступившие до старта потока: их заберёт `start`.
fn backlog() -> &'static Mutex<Vec<Key>> {
    static BACKLOG: OnceLock<Mutex<Vec<Key>>> = OnceLock::new();
    BACKLOG.get_or_init(|| Mutex::new(Vec::new()))
}

fn renderer() -> &'static Mutex<Option<Renderer>> {
    static RENDERER: OnceLock<Mutex<Option<Renderer>>> = OnceLock::new();
    RENDERER.get_or_init(|| Mutex::new(None))
}

static GENERATION: AtomicU64 = AtomicU64::new(0);
static DISABLED: AtomicU64 = AtomicU64::new(0);

/// Номер последнего испечённого спрайта — по нему UI перерисовывается.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Доступна ли пекарня. Пока она не упала — спрайты рисуются; если упала,
/// интерфейс переходит на заглушки.
pub fn available() -> bool {
    DISABLED.load(Ordering::Relaxed) == 0
}

/// Сколько спрайтов ждут выпечки.
pub fn pending_count() -> usize {
    cache().lock().map(|c| c.pending.len()).unwrap_or(0)
}

/// Поднять пекарню: свой контекст wgpu и поток выпечки.
pub fn start() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Key>();
        // Канал доступен сразу, до создания GPU-контекста. Иначе первые
        // заказы (прогрев кэша) ушли бы в никуда: поток ещё компилирует
        // шейдер, а интерфейс уже ждёт их готовности — и ждал бы вечно.
        if let Ok(mut slot) = requests().lock() {
            *slot = Some(tx.clone());
        }
        // Заказы, пришедшие до старта потока, отправляем в канал.
        if let Ok(mut waiting) = backlog().lock() {
            for key in waiting.drain(..) {
                let _ = tx.send(key);
            }
        }
        let spawned = std::thread::Builder::new()
            .name("jarvis-sprites".into())
            .spawn(move || {
                let own = match Renderer::new() {
                    Ok(renderer) => renderer,
                    Err(error) => {
                        // Контекст не поднялся — пекарня выключается, интерфейс
                        // продолжает работать на заглушках.
                        eprintln!("⚠️  WGSL-пекарня недоступна: {error}");
                        DISABLED.store(1, Ordering::Relaxed);
                        if let Ok(mut slot) = renderer().lock() {
                            *slot = None;
                        }
                        // Снимаем ожидание: иначе барьер готовности в
                        // интерфейсе не отпустит первый кадр.
                        if let Ok(mut guard) = cache().lock() {
                            guard.pending.clear();
                        }
                        return;
                    }
                };
                if let Ok(mut slot) = renderer().lock() {
                    *slot = Some(own);
                }
                while let Ok(key) = rx.recv() {
                    let result = {
                        let mut slot = renderer().lock().unwrap_or_else(|e| e.into_inner());
                        match slot.as_mut() {
                            Some(renderer) => renderer.render(&key),
                            None => Err("пекарня остановлена".to_string()),
                        }
                    };
                    let Ok(mut guard) = cache().lock() else {
                        break;
                    };
                    match result {
                        Ok(pixels) => {
                            let image = to_image(pixels, key.width, key.height);
                            guard.insert(key.clone(), image);
                        }
                        Err(error) => {
                            eprintln!("⚠️  спрайт не испёкся: {error}");
                            guard.failed.insert(key.clone());
                            // Неудачи копятся: держим только хвост.
                            if guard.failed.len() > 64 {
                                guard.failed.clear();
                            }
                        }
                    }
                    guard.pending.remove(&key);
                    drop(guard);
                    GENERATION.fetch_add(1, Ordering::Relaxed);
                }
                DISABLED.store(1, Ordering::Relaxed);
                // Поток умер — снимаем ожидание, иначе барьер готовности
                // не отпустит первый кадр.
                if let Ok(mut guard) = cache().lock() {
                    guard.pending.clear();
                }
            });
        if let Err(error) = spawned {
            eprintln!("⚠️  не удалось запустить поток пекари: {error}");
            DISABLED.store(1, Ordering::Relaxed);
            if let Ok(mut guard) = cache().lock() {
                guard.pending.clear();
            }
        }
    });
}

/// Собрать `RenderImage` из RGBA-байтов (GPUI ждёт BGRA).
fn to_image(pixels: Vec<u8>, width: u32, height: u32) -> Arc<RenderImage> {
    let mut bgra = pixels;
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let Some(buffer) = ImageBuffer::<ImageRgba<u8>, Vec<u8>>::from_raw(width, height, bgra) else {
        return Arc::new(RenderImage::new(vec![ImageFrame::new(
            ImageBuffer::<ImageRgba<u8>, Vec<u8>>::new(width, height),
        )]));
    };
    Arc::new(RenderImage::new(vec![ImageFrame::new(buffer)]))
}

// ===========================================================================
// Рендерер
// ===========================================================================

/// Размер uniform-буфера: sizeof(Globals) из sprites.wgsl.
const UNIFORM_SIZE: u64 = 96;

struct Scratch {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    padded_row: u32,
}

struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    // Раскладка держится рядом с группой связей: так видно в коде, что
    // она живёт вместе с ней, а не пропадает после сборки пайплайнов.
    _layout: wgpu::BindGroupLayout,
    pipelines: HashMap<Kind, wgpu::RenderPipeline>,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    scratch: Option<Scratch>,
}

impl Renderer {
    fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
            ..Default::default()
        }))
        .map_err(|error| format!("нет GPU-адаптера: {error}"))?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("jarvis-sprites"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|error| format!("GPU-устройство не создано: {error}"))?;

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprites-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprites-uniform"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Данные неба: те же числа, что были в SVG-сценах.
        let sky = pack_sky();
        let sky_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprites-sky"),
            size: (sky.len() * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_bytes: Vec<u8> = sky.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&sky_buffer, 0, &sky_bytes);

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprites-bind"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: sky_buffer.as_entire_binding(),
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprites-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        // Компиляция шейдера — под контролем ошибок: битый WGSL не должен
        // ронять приложение, а должен тихо выключить пекарню.
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprites.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/sprites.wgsl").into()),
        });

        let entry_points = [
            (Kind::Icon, "fs_icon"),
            (Kind::Ring, "fs_ring"),
            (Kind::Glow, "fs_glow"),
            (Kind::Sky, "fs_sky"),
            (Kind::Deck, "fs_deck"),
            (Kind::Scanlines, "fs_scanlines"),
        ];
        let mut pipelines = HashMap::new();
        for (kind, entry) in entry_points {
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sprites-pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            pipelines.insert(kind, pipeline);
        }
        let error = pollster::block_on(scope.pop());
        if let Some(error) = error {
            return Err(format!("шейдер не прошёл валидацию: {error}"));
        }

        Ok(Self {
            device,
            queue,
            _layout: layout,
            pipelines,
            uniform,
            bind_group,
            scratch: None,
        })
    }

    fn render(&mut self, key: &Key) -> Result<Vec<u8>, String> {
        let Some(pipeline) = self.pipelines.get(&key.logical.family.kind).cloned() else {
            return Err("нет пайплайна для спрайта".to_string());
        };
        let (width, height) = (key.width.max(1), key.height.max(1));
        self.write_uniform(key, width, height);
        self.ensure_scratch(width, height)?;

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sprites-encoder"),
            });
        {
            let view = self
                .scratch
                .as_ref()
                .map(|s| &s.view)
                .ok_or_else(|| "нет текстуры".to_string())?;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sprites-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        let scratch = self.scratch.as_ref().ok_or_else(|| "нет текстуры".to_string())?;
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &scratch.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &scratch.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(scratch.padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = scratch.readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(2)),
            })
            .map_err(|error| format!("GPU не ответил: {error}"))?;
        receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "таймаут readback".to_string())?
            .map_err(|error| format!("readback не смаппился: {error}"))?;

        let row_bytes = (width * 4) as usize;
        let padded = scratch.padded_row as usize;
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| format!("readback не читается: {error}"))?;
        let mut pixels = Vec::with_capacity(row_bytes * height as usize);
        for row in 0..height as usize {
            let start = row * padded;
            pixels.extend_from_slice(&mapped[start..start + row_bytes]);
        }
        drop(mapped);
        scratch.readback.unmap();
        Ok(pixels)
    }

    fn ensure_scratch(&mut self, width: u32, height: u32) -> Result<(), String> {
        if let Some(scratch) = &self.scratch
            && scratch.width == width
            && scratch.height == height
        {
            return Ok(());
        }
        let row_bytes = width * 4;
        let padded_row = row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sprites-frame"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprites-readback"),
            size: (padded_row * height) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.scratch = Some(Scratch {
            width,
            height,
            texture,
            view,
            readback,
            padded_row,
        });
        Ok(())
    }

    fn write_uniform(&self, key: &Key, width: u32, height: u32) {
        let mut bytes = [0u8; UNIFORM_SIZE as usize];
        let put = |bytes: &mut [u8; UNIFORM_SIZE as usize], offset: usize, value: f32| {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        let put_u = |bytes: &mut [u8; UNIFORM_SIZE as usize], offset: usize, value: u32| {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        // Логический размер кадра: device-пиксели делим на плотность.
        let dpr = key.dpr.max(1) as f32;
        put(&mut bytes, 0, width as f32 / dpr);
        put(&mut bytes, 4, height as f32 / dpr);
        put(&mut bytes, 8, dpr);
        put(&mut bytes, 12, 0.0);
        put(&mut bytes, 16, key.logical.family.mode as f32);
        // Прогресс кольца.
        put(&mut bytes, 20, key.logical.param as f32 / 100.0);
        put(&mut bytes, 24, 1.0);
        // Сила свечения — по виду спрайта.
        let glow = match key.logical.family.kind {
            Kind::Icon => 0.55,
            Kind::Ring => 0.60,
            Kind::Glow => 1.0,
            _ => 0.0,
        };
        put(&mut bytes, 28, glow);
        // Смещение блока сцены в буфере неба.
        put_u(&mut bytes, 32, PER_SCENE_FLOATS * key.logical.family.mode);
        // Число звёзд и пятен берём из данных сцены: у каждой свои.
        let scene = crate::sky_data::SKIES.get(key.logical.family.mode as usize);
        put_u(&mut bytes, 36, scene.map(|s| s.stars.count).unwrap_or(235));
        put_u(&mut bytes, 40, scene.map(|s| s.nebulae.len()).unwrap_or(7) as u32);
        put_u(&mut bytes, 44, scene.map(|s| s.overlays.len()).unwrap_or(3) as u32);
        let colors = [
            (48, decode(key.logical.family.color)),
            (64, decode(key.logical.family.color2)),
            (80, decode(key.logical.family.color3)),
        ];
        for (offset, rgba) in colors {
            put(&mut bytes, offset, rgba[0]);
            put(&mut bytes, offset + 4, rgba[1]);
            put(&mut bytes, offset + 8, rgba[2]);
            put(&mut bytes, offset + 12, rgba[3]);
        }
        self.queue.write_buffer(&self.uniform, 0, &bytes);
    }
}

/// Разобрать упакованный цвет обратно в RGBA.
fn decode(packed: u32) -> [f32; 4] {
    [
        ((packed >> 24) & 0xff) as f32 / 255.0,
        ((packed >> 16) & 0xff) as f32 / 255.0,
        ((packed >> 8) & 0xff) as f32 / 255.0,
        (packed & 0xff) as f32 / 255.0,
    ]
}

/// Упаковать таблицу данных неба в плоский массив float'ов.
///
/// Раскладка блока сцены (см. `sky_data`):
/// 0            — флаги сцены (1 — есть гряды-волны);
/// 1..21        — четыре стопа базового градиента по пять float'ов;
/// 21..111      — три заливки по 30 float'ов;
/// 111..286     — семь туманностей по 25 float'ов.
fn pack_sky() -> Vec<f32> {
    let mut out = Vec::new();
    for scene in crate::sky_data::SKIES.iter() {
        // Флаги сцены: бит 0 — гряды-волны поперёк кадра.
        out.push(if scene.ridges > 0 { 1.0 } else { 0.0 });
        for stop in &scene.base {
            out.extend_from_slice(&[
                stop.rgb[0],
                stop.rgb[1],
                stop.rgb[2],
                stop.alpha,
                stop.offset,
            ]);
        }
        for overlay in &scene.overlays {
            out.extend_from_slice(&[
                overlay.kind as f32,
                overlay.rect[0],
                overlay.rect[1],
                overlay.rect[2],
                overlay.rect[3],
                overlay.center[0],
                overlay.center[1],
                overlay.radius[0],
                overlay.radius[1],
                overlay.opacity,
            ]);
            for stop in &overlay.stops {
                out.extend_from_slice(&[
                    stop.rgb[0],
                    stop.rgb[1],
                    stop.rgb[2],
                    stop.alpha,
                    stop.offset,
                ]);
            }
        }
        for nebula in &scene.nebulae {
            out.extend_from_slice(&[
                nebula.center[0],
                nebula.center[1],
                nebula.radius[0],
                nebula.radius[1],
                nebula.opacity,
            ]);
            for stop in &nebula.stops {
                out.extend_from_slice(&[
                    stop.rgb[0],
                    stop.rgb[1],
                    stop.rgb[2],
                    stop.alpha,
                    stop.offset,
                ]);
            }
        }
    }
    out
}

// ===========================================================================
// Элементы для интерфейса
// ===========================================================================

/// Логический размер в device-пиксели.
fn device_px(logical: f32, dpr: f32) -> u32 {
    let value = (logical * dpr).round();
    if !value.is_finite() {
        return 1;
    }
    value.clamp(1.0, 8192.0) as u32
}

/// Заказать выпечку и отдать источник картинки для `img()`.
///
/// Пока кадр печётся, отдаётся протухающий кадр того же семейства: спрайт
/// не исчезает и не мигает, а плавно заменяется свежим.
fn source(spec: Spec, logical_width: f32, logical_height: f32) -> ImageSource {
    let logical = Logical::of(&spec);
    ImageSource::Custom(Arc::new(move |window: &mut Window, app: &mut App| {
        release_evicted(app);
        let dpr = window.scale_factor();
        let key = Key {
            logical: logical.clone(),
            width: device_px(logical_width, dpr),
            height: device_px(logical_height, dpr),
            dpr: dpr.max(1.0).round() as u32,
        };
        let Ok(mut guard) = cache().lock() else {
            return None;
        };
        if let Some(image) = guard.get(&key) {
            return Some(Ok(image));
        }
        let stale = guard.stale(&key);
        if guard.failed.contains(&key) {
            return stale.map(Ok);
        }
        if !guard.pending.contains(&key) {
            guard.pending.insert(key.clone());
            drop(guard);
            enqueue(key);
            return stale.map(Ok);
        }
        stale.map(Ok)
    }))
}

/// Отпустить вытесненные образцы — только на UI-потоке, где живёт GPUI.
fn release_evicted(app: &mut App) {
    let Ok(mut guard) = cache().lock() else {
        return;
    };
    if guard.evicted.is_empty() {
        return;
    }
    let images = std::mem::take(&mut guard.evicted);
    drop(guard);
    for image in images {
        app.drop_image(image, None);
    }
}

/// Поставить выпечку в очередь потока пекари.
fn enqueue(key: Key) {
    // Пекарня выключена — заказ не выполнится, значит и ждать его нельзя:
    // снимаем его с ожидания, иначе интерфейс будет ждать вечно.
    if !available() {
        if let Ok(mut guard) = cache().lock() {
            guard.pending.remove(&key);
        }
        return;
    }
    if let Ok(guard) = requests().lock() {
        match guard.as_ref() {
            Some(tx) => {
                if tx.send(key.clone()).is_err() {
                    // Пекарня умерла: заказ не выполнится. Снимаем его с
                    // ожидания, иначе барьер готовности будет ждать впустую.
                    if let Ok(mut guard) = cache().lock() {
                        guard.pending.remove(&key);
                        guard.failed.insert(key);
                    }
                }
            }
            None => {
                // Поток ещё не поднят: заказ ждёт в очереди ожидания, её
                // разберёт start().
                if let Ok(mut guard) = backlog().lock() {
                    guard.push(key);
                }
            }
        }
    }
}

/// Заглушка на случай недоступной пекарни: рамка вместо глифа.
fn placeholder(color: Hsla, size: f32) -> AnyElement {
    div()
        .size(px(size))
        .rounded(px(0.))
        .border_1()
        .border_color(color.opacity(0.45))
        .into_any_element()
}

/// Иконка-спрайт: свой глиф вместо силуэта Lucide.
///
/// `size` — логический размер квадрата в пикселях. Растр печётся в
/// device-пикселях, поэтому на Retina глиф остаётся чётким.
pub fn icon(id: IconId, color: Hsla, size: f32) -> AnyElement {
    if !available() {
        return placeholder(color, size);
    }
    img(source(Spec::icon(id, color), size, size))
        .size(px(size))
        .object_fit(ObjectFit::Fill)
        .into_any_element()
}

/// Кольцо прогресса: трек, неоновая дуга и головка.
///
/// Прогресс квантуется по два процента — так же, как раньше растрировали
/// кольцо, — иначе на каждый процент приходилась бы новая выпечка.
pub fn ring(step: u8, light: Hsla, accent: Hsla, track: Hsla, size: f32) -> AnyElement {
    if !available() {
        return placeholder(accent, size);
    }
    img(source(
        Spec::ring(step, light, accent, track),
        RING_CANVAS,
        RING_CANVAS,
    ))
        .size(px(size))
        .object_fit(ObjectFit::Fill)
        .into_any_element()
}

/// Ореол реактора: мягкое радиальное свечение.
pub fn glow(color: Hsla, size: f32) -> AnyElement {
    if !available() {
        return div().size(px(size)).into_any_element();
    }
    img(source(Spec::glow(color), size, size))
        .size(px(size))
        .object_fit(ObjectFit::Fill)
        .into_any_element()
}

/// Небо сцены. Размер — в логических пикселях.
pub fn sky(scene: Scene, width: f32, height: f32) -> AnyElement {
    if !available() {
        return div().size_full().into_any_element();
    }
    img(source(Spec::sky(scene), width, height))
        .w(px(width))
        .h(px(height))
        .object_fit(ObjectFit::Fill)
        .into_any_element()
}

/// Сканлайн-оверлей поверх панелей.
///
/// Печётся в device-пикселях окна, поэтому линии остаются тонкими на
/// любой плотности экрана.
pub fn scanlines(width: f32, height: f32) -> AnyElement {
    if !available() {
        return div().size_full().into_any_element();
    }
    img(source(Spec::scanlines(), width, height))
        .w(px(width))
        .h(px(height))
        .object_fit(ObjectFit::Fill)
        .into_any_element()
}

/// Дек сцены: перспективная полоса внизу кадра.
pub fn deck(width: f32, height: f32) -> AnyElement {
    if !available() {
        return div().size_full().into_any_element();
    }
    img(source(Spec::deck(), width, height))
        .w(px(width))
        .h(px(height))
        .object_fit(ObjectFit::Fill)
        .into_any_element()
}

// ===========================================================================
// Прогрев
// ===========================================================================

/// Заказать выпечку заранее — до первого кадра, чтобы спрайт не «проявился».
pub fn warm_spec(spec: Spec, width: f32, height: f32, dpr: f32) {
    let logical = Logical::of(&spec);
    let key = Key {
        logical: logical.clone(),
        width: device_px(width, dpr),
        height: device_px(height, dpr),
        dpr: dpr.max(1.0).round() as u32,
    };
    let Ok(mut guard) = cache().lock() else {
        return;
    };
    if guard.images.contains_key(&key) || guard.pending.contains(&key) {
        return;
    }
    guard.pending.insert(key.clone());
    drop(guard);
    enqueue(key);
}

/// Прогрев иконки.
pub fn warm_icon(id: IconId, color: Hsla, size: f32, dpr: f32) {
    warm_spec(Spec::icon(id, color), size, size, dpr);
}

/// Прогрев кольца прогресса.
///
/// Кольцо печётся в фиксированном холсте: его размер на экране меняется
/// (диск растёт при запуске), а геометрия дуги от размера не зависит.
pub fn warm_ring(step: u8, light: Hsla, accent: Hsla, track: Hsla, dpr: f32) {
    warm_spec(
        Spec::ring(step, light, accent, track),
        RING_CANVAS,
        RING_CANVAS,
        dpr,
    );
}

/// Прогрев неба сцены.
pub fn warm_sky(scene: Scene, width: f32, height: f32, dpr: f32) {
    warm_spec(Spec::sky(scene), width, height, dpr);
}

/// Прогрев дека.
pub fn warm_deck(width: f32, height: f32, dpr: f32) {
    warm_spec(Spec::deck(), width, height, dpr);
}

/// Прогрев сканлайн-оверлея.
pub fn warm_scanlines(width: f32, height: f32, dpr: f32) {
    warm_spec(Spec::scanlines(), width, height, dpr);
}

// ===========================================================================
// Прямая выпечка — для превью и тестов
// ===========================================================================

fn preview_slot() -> &'static Mutex<Option<Renderer>> {
    static PREVIEW: OnceLock<Mutex<Option<Renderer>>> = OnceLock::new();
    PREVIEW.get_or_init(|| Mutex::new(None))
}

/// Испечь спрайт в сырые RGBA-байты — мимо очереди и кэша.
///
/// Нужен превью-примеру и тестам: у них нет окна, а через `ImageSource`
/// пиксели не достать.
pub fn bake_to_rgba(spec: &Spec, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let key = Key {
        logical: Logical::of(spec),
        width: width.max(1),
        height: height.max(1),
        dpr: 1,
    };
    let mut guard = preview_slot()
        .lock()
        .map_err(|_| "пекарня занята".to_string())?;
    if guard.is_none() {
        *guard = Some(Renderer::new()?);
    }
    let renderer = guard.as_mut().ok_or("рендерер не создан")?;
    renderer.render(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(hex: u32) -> Hsla {
        Hsla::from(gpui_kit::rgba(hex))
    }

    #[test]
    fn у_каждого_глифа_свой_номер() {
        let mut seen = std::collections::HashSet::new();
        for id in IconId::ALL {
            assert!(seen.insert(id.index()), "глиф {} повторяется", id.name());
        }
        assert_eq!(IconId::ALL.len(), 14, "глифов должно быть четырнадцать");
    }

    #[test]
    fn буфер_неба_совпадает_с_раскладкой_шейдера() {
        // Шейдер читает сцены по смещению PER_SCENE_FLOATS: если упаковка
        // разойдётся с раскладкой, кадр будет читать чужую память.
        let packed = pack_sky();
        let expected = crate::sky_data::SKIES.len() as u32 * PER_SCENE_FLOATS;
        assert_eq!(packed.len() as u32, expected, "раскладка неба разошлась");
    }

    #[test]
    fn раскладка_неба_совпадает_с_шейдером() {
        // Шейдер читает блок сцены по фиксированным смещениям. Если их
        // поменять в шейдере и забыть в Rust, кадр будет читать чужую
        // память: такое уже случалось, небо уезжало в чёрное.
        let wgsl = include_str!("shaders/sprites.wgsl");
        for needle in [
            "g.scene_offset + 1u",
            "g.scene_offset + 21u",
            "i * 30u",
            "g.scene_offset + 111u",
            "i * 25u",
        ] {
            assert!(wgsl.contains(needle), "в шейдере нет смещения {needle}");
        }
    }

    #[test]
    fn размер_Uniform_совпадает_с_шейдером() {
        // Структура Globals в WGSL: vec2, четыре float'а, четыре u32 и
        // три vec4 — с выравниванием по 16 байт это ровно 96 байт.
        let wgsl = include_str!("shaders/sprites.wgsl");
        for field in [
            "size: vec2<f32>",
            "dpr: f32",
            "time: f32",
            "mode: f32",
            "progress: f32",
            "thickness: f32",
            "glow: f32",
            "scene_offset: u32",
            "star_count: u32",
            "nebula_count: u32",
            "overlay_count: u32",
            "color: vec4<f32>",
            "color2: vec4<f32>",
            "color3: vec4<f32>",
        ] {
            assert!(wgsl.contains(field), "в шейдере нет поля {field}");
        }
        assert_eq!(UNIFORM_SIZE, 96, "размер uniform-буфера должен быть 96 байт");
    }

    #[test]
    fn номера_глифов_совпадают_с_шейдером() {
        // Порядок IconId — это номера веток в шейдере: переставили иконки
        // в списке, а в шейдере забыли, иконки поменяются местами.
        let wgsl = include_str!("shaders/sprites.wgsl");
        for (index, id) in IconId::ALL.iter().enumerate() {
            let branch = format!("if (id == {index})");
            assert!(
                wgsl.contains(&branch),
                "в шейдере нет ветки {branch} для глифа {}",
                id.name()
            );
        }
    }

    #[test]
    fn шаг_кольца_кратен_двум_процентам() {
        for step in [0u8, 1, 7, 49, 50, 51, 99, 100, 255] {
            let spec = Spec::ring(step, color(0xb8f7ff), color(0x22e1ff), color(0x1b2740));
            assert_eq!(spec.param % 2, 0, "шаг {} не кратен двум", step);
            assert!(spec.param <= 100, "шаг {} больше ста", step);
        }
    }

    #[test]
    fn ключ_различает_цвет_и_размер() {
        let base = Logical::of(&Spec::icon(IconId::Core, color(0x22e1ff)));
        let other = Logical::of(&Spec::icon(IconId::Core, color(0xff2e88)));
        assert_ne!(base, other, "разный цвет дал один ключ");

        let key = |width, height| Key {
            logical: base.clone(),
            width,
            height,
            dpr: 1,
        };
        assert_ne!(key(32, 32), key(64, 64), "разный размер дал один ключ");
        assert_ne!(key(32, 32), key(32, 64), "разный размер дал один ключ");
    }

    #[test]
    fn логический_размер_переводится_в_пиксели_устройства() {
        assert_eq!(device_px(18., 1.), 18);
        assert_eq!(device_px(18., 2.), 36);
        assert_eq!(device_px(0., 2.), 1);
        // Нулевая плотность — вырожденный кадр: он всё равно должен быть
        // хотя бы в один пиксель, иначе текстура не создастся.
        assert_eq!(device_px(18., 0.), 1);
    }
}

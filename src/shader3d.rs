//! Живой hacker-фон на WGSL: wgpu рисует сцену в offscreen-текстуру, кадр
//! забирается в `RenderImage` и показывается за интерфейсом.
//!
//! GPUI не даёт подсунуть свой WGSL в пайплайн окна, поэтому рендер идёт
//! отдельным headless-устройством wgpu (Metal на macOS, Vulkan/DX12 на
//! остальных платформах). Поток держит GPU-контекст и публикует готовые
//! BGRA-кадры; интерфейс лишь спрашивает последний. Шейдер лежит рядом:
//! `src/shaders/hacker.wgsl`.
//!
//! Сцена намеренно работает в низком разрешении (512×288): это и дешевле
//! для GPU-CPU readback, и даёт пиксельную фактуру, уместную в hacker-теме.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::{App, ImageSource, RenderImage, Window};
use image::{Frame as ImageFrame, ImageBuffer, Rgba};

/// Внутреннее разрешение шейдера. Ширина кратна 256 байтам строки (512·4),
/// поэтому readback не требует ручного снятия padding'а, но код всё равно
/// считает шаг строки универсально.
const WIDTH: u32 = 512;
const HEIGHT: u32 = 288;

/// 24 кадра в секунду: фон живой, но не конкурирует с реактором и LLM.
const FRAME_TIME: Duration = Duration::from_millis(42);

static START: Once = Once::new();
/// Общие часы сцены и интерфейса: по ним же пульсирует подсветка кнопок.
static CLOCK: OnceLock<Instant> = OnceLock::new();
static FRAME: OnceLock<Mutex<Option<Arc<RenderImage>>>> = OnceLock::new();
/// Кадр, который уже попал в sprite-atlas GPUI. Перед показом нового его
/// нужно выкинуть из атласа: иначе каждый кадр оставляет в нём плитку, и
/// память растёт на ~0,6 МБ × 24 в секунду.
static PAINTED: OnceLock<Mutex<Option<Arc<RenderImage>>>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);
static ENERGY: AtomicU32 = AtomicU32::new(0);

fn clock() -> &'static Instant {
    CLOCK.get_or_init(Instant::now)
}

/// Время сцены в секундах. Пока рендерер не запущен, часы всё равно идут —
/// от них зависит пульс кнопок.
pub fn time() -> f32 {
    clock().elapsed().as_secs_f32()
}

fn frame_slot() -> &'static Mutex<Option<Arc<RenderImage>>> {
    FRAME.get_or_init(|| Mutex::new(None))
}

fn painted_slot() -> &'static Mutex<Option<Arc<RenderImage>>> {
    PAINTED.get_or_init(|| Mutex::new(None))
}

fn latest() -> Option<Arc<RenderImage>> {
    frame_slot().lock().ok()?.clone()
}

/// Запускает фоновый рендерер один раз. Если GPU/бэкенд недоступен, поток
/// тихо завершается: интерфейс просто останется без шейдера.
pub fn start() {
    START.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("jarvis-wgsl".into())
            .spawn(|| {
                let mut renderer = match Renderer::new() {
                    Ok(renderer) => renderer,
                    Err(error) => {
                        eprintln!("⚠️  WGSL-фон недоступен: {error}");
                        return;
                    }
                };
                let mut next = Instant::now();
                loop {
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    }
                    next += FRAME_TIME;
                    if next < Instant::now() {
                        next = Instant::now() + FRAME_TIME;
                    }
                    let time = clock().elapsed().as_secs_f32();
                    let energy = ENERGY.load(Ordering::Relaxed) as f32 / 1000.0;
                    match renderer.render(time, energy) {
                        Ok(bgra) => publish(bgra),
                        Err(error) => {
                            eprintln!("⚠️  WGSL-кадр не отрисован: {error}");
                            break;
                        }
                    }
                }
            });
        if let Err(error) = spawned {
            eprintln!("⚠️  Не удалось запустить WGSL-поток: {error}");
        }
    });
}

/// 0..1 — громкость/дыхание голоса: сетка и ядро реагируют на речь.
pub fn set_energy(value: f32) {
    let milli = (value.clamp(0.0, 1.0) * 1000.0) as u32;
    ENERGY.store(milli, Ordering::Relaxed);
}

/// Номер последнего опубликованного кадра. UI сравнивает его, чтобы
/// перерисоваться только когда действительно пришёл новый кадр.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Источник картинки для `img(...)`. Пока первый кадр не готов — `None`.
pub fn source() -> ImageSource {
    start();
    ImageSource::Custom(Arc::new(|window: &mut Window, _app: &mut App| {
        let current = latest()?;
        if let Ok(mut painted) = painted_slot().lock() {
            let same = painted.as_ref().is_some_and(|old| old.id == current.id);
            if !same {
                if let Some(old) = painted.take() {
                    let _ = window.drop_image(old);
                }
                *painted = Some(current.clone());
            }
        }
        Some(Ok(current))
    }))
}

fn publish(mut bgra: Vec<u8>) {
    // wgpu отдаёт RGBA, GPUI хранит BGRA (см. core3d::bake).
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let Some(buffer) = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(WIDTH, HEIGHT, bgra) else {
        return;
    };
    let image = Arc::new(RenderImage::new(vec![ImageFrame::new(buffer)]));
    if let Ok(mut slot) = frame_slot().lock() {
        *slot = Some(image);
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

// ===========================================================================
// wgpu
// ===========================================================================

struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    row_bytes: u32,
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
            label: Some("jarvis-wgsl"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|error| format!("GPU-устройство не создано: {error}"))?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hacker.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/hacker.wgsl").into()),
        });

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hacker-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hacker-time"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hacker-bind"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hacker-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hacker-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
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

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hacker-frame"),
            size: wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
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

        let row_bytes = WIDTH * 4;
        let padded_row = row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hacker-readback"),
            size: (padded_row * HEIGHT) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            device,
            queue,
            pipeline,
            bind_group,
            uniform,
            texture,
            view,
            readback,
            row_bytes,
        })
    }

    fn render(&mut self, time: f32, energy: f32) -> Result<Vec<u8>, String> {
        let mut globals = [0u8; 16];
        globals[0..4].copy_from_slice(&time.to_le_bytes());
        globals[4..8].copy_from_slice(&energy.to_le_bytes());
        globals[8..12].copy_from_slice(&(WIDTH as f32).to_le_bytes());
        globals[12..16].copy_from_slice(&(HEIGHT as f32).to_le_bytes());
        self.queue.write_buffer(&self.uniform, 0, &globals);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("hacker-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hacker-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        let padded_row = self.row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(HEIGHT),
                },
            },
            wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = self.readback.slice(..);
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

        let mapped = slice
            .get_mapped_range()
            .map_err(|error| format!("readback не читается: {error}"))?;

        let mut pixels = Vec::with_capacity((self.row_bytes * HEIGHT) as usize);
        for row in 0..HEIGHT as usize {
            let start = row * padded_row as usize;
            pixels.extend_from_slice(&mapped[start..start + self.row_bytes as usize]);
        }
        drop(mapped);
        self.readback.unmap();
        Ok(pixels)
    }
}

/// Синхронный кадр в PNG — для превью шейдера без запуска окна.
pub fn render_preview(path: &str, time: f32) -> Result<(), String> {
    let mut renderer = Renderer::new()?;
    let rgba = renderer.render(time, 0.4)?;
    let buffer = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(WIDTH, HEIGHT, rgba)
        .ok_or_else(|| "буфер кадра не сошёлся".to_string())?;
    buffer.save(path).map_err(|error| error.to_string())
}

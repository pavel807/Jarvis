import type { AssistantState, AudioSource } from "../api/types";
import {
  CORE_STATES,
  type CoreStateParams,
  directionalWave,
  fibonacciDirection,
  hexToRgb,
  type Vec3,
} from "./math";
import { SPHERE_WGSL } from "./shaders";

export type RendererKind = "webgpu" | "canvas2d";

export interface SphereOptions {
  points?: number;
  intro?: boolean;
  onRenderer?: (kind: RendererKind) => void;
  onFps?: (fps: number) => void;
  onError?: (message: string) => void;
}

const STATE_INDEX: Record<AssistantState, number> = {
  idle: 0,
  listening: 1,
  thinking: 2,
  speaking: 3,
  paused: 4,
  error: 5,
};

const TAU = Math.PI * 2;
const CANVAS_POINTS = 1000;
const FOCAL = 2.55;
const CAMERA = 3.35;
/** Ограничение кадров: ProMotion-дисплеи не должны жечь GPU на 120 fps. */
const MAX_FPS = 60;
/** Потолок DPR: на Retina 2× точечная сфера даёт лишний fill rate. */
const MAX_DPR = 1.75;
/** Ось волны в экранном пространстве: +1 — правый край, -1 — левый. */
const WAVE_AXIS = 1;
/** Сколько шейдовых корзин в Canvas2D-фолбэке: меньше переключений fillStyle. */
const CANVAS_SHADE_BUCKETS = 10;

/** Детерминированный псевдослучайный 0..1 — тот же ряд, что в WGSL. */
function hash01(n: number): number {
  const value = Math.sin(n * 12.9898) * 43758.5453;
  return value - Math.floor(value);
}

export class SphereRenderer {
  private container: HTMLElement;
  private options: SphereOptions;
  private canvas: HTMLCanvasElement | null = null;
  private context: GPUCanvasContext | null = null;
  private device: GPUDevice | null = null;
  private pipeline: GPURenderPipeline | null = null;
  private uniformBuffer: GPUBuffer | null = null;
  private bindGroup: GPUBindGroup | null = null;
  private format: GPUTextureFormat = "bgra8unorm";
  private uniforms = new Float32Array(32);
  private ctx2d: CanvasRenderingContext2D | null = null;
  private observer: ResizeObserver | null = null;

  private kind: RendererKind | null = null;
  private width = 0;
  private height = 0;
  private dpr = 1;

  private state: AssistantState = "idle";
  private current: CoreStateParams = { ...CORE_STATES.idle };
  private target: CoreStateParams = { ...CORE_STATES.idle };
  private edge: [number, number, number] = hexToRgb(CORE_STATES.idle.edge);
  private center: [number, number, number] = hexToRgb(CORE_STATES.idle.center);
  private targetEdge = this.edge;
  private targetCenter = this.center;

  private level = 0;
  private targetLevel = 0;
  /** Импульс на слове: короткая вспышка размера и яркости. */
  private pulse = 0;
  /** Гребень, который рождается на каждом слове и уезжает влево. */
  private wordCrest = -2;
  private wordAmp = 0;
  private voiceFast = 0;
  private voiceSlow = 0;
  private lastPulseAt = 0;
  private time = 0;
  private yaw = 0.45;
  private pitch = -0.1;
  private velocityYaw = 0;
  private velocityPitch = 0;

  private introStart = 0;
  private introEnabled: boolean;
  private introDone = false;
  private reduced = false;

  private basePoints: number;
  private points: number;
  private dprCap = MAX_DPR;
  private lowFpsSeconds = 0;
  private fpsFrames = 0;
  private fpsElapsed = 0;

  /** Кэш Фибоначчи для Canvas2D: без него каждая точка пересчитывалась заново. */
  private directions: Vec3[] = [];
  private sizeVary = new Float32Array(0);
  /** Переиспользуемые буферы проекции: ноль аллокаций на кадр. */
  private projX = new Float32Array(0);
  private projY = new Float32Array(0);
  private projR = new Float32Array(0);
  private projShade = new Float32Array(0);

  private running = false;
  private raf = 0;
  private last = 0;
  private lastDraw = 0;
  private destroyed = false;
  private dirty = true;

  constructor(container: HTMLElement, options: SphereOptions = {}) {
    this.container = container;
    this.options = options;
    this.basePoints = options.points ?? 1000;
    this.points = this.basePoints;
    this.introEnabled = options.intro ?? true;
    this.introStart = performance.now();
  }

  get rendererKind(): RendererKind | null {
    return this.kind;
  }

  async init(): Promise<RendererKind> {
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(this.container);
    document.addEventListener("visibilitychange", this.handleVisibility);

    if ("gpu" in navigator && navigator.gpu) {
      try {
        await this.initWebGpu();
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        console.warn("[core] WebGPU недоступен, переключаюсь на Canvas2D:", message);
        this.options.onError?.(message);
        this.teardownGpu();
        this.initCanvas2d();
      }
    } else {
      this.options.onError?.("WebGPU не поддерживается этим WebView");
      this.initCanvas2d();
    }

    this.options.onRenderer?.(this.kind ?? "canvas2d");
    this.resize();
    this.start();
    return this.kind ?? "canvas2d";
  }

  private async initWebGpu(): Promise<void> {
    const gpu = navigator.gpu;
    const adapter = await gpu.requestAdapter({ powerPreference: "high-performance" });
    if (!adapter) throw new Error("GPU-адаптер не найден");

    const device = await adapter.requestDevice();
    this.device = device;
    device.onuncapturederror = (event) => {
      console.error("[core] WebGPU:", event.error.message);
    };
    device.lost.then((info) => {
      if (this.destroyed || info.reason === "destroyed") return;
      console.warn("[core] WebGPU device lost:", info.message);
      this.handleDeviceLoss(info.message);
    });

    const canvas = this.createCanvas();
    const context = canvas.getContext("webgpu");
    if (!context) throw new Error("Не удалось получить WebGPU-контекст");

    this.format = gpu.getPreferredCanvasFormat();
    context.configure({
      device,
      format: this.format,
      alphaMode: "premultiplied",
    });
    this.context = context;

    const module = device.createShaderModule({ code: SPHERE_WGSL });
    const info = await module.getCompilationInfo();
    const errors = info.messages.filter((message) => message.type === "error");
    if (errors.length > 0) {
      throw new Error(errors.map((message) => message.message).join("\n"));
    }

    const bindGroupLayout = device.createBindGroupLayout({
      entries: [
        {
          binding: 0,
          visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT,
          buffer: { type: "uniform" },
        },
      ],
    });

    const pipelineLayout = device.createPipelineLayout({
      bindGroupLayouts: [bindGroupLayout],
    });

    this.pipeline = device.createRenderPipeline({
      layout: pipelineLayout,
      vertex: {
        module,
        entryPoint: "vs_main",
      },
      fragment: {
        module,
        entryPoint: "fs_main",
        targets: [
          {
            format: this.format,
            // Premultiplied alpha-over: точки перекрывают друг друга,
            // как матовые шарики, без аддитивного свечения.
            blend: {
              color: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
              alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
            },
          },
        ],
      },
      primitive: { topology: "triangle-list" },
    });

    this.uniformBuffer = device.createBuffer({
      size: this.uniforms.byteLength,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });

    this.bindGroup = device.createBindGroup({
      layout: bindGroupLayout,
      entries: [{ binding: 0, resource: { buffer: this.uniformBuffer } }],
    });

    this.kind = "webgpu";
  }

  private setPointCount(count: number): void {
    const next = Math.max(400, Math.round(count));
    this.points = next;
    // WebGPU считает точки Фибоначчи на GPU — JS-кэш ему не нужен.
    if (this.kind !== "canvas2d") return;
    if (this.directions.length === next) return;
    this.directions = new Array<Vec3>(next);
    this.sizeVary = new Float32Array(next);
    this.projX = new Float32Array(next);
    this.projY = new Float32Array(next);
    this.projR = new Float32Array(next);
    this.projShade = new Float32Array(next);
    for (let i = 0; i < next; i += 1) {
      this.directions[i] = fibonacciDirection(i, next);
      this.sizeVary[i] = 0.82 + hash01(i * 11.3 + 5.7) * 0.36;
    }
  }

  private initCanvas2d(): void {
    this.teardownGpu();
    this.kind = "canvas2d";
    this.setPointCount(Math.min(CANVAS_POINTS, this.basePoints));
    const canvas = this.createCanvas();
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) {
      this.options.onError?.("Canvas2D недоступен");
      return;
    }
    this.ctx2d = ctx;
    this.resize();
  }

  private createCanvas(): HTMLCanvasElement {
    if (this.canvas) this.canvas.remove();
    const canvas = document.createElement("canvas");
    canvas.className = "core-canvas";
    canvas.setAttribute("aria-hidden", "true");
    canvas.style.cssText =
      "position:absolute;inset:0;width:100%;height:100%;display:block;pointer-events:none;";
    this.container.appendChild(canvas);
    this.canvas = canvas;
    return canvas;
  }

  private resize(): void {
    if (!this.canvas) return;
    const rect = this.container.getBoundingClientRect();
    const width = Math.max(1, Math.round(rect.width));
    const height = Math.max(1, Math.round(rect.height));
    const dpr = Math.min(window.devicePixelRatio || 1, this.dprCap);
    this.width = width;
    this.height = height;
    this.dpr = dpr;
    const pixelWidth = Math.max(1, Math.round(width * dpr));
    const pixelHeight = Math.max(1, Math.round(height * dpr));
    if (this.canvas.width !== pixelWidth || this.canvas.height !== pixelHeight) {
      this.canvas.width = pixelWidth;
      this.canvas.height = pixelHeight;
    }
    if (this.ctx2d) {
      this.ctx2d.setTransform(dpr, 0, 0, dpr, 0, 0);
    }
    this.dirty = true;
    if (this.reduced) this.drawStatic();
  }

  setState(state: AssistantState): void {
    this.state = state;
    this.target = { ...CORE_STATES[state] };
    this.targetEdge = hexToRgb(this.target.edge);
    this.targetCenter = hexToRgb(this.target.center);
    this.voiceFast = this.level;
    this.voiceSlow = this.level;
    if (state === "paused") {
      this.targetLevel = 0;
      this.target.waveAmp = 0.002;
    }
    this.dirty = true;
  }

  setLevel(level: number, source: AudioSource): void {
    if (source === "tts" && this.state !== "speaking") return;
    if (source === "mic" && this.state !== "listening" && this.state !== "idle") return;
    const scaled = this.state === "idle" ? level * 0.32 : level;
    this.targetLevel = this.state === "paused" ? 0 : Math.max(0, Math.min(1, scaled));

    // Реакция на слова: быстрая огибающая обгоняет медленную на атаке
    // слога — каждый «толчок» речи даёт отдельный импульс сфере.
    if (this.reduced || (this.state !== "listening" && this.state !== "speaking")) {
      this.voiceFast = this.targetLevel;
      this.voiceSlow = this.targetLevel;
      return;
    }
    this.voiceFast += (this.targetLevel - this.voiceFast) * 0.6;
    this.voiceSlow += (this.targetLevel - this.voiceSlow) * 0.06;
    const onset = this.voiceFast - this.voiceSlow;
    const now = performance.now();
    if (
      this.targetLevel > this.voiceFast &&
      this.targetLevel > 0.07 &&
      onset > 0.035 &&
      now - this.lastPulseAt > 100
    ) {
      this.pulseWord(Math.min(1, 0.3 + onset * 2.6));
      this.lastPulseAt = now;
    }
  }

  /** Импульс на слове/слоге: сфера на мгновение вспыхивает и дышит. */
  pulseWord(strength = 1): void {
    if (this.reduced) return;
    this.pulse = Math.min(1.2, this.pulse + strength);
    this.wordCrest = 1.12;
    this.wordAmp = Math.min(1, Math.max(this.wordAmp, strength));
  }

  setReducedMotion(reduced: boolean): void {
    this.reduced = reduced;
    if (reduced) {
      this.targetLevel = 0;
      this.level = 0;
      this.pulse = 0;
      this.wordCrest = -2;
      this.wordAmp = 0;
      this.voiceFast = 0;
      this.voiceSlow = 0;
      this.velocityYaw = 0;
      this.velocityPitch = 0;
      this.drawStatic();
    } else {
      this.last = performance.now();
    }
  }

  dragBy(dx: number, dy: number): void {
    this.rotateBy(dx * 0.0055, dy * 0.0045);
  }

  /** Поворот по явным углам: мышь, трекпад и стрелки клавиатуры. */
  rotateBy(deltaYaw: number, deltaPitch: number): void {
    this.yaw += deltaYaw;
    this.pitch = Math.max(-0.75, Math.min(0.75, this.pitch + deltaPitch));
    this.dirty = true;
  }

  endDrag(velocityX: number, velocityY: number): void {
    this.velocityYaw = Math.max(-2.4, Math.min(2.4, velocityX * 0.32));
    this.velocityPitch = Math.max(-1.4, Math.min(1.4, velocityY * 0.2));
  }

  replayIntro(): void {
    this.introEnabled = true;
    this.introDone = false;
    this.introStart = performance.now();
  }

  skipIntro(): void {
    this.introDone = true;
  }

  private drawStatic(): void {
    this.dirty = false;
    // При reduced-motion состояние меняется мгновенно, без интерполяции:
    // update(0) не сдвинул бы current к target.
    this.current = { ...this.target };
    this.edge = [this.targetEdge[0], this.targetEdge[1], this.targetEdge[2]];
    this.center = [this.targetCenter[0], this.targetCenter[1], this.targetCenter[2]];
    this.level = this.reduced ? 0 : this.targetLevel;
    this.update(0, performance.now());
    this.draw(performance.now());
  }

  private start(): void {
    if (this.running || this.destroyed) return;
    this.running = true;
    this.last = performance.now();
    this.raf = requestAnimationFrame(this.frame);
  }

  private stop(): void {
    this.running = false;
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
  }

  private frame = (now: number): void => {
    if (!this.running || this.destroyed) return;

    if (this.reduced) {
      if (this.dirty) this.drawStatic();
      this.raf = requestAnimationFrame(this.frame);
      return;
    }

    // Не рендерим чаще MAX_FPS: на 120 Гц это ровно вдвое меньше работы
    // GPU без видимой разницы для медленно вращающейся сферы.
    if (now - this.lastDraw < 1000 / MAX_FPS - 1) {
      this.raf = requestAnimationFrame(this.frame);
      return;
    }

    const rawDt = Math.max(0.001, (now - this.last) / 1000);
    const dt = Math.min(0.05, rawDt);
    this.last = now;
    this.lastDraw = now;

    this.update(dt, now);
    this.draw(now);
    // Для замера FPS берём реальный интервал, а не сглаженный dt.
    this.measure(rawDt);
    this.raf = requestAnimationFrame(this.frame);
  };

  private update(dt: number, now: number): void {
    if (this.introEnabled && !this.introDone) {
      if (now - this.introStart >= 2400) this.introDone = true;
    }

    const attack = 1 - Math.exp(-dt / 0.08);
    const release = 1 - Math.exp(-dt / 0.35);
    this.level += (this.targetLevel - this.level) * (this.targetLevel > this.level ? attack : release);
    this.pulse *= Math.exp(-dt / 0.17);
    if (this.pulse < 0.002) this.pulse = 0;
    // Гребень слова проходит сферу примерно за 0.5 с и гаснет.
    if (this.wordAmp > 0) {
      this.wordCrest -= dt * 4.6;
      this.wordAmp *= Math.exp(-dt / 0.42);
      if (this.wordCrest < -1.2 || this.wordAmp < 0.02) {
        this.wordCrest = -2;
        this.wordAmp = 0;
      }
    }

    const ease = 1 - Math.exp(-dt / 0.26);
    const a = this.current;
    const b = this.target;
    a.radius += (b.radius - a.radius) * ease;
    a.breathing += (b.breathing - a.breathing) * ease;
    a.waveAmp += (b.waveAmp - a.waveAmp) * ease;
    a.waveFreq += (b.waveFreq - a.waveFreq) * ease;
    a.waveSpeed += (b.waveSpeed - a.waveSpeed) * ease;
    a.waveDecay += (b.waveDecay - a.waveDecay) * ease;
    a.pointSize += (b.pointSize - a.pointSize) * ease;
    a.glow += (b.glow - a.glow) * ease;
    a.spin += (b.spin - a.spin) * ease;

    this.edge = [
      this.edge[0] + (this.targetEdge[0] - this.edge[0]) * ease,
      this.edge[1] + (this.targetEdge[1] - this.edge[1]) * ease,
      this.edge[2] + (this.targetEdge[2] - this.edge[2]) * ease,
    ];
    this.center = [
      this.center[0] + (this.targetCenter[0] - this.center[0]) * ease,
      this.center[1] + (this.targetCenter[1] - this.center[1]) * ease,
      this.center[2] + (this.targetCenter[2] - this.center[2]) * ease,
    ];

    const spin = this.state === "paused" ? 0 : a.spin;
    this.yaw += (spin + this.velocityYaw) * dt;
    this.pitch = Math.max(-0.75, Math.min(0.75, this.pitch + this.velocityPitch * dt));
    const damping = Math.exp(-dt * 3.4);
    this.velocityYaw *= damping;
    this.velocityPitch *= damping;

    this.time += dt * (this.state === "paused" ? 0.12 : 1);
  }

  private introValue(now: number): number {
    if (!this.introEnabled || this.reduced) return 1;
    if (this.introDone) return 1;
    return Math.max(0, Math.min(1, (now - this.introStart) / 2400));
  }

  private draw(now: number): void {
    if (this.kind === "webgpu") this.drawWebGpu(now);
    else if (this.kind === "canvas2d") this.drawCanvas(now);
  }

  private drawWebGpu(now: number): void {
    const device = this.device;
    const context = this.context;
    const pipeline = this.pipeline;
    const uniformBuffer = this.uniformBuffer;
    const bindGroup = this.bindGroup;
    if (!device || !context || !pipeline || !uniformBuffer || !bindGroup) return;
    if (this.width <= 0 || this.height <= 0) return;

    const u = this.uniforms;
    const pointScale = (this.height / 420) * this.dpr;
    u[0] = this.width * this.dpr;
    u[1] = this.height * this.dpr;
    u[2] = this.time;
    u[3] = this.level;
    u[4] = this.introValue(now);
    u[5] = STATE_INDEX[this.state];
    u[6] = this.yaw;
    u[7] = this.pitch;
    u[8] = this.current.waveFreq;
    u[9] = this.current.waveSpeed;
    u[10] = this.current.waveAmp;
    u[11] = this.current.waveDecay;
    u[12] = this.current.breathing;
    u[13] = this.current.radius;
    u[14] = this.current.pointSize * pointScale;
    u[15] = this.current.glow;
    u[16] = this.edge[0];
    u[17] = this.edge[1];
    u[18] = this.edge[2];
    u[19] = 1;
    u[20] = this.center[0];
    u[21] = this.center[1];
    u[22] = this.center[2];
    u[23] = 1;
    // Ось волны: +X экранного пространства. Гребень едет к -X (влево).
    u[24] = WAVE_AXIS;
    u[25] = 0;
    u[26] = 0;
    u[27] = this.wordAmp;
    u[28] = this.points;
    u[29] = this.reduced ? 1 : 0;
    u[30] = this.pulse;
    u[31] = this.wordCrest;

    device.queue.writeBuffer(uniformBuffer, 0, u);

    let view: GPUTextureView;
    try {
      view = context.getCurrentTexture().createView();
    } catch {
      return;
    }

    const encoder = device.createCommandEncoder();
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view,
          clearValue: { r: 0, g: 0, b: 0, a: 0 },
          loadOp: "clear",
          storeOp: "store",
        },
      ],
    });
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, bindGroup);
    pass.draw(6, this.points);
    pass.end();
    device.queue.submit([encoder.finish()]);
  }

  private drawCanvas(now: number): void {
    const ctx = this.ctx2d;
    if (!ctx || this.width <= 0 || this.height <= 0) return;

    const width = this.width;
    const height = this.height;
    const aspect = width / Math.max(1, height);
    const level = this.reduced ? 0 : this.level;
    const pulse = this.reduced ? 0 : this.pulse;
    const wordAmp = this.reduced ? 0 : this.wordAmp;
    const wordCrest = this.wordCrest;
    const time = this.reduced ? 0 : this.time;
    const count = this.points;
    const scale = height / 420;
    const yaw = this.yaw;
    const pitch = this.pitch;
    const edge = this.edge;
    const center = this.center;
    const params = this.current;
    const dirs = this.directions;
    const vary = this.sizeVary;
    const px = this.projX;
    const py = this.projY;
    const pr = this.projR;
    const ps = this.projShade;
    const cy = Math.cos(yaw);
    const sy = Math.sin(yaw);
    const cp = Math.cos(pitch);
    const sp = Math.sin(pitch);

    ctx.clearRect(0, 0, width, height);

    // Первый проход: проекция и сортировка по шейду. Второй — отрисовка
    // одной пачкой на корзину, чтобы не менять fillStyle на каждую точку.
    // Корзины идут от дальних к ближним, поэтому source-over даёт плотные
    // матовые точки без аддитивного свечения.
    for (let i = 0; i < count; i += 1) {
      const dir = dirs[i];
      // Поворот вписан в цикл вручную: rotateDirection() создавал бы
      // объект на каждую точку кадра.
      const dx = dir.x * cy + dir.z * sy;
      const dz = -dir.x * sy + dir.z * cy;
      const ux = dx;
      const uy = dir.y * cp - dz * sp;
      const uz = dir.y * sp + dz * cp;

      const wave = directionalWave(ux * WAVE_AXIS, time, params, level) * (1 + pulse * 1.15);
      // Отдельный гребень слова: рождается справа и уезжает влево.
      let wordBand = 0;
      if (wordAmp > 0) {
        const wd = (ux * WAVE_AXIS - wordCrest) * 7;
        wordBand = Math.exp(-(wd * wd)) * wordAmp;
      }
      const radius = params.radius * (1 + wave + wordBand * 0.02 + params.breathing * level + pulse * 0.02);
      const rx = ux * radius;
      const ry = uy * radius;
      const rz = uz * radius;
      const depth = CAMERA - rz;
      if (depth <= 0.2) {
        ps[i] = -1;
        continue;
      }
      const shade = Math.max(0, Math.min(1, (rz / radius) * 0.5 + 0.5));
      const x = width / 2 + ((rx * FOCAL) / aspect / depth) * (width / 2);
      const y = height / 2 - ((ry * FOCAL) / depth) * (height / 2);
      if (x < -12 || x > width + 12 || y < -12 || y > height + 12) {
        ps[i] = -1;
        continue;
      }
      px[i] = x;
      py[i] = y;
      pr[i] = Math.max(1, params.pointSize * scale * vary[i] * (0.7 + shade * 0.75) * (1 + pulse * 0.24 + wordBand * 0.3));
      ps[i] = shade;
    }

    for (let bucket = 0; bucket < CANVAS_SHADE_BUCKETS; bucket += 1) {
      const lo = bucket / CANVAS_SHADE_BUCKETS;
      const hi = (bucket + 1) / CANVAS_SHADE_BUCKETS;
      const shade = (bucket + 0.5) / CANVAS_SHADE_BUCKETS;
      const mix = Math.pow(shade, 1.45);
      const r = Math.round((edge[0] + (center[0] - edge[0]) * mix) * 255);
      const g = Math.round((edge[1] + (center[1] - edge[1]) * mix) * 255);
      const b = Math.round((edge[2] + (center[2] - edge[2]) * mix) * 255);
      const alpha = Math.min(0.98, 0.9 + shade * 0.08);
      let opened = false;

      for (let i = 0; i < count; i += 1) {
        const s = ps[i];
        if (s < lo || s >= hi) continue;
        if (!opened) {
          ctx.beginPath();
          opened = true;
        }
        ctx.moveTo(px[i] + pr[i], py[i]);
        ctx.arc(px[i], py[i], pr[i], 0, TAU);
      }

      if (opened) {
        ctx.fillStyle = `rgba(${r}, ${g}, ${b}, ${alpha.toFixed(3)})`;
        ctx.fill();
      }
    }
  }

  private measure(dt: number): void {
    this.fpsFrames += 1;
    this.fpsElapsed += dt;
    if (this.fpsElapsed < 1) return;

    const fps = this.fpsFrames / this.fpsElapsed;
    this.options.onFps?.(fps);
    this.fpsFrames = 0;
    this.fpsElapsed = 0;

    if (this.destroyed || this.reduced) return;
    if (fps < 45) {
      this.lowFpsSeconds += 1;
    } else {
      this.lowFpsSeconds = 0;
    }
    if (this.lowFpsSeconds < 3) return;

    // Сначала снижаем DPR (дешевле всего), и только потом число точек.
    this.lowFpsSeconds = 0;
    if (this.dprCap > 1.25) {
      this.dprCap = Math.max(1.25, this.dprCap - 0.25);
      this.resize();
      return;
    }
    const floor = this.kind === "canvas2d" ? 600 : 700;
    if (this.points > floor) {
      this.setPointCount(Math.max(floor, Math.round(this.points * 0.78)));
    }
  }

  private handleDeviceLoss(message: string): void {
    if (this.destroyed) return;
    this.options.onError?.(message);
    this.stop();
    this.teardownGpu();
    this.initCanvas2d();
    this.options.onRenderer?.("canvas2d");
    this.start();
  }

  private teardownGpu(): void {
    this.context = null;
    this.pipeline = null;
    this.uniformBuffer = null;
    this.bindGroup = null;
    this.device?.destroy();
    this.device = null;
    this.ctx2d = null;
    if (this.canvas) {
      this.canvas.remove();
      this.canvas = null;
    }
  }

  private handleVisibility = (): void => {
    if (document.hidden) {
      this.stop();
    } else if (!this.destroyed) {
      this.start();
    }
  };

  destroy(): void {
    this.destroyed = true;
    this.stop();
    this.observer?.disconnect();
    document.removeEventListener("visibilitychange", this.handleVisibility);
    this.teardownGpu();
  }
}

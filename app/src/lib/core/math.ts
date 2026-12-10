import type { AssistantState } from "../api/types";

export interface CoreStateParams {
  radius: number;
  breathing: number;
  waveAmp: number;
  waveFreq: number;
  waveSpeed: number;
  waveDecay: number;
  pointSize: number;
  glow: number;
  spin: number;
  edge: string;
  center: string;
}

/**
 * Пресеты состояний. Точек всего 1000, поэтому каждая точка крупная;
 * волна — не радиальная рябь, а гребень, который идёт по сфере справа
 * налево. На каждом слове поверх общей волны рождается отдельный гребень.
 */
export const CORE_STATES: Record<AssistantState, CoreStateParams> = {
  idle: {
    radius: 1,
    breathing: 0.02,
    waveAmp: 0.01,
    waveFreq: 2.8,
    waveSpeed: 0.5,
    waveDecay: 1.1,
    pointSize: 4.3,
    glow: 0.92,
    spin: 0.035,
    edge: "#2a64c8",
    center: "#dbe9ff",
  },
  listening: {
    radius: 1,
    breathing: 0.075,
    waveAmp: 0.05,
    waveFreq: 3.6,
    waveSpeed: 1.5,
    waveDecay: 0.85,
    pointSize: 4.7,
    glow: 0.98,
    spin: 0.015,
    edge: "#4d8dff",
    center: "#ffffff",
  },
  thinking: {
    radius: 0.955,
    breathing: 0.012,
    waveAmp: 0.014,
    waveFreq: 5.2,
    waveSpeed: 2.4,
    waveDecay: 1.6,
    pointSize: 4,
    glow: 0.86,
    spin: 0.16,
    edge: "#38bdf8",
    center: "#e0f2fe",
  },
  speaking: {
    radius: 1,
    breathing: 0.085,
    waveAmp: 0.08,
    waveFreq: 3.1,
    waveSpeed: 1.7,
    waveDecay: 0.95,
    pointSize: 4.9,
    glow: 1.04,
    spin: 0.028,
    edge: "#9cc4ff",
    center: "#ffffff",
  },
  paused: {
    radius: 0.985,
    breathing: 0.004,
    waveAmp: 0.003,
    waveFreq: 2,
    waveSpeed: 0.12,
    waveDecay: 1.6,
    pointSize: 3.7,
    glow: 0.55,
    spin: 0,
    edge: "#24466f",
    center: "#7f93b2",
  },
  error: {
    radius: 0.99,
    breathing: 0.012,
    waveAmp: 0.02,
    waveFreq: 4.4,
    waveSpeed: 1.2,
    waveDecay: 1.3,
    pointSize: 4.3,
    glow: 0.8,
    spin: 0.06,
    edge: "#ff6b7a",
    center: "#ffd9dc",
  },
};

export const GOLDEN_ANGLE = 2.399963229728653;

export interface Vec3 {
  x: number;
  y: number;
  z: number;
}

export function fibonacciDirection(index: number, count: number): Vec3 {
  const y = 1 - (2 * (index + 0.5)) / count;
  const radial = Math.sqrt(Math.max(0, 1 - y * y));
  const phi = index * GOLDEN_ANGLE;
  return {
    x: Math.cos(phi) * radial,
    y,
    z: Math.sin(phi) * radial,
  };
}

/**
 * Направленная волна: `axis` — проекция точки на ось волны (-1..1).
 * Фаза растёт вместе со временем, поэтому гребень едет к -axis, то есть
 * к левому краю сферы. Формула повторяется один в один в WGSL-шейдере,
 * иначе Canvas2D-фолбэк и WebGPU разойдутся по фазе.
 */
export function directionalWave(
  axis: number,
  time: number,
  params: CoreStateParams,
  level: number,
): number {
  const phase = axis * params.waveFreq + time * params.waveSpeed;
  const ripple = Math.sin(phase) * 0.45 + Math.sin(phase * 1.7 + 1.7) * 0.2;

  const cycle = ((time * params.waveSpeed * 0.14) % 1 + 1) % 1;
  const crest = 1 - cycle * 2;
  const delta = (axis - crest) * 3.4;
  const band = Math.exp(-(delta * delta));
  const falloff = 1 - smoothstep(0.94, 1, Math.abs(axis));

  return (ripple * 0.45 + band * 0.95) * falloff * params.waveAmp * level;
}

export function smoothstep(edge0: number, edge1: number, value: number): number {
  const t = Math.min(1, Math.max(0, (value - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

export function rotateDirection(direction: Vec3, yaw: number, pitch: number): Vec3 {
  const cy = Math.cos(yaw);
  const sy = Math.sin(yaw);
  const x1 = direction.x * cy + direction.z * sy;
  const z1 = -direction.x * sy + direction.z * cy;
  const cp = Math.cos(pitch);
  const sp = Math.sin(pitch);
  return {
    x: x1,
    y: direction.y * cp - z1 * sp,
    z: direction.y * sp + z1 * cp,
  };
}

export function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  const full =
    clean.length === 3
      ? clean
          .split("")
          .map((char) => char + char)
          .join("")
      : clean.padEnd(6, "0");
  const value = Number.parseInt(full.slice(0, 6), 16);
  return [((value >> 16) & 255) / 255, ((value >> 8) & 255) / 255, (value & 255) / 255];
}

export function rgba(hex: string, alpha: number): string {
  const [r, g, b] = hexToRgb(hex);
  return `rgba(${Math.round(r * 255)}, ${Math.round(g * 255)}, ${Math.round(b * 255)}, ${alpha})`;
}

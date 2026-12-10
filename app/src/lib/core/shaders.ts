/**
 * Точечная сфера на WebGPU.
 *
 * Один draw call: 6 вершин квада × N инстансов. Направление каждой точки
 * вычисляется из instance_index (сфера Фибоначчи), поэтому вершинный буфер
 * не нужен. Волна — не радиальная рябь: гребень идёт по сфере справа
 * налево (ось волны лежит в экранной плоскости), а радиус дышит от уровня
 * звука. Формула волны совпадает с directionalWave() в math.ts.
 */
export const SPHERE_WGSL = /* wgsl */ `
struct Uniforms {
  res: vec2f,
  time: f32,
  level: f32,

  intro: f32,
  state: f32,
  yaw: f32,
  pitch: f32,

  wave_freq: f32,
  wave_speed: f32,
  wave_amp: f32,
  wave_decay: f32,

  breathing: f32,
  radius: f32,
  point_size: f32,
  glow: f32,

  edge: vec4f,
  center: vec4f,
  origin: vec4f,
  counts: vec4f,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VSOut {
  @builtin(position) clip: vec4f,
  @location(0) uv: vec2f,
  @location(1) shade: f32,
  @location(2) crest: f32,
};

fn rot_y(p: vec3f, a: f32) -> vec3f {
  let c = cos(a);
  let s = sin(a);
  return vec3f(c * p.x + s * p.z, p.y, -s * p.x + c * p.z);
}

fn rot_x(p: vec3f, a: f32) -> vec3f {
  let c = cos(a);
  let s = sin(a);
  return vec3f(p.x, c * p.y - s * p.z, s * p.y + c * p.z);
}

fn hash(n: f32) -> f32 {
  return fract(sin(n * 12.9898) * 43758.5453);
}

fn ease_out(t: f32) -> f32 {
  let f = 1.0 - clamp(t, 0.0, 1.0);
  return 1.0 - f * f * f;
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VSOut {
  var corners = array<vec2f, 6>(
    vec2f(-1.0, -1.0),
    vec2f(1.0, -1.0),
    vec2f(-1.0, 1.0),
    vec2f(-1.0, 1.0),
    vec2f(1.0, -1.0),
    vec2f(1.0, 1.0)
  );
  let corner = corners[vi];
  let count = max(u.counts.x, 1.0);
  let n = f32(ii);

  let y = 1.0 - 2.0 * (n + 0.5) / count;
  let radial = sqrt(max(0.0, 1.0 - y * y));
  let phi = n * 2.399963229728653;
  let lattice = vec3f(cos(phi) * radial, y, sin(phi) * radial);
  let jitter = vec3f(
    hash(n * 3.13 + 0.2) - 0.5,
    hash(n * 7.71 + 1.7) - 0.5,
    hash(n * 5.37 + 3.1) - 0.5
  );
  let dir = normalize(lattice + jitter * 0.035);

  // Сначала поворачиваем единичное направление: ось волны должна быть
  // привязана к экрану, а не к вращающейся системе координат сферы.
  let unit = rot_x(rot_y(dir, u.yaw), u.pitch);
  let axis = clamp(dot(unit, normalize(u.origin.xyz)), -1.0, 1.0);
  let pulse = clamp(u.counts.z, 0.0, 2.0);

  let phase = axis * u.wave_freq + u.time * u.wave_speed;
  let ripple = sin(phase) * 0.45 + sin(phase * 1.7 + 1.7) * 0.2;
  let cycle = fract(u.time * u.wave_speed * 0.14);
  let crest_x = 1.0 - cycle * 2.0;
  let delta = (axis - crest_x) * 3.4;
  let band = exp(-delta * delta);
  // Гасим волну только у самого силуэта, иначе гребень исчезает на краях.
  let falloff = 1.0 - smoothstep(0.94, 1.0, abs(axis));
  // var, а не let: волну дальше умножают и прибавляют, а WGSL запрещает
  // менять let — иначе модуль шейдера не собирается и WebGPU не запускается.
  var wave = (ripple * 0.45 + band * 0.95) * falloff * u.wave_amp * u.level;
  // Импульс слова усиливает гребень и слегка раздувает сферу.
  wave *= 1.0 + pulse * 1.15;
  // Гребень конкретного слова: рождается справа и уезжает влево.
  let word_delta = (axis - u.counts.w) * 7.0;
  let word_band = exp(-word_delta * word_delta) * u.origin.w;
  wave += word_band * 0.02;

  let shimmer = (hash(n * 0.731 + 2.1) - 0.5) * 0.006
    * (0.2 + u.level) * sin(u.time * 1.6 + n * 0.11);
  let radius = u.radius * (1.0 + wave + shimmer + u.breathing * u.level + pulse * 0.02);

  let intro_t = ease_out((u.intro - hash(n * 1.37 + 4.2) * 0.4) / 0.6);
  let dust = vec3f(
    hash(n * 3.13 + 0.2) * 2.0 - 1.0,
    hash(n * 7.71 + 1.7) * 2.0 - 1.0,
    hash(n * 5.37 + 3.1) * 2.0 - 1.0
  ) * 2.35;

  let sphere_pos = unit * radius;
  let dust_rot = rot_x(rot_y(dust, u.yaw), u.pitch);
  let rotated = mix(dust_rot, sphere_pos, intro_t);
  let shade = clamp(rotated.z / max(0.35, length(rotated)), -1.0, 1.0) * 0.5 + 0.5;

  let camera = 3.35;
  let w = camera - rotated.z;
  let focal = 2.55;
  let aspect = max(0.2, u.res.x / max(1.0, u.res.y));
  let ndc = vec2f(rotated.x * focal / aspect, rotated.y * focal) / max(0.1, w);
  let size_vary = 0.82 + hash(n * 11.3 + 5.7) * 0.36;
  let px = u.point_size * size_vary * (0.6 + shade * 1.0) * (camera / max(0.1, w)) * (1.0 + pulse * 0.24 + word_band * 0.3);
  let size = vec2f(px / u.res.x, px / u.res.y) * 2.0;

  let crest = clamp(wave / max(0.0001, u.wave_amp * u.level) + pulse * 0.35 + word_band * 0.7, 0.0, 2.0);

  var out: VSOut;
  out.clip = vec4f((ndc + corner * size) * w, 0.0, w);
  out.uv = corner;
  out.shade = shade;
  out.crest = crest;
  return out;
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4f {
  let d = length(in.uv);
  if (d >= 1.0) {
    discard;
  }
  // Матовая точка: плотный центр и узкая кромка сглаживания вместо
  // мягкого ореола. Сфера больше не светится и не «размывается».
  let core = 1.0 - smoothstep(0.86, 1.0, d);
  let shade = clamp(in.shade, 0.0, 1.0);

  var color = mix(u.edge.rgb, u.center.rgb, pow(shade, 1.45));
  color = mix(color, u.center.rgb, min(0.45, in.crest * 0.45));

  // Яркость отвечает за глубину, непрозрачность остаётся почти единой:
  // точки перекрывают друг друга, а не складываются аддитивно.
  let energy = (0.58 + shade * 0.42) * u.glow;
  let alpha = core * (0.9 + shade * 0.1);
  let pulse = clamp(u.counts.z, 0.0, 2.0);

  let rgb = color * energy * (1.0 + in.crest * 0.18 + pulse * 0.05);
  return vec4f(rgb * alpha, alpha);
}
`;

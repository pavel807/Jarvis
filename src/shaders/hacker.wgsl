// J.A.R.V.I.S. — hacker hologram scene.
//
// A single fullscreen pass down a neon server corridor: a receding grid floor,
// two walls of server racks with blinking status LEDs, and a glowing data gate
// at the vanishing point. The palette is the phosphor green of the interface,
// with rare amber status lights so the scene does not read as a flat wash.
//
// Uniform layout (16 bytes):
//   time   — seconds since start
//   energy — 0..1 voice/audio energy, makes the grid and gate breathe
//   width  — render target width in pixels
//   height — render target height in pixels

struct Globals {
    time: f32,
    energy: f32,
    width: f32,
    height: f32,
};

@group(0) @binding(0) var<uniform> g: Globals;

const PI: f32 = 3.14159265359;
const PHOSPHOR: vec3<f32> = vec3<f32>(0.16, 1.0, 0.42);
const ICE: vec3<f32> = vec3<f32>(0.70, 1.0, 0.86);
const AMBER: vec3<f32> = vec3<f32>(1.0, 0.55, 0.10);
const INK: vec3<f32> = vec3<f32>(0.004, 0.014, 0.009);

const WALL_X: f32 = 3.05;
const CEIL_Y: f32 = 5.0;
const GATE_Z: f32 = 26.0;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn hash11(x: f32) -> f32 {
    return fract(sin(x * 127.1 + 311.7) * 43758.5453);
}

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    q = q + dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn line_mask(distance_to_line: f32, width: f32) -> f32 {
    // Hard, antialiased 1-pixel line around zero.
    return 1.0 - smoothstep(0.0, max(width, 0.0015), abs(distance_to_line));
}

// ---------------------------------------------------------------------------
// Scene
// ---------------------------------------------------------------------------

// Infinite floor at y = 0 with a major/minor grid, a travelling scan pulse
// and glowing strips where the corridor walls meet the floor.
fn floor_scene(ro: vec3<f32>, rd: vec3<f32>, t: f32, energy: f32) -> vec3<f32> {
    if (rd.y > -0.0015) {
        return vec3<f32>(0.0);
    }
    let dist = -ro.y / rd.y;
    if (dist < 0.0 || dist > 120.0) {
        return vec3<f32>(0.0);
    }
    let p = ro + rd * dist;
    let fade = exp(-dist * 0.060);
    // Outside the corridor there is no floor, only void.
    let inside = 1.0 - smoothstep(WALL_X - 0.35, WALL_X + 0.25, abs(p.x));
    if (inside < 0.002) {
        return vec3<f32>(0.0);
    }

    // Minor cells every unit, major cells every five units.
    let minor = min(abs(fract(p.x) - 0.5), abs(fract(p.z) - 0.5));
    let major = min(abs(fract(p.x * 0.2) - 0.5), abs(fract(p.z * 0.2) - 0.5));
    let aa = fwidth(p.x) * 1.4 + 0.008;
    let minor_line = 1.0 - smoothstep(0.0, aa * 0.55, minor);
    let major_line = 1.0 - smoothstep(0.0, aa * 0.95, major);

    // Scan pulse running away from the camera.
    let sweep = 0.5 + 0.5 * sin(p.z * 0.42 - t * 2.1 + sin(p.x * 0.27) * 1.6);
    let pulse = exp(-pow(fract(p.z * 0.045 - t * 0.11) * 2.0 - 1.0, 2.0) * 9.0);

    var color = PHOSPHOR * (minor_line * 0.26 + major_line * 0.82) * fade;
    color = color * (0.55 + 0.45 * sweep);
    color = color + PHOSPHOR * pulse * fade * (0.16 + energy * 0.20);

    // Dashed aisle line down the middle of the corridor.
    let aisle = line_mask(p.x, aa * 0.75);
    let dash = step(0.55, fract(p.z * 0.55 - t * 0.55));
    color = color + ICE * aisle * dash * fade * 0.24;

    // Phosphor glow where wall meets floor.
    let base = exp(-abs(abs(p.x) - WALL_X) * 5.5) * fade;
    color = color + PHOSPHOR * base * 0.15;

    // Faint cyan haze near the horizon.
    color = color + ICE * exp(-dist * 0.035) * 0.018;
    return color * inside;
}

// One wall of server racks. `side` is -1 for the left wall, +1 for the right.
fn wall_scene(ro: vec3<f32>, rd: vec3<f32>, t: f32, side: f32, energy: f32) -> vec3<f32> {
    if (abs(rd.x) < 0.0001) {
        return vec3<f32>(0.0);
    }
    let plane = side * WALL_X;
    let dist = (plane - ro.x) / rd.x;
    if (dist < 0.0 || dist > 90.0) {
        return vec3<f32>(0.0);
    }
    let p = ro + rd * dist;
    if (p.y < 0.0 || p.y > CEIL_Y + 0.6 || p.z < -2.0) {
        return vec3<f32>(0.0);
    }

    let fade = exp(-dist * 0.052);
    let top = 1.0 - smoothstep(CEIL_Y - 0.5, CEIL_Y + 0.5, p.y);

    // Rack cells: 1.45 m wide, 0.92 m tall, with a narrow seam between them.
    let cell_w = 1.45;
    let cell_h = 0.92;
    let pz = p.z / cell_w;
    let py = (p.y - 0.22) / cell_h;
    let cell = vec2<f32>(floor(pz), floor(py));
    let f = vec2<f32>(fract(pz), fract(py));
    let edge = min(min(f.x, 1.0 - f.x) * cell_w, min(f.y, 1.0 - f.y) * cell_h);
    let edge_aa = fwidth(edge) * 1.2 + 0.012;
    let face = smoothstep(edge_aa * 0.5, edge_aa * 2.0, edge);
    let frame = 1.0 - smoothstep(0.0, edge_aa, edge);

    // Panel body: dark glass with a faint vertical sheen.
    let sheen = mix(0.030, 0.075, 1.0 - f.y);
    var color = mix(INK, PHOSPHOR * sheen, face);

    // Panel frame and mounting screws in the corners.
    color = color + PHOSPHOR * frame * 0.55;
    let corner = min(min(f.x, 1.0 - f.x), min(f.y, 1.0 - f.y));
    let screw = 1.0 - smoothstep(0.020, 0.038, abs(corner - 0.055));
    color = color + ICE * screw * face * 0.18;

    // Status LEDs: a column of four cells on the right side of each panel.
    let led_uv = vec2<f32>(f.x, fract(f.y * 7.0));
    let led_cell = floor(vec2<f32>(f.x * 5.0, f.y * 7.0));
    let led_dot = 1.0 - smoothstep(0.10, 0.20, length(led_uv - vec2<f32>(0.5)));
    let led_on = step(0.42, hash21(led_cell + cell * 7.3));
    let blink_rate = 1.3 + hash21(cell + 2.1) * 3.7;
    let blink = step(0.30, hash11(led_cell.x * 13.0 + led_cell.y * 7.0 + floor(t * blink_rate) * 3.1));
    let led_tint = mix(PHOSPHOR, AMBER, step(0.88, hash21(led_cell + cell * 3.7)));
    let led_fade = face * step(0.62, f.x);
    color = color + led_tint * led_dot * led_on * blink * led_fade * (0.9 + energy * 0.5);

    // Vent slits on the left half of every panel.
    let vent = step(0.70, fract(f.y * 22.0)) * (1.0 - smoothstep(0.0, 0.06, f.x)) * step(f.x, 0.45);
    color = color + PHOSPHOR * vent * face * 0.22;

    // Scrolling columns of hex glyphs, like a rack activity log.
    let glyph_uv = vec2<f32>(floor(f.x * 9.0), floor(f.y * 12.0 - t * 1.6));
    let glyph = step(0.955, hash21(glyph_uv + cell * 5.1));
    color = color + ICE * glyph * face * 0.45;

    // Vertical neon strip every four panels, plus a warm cable channel.
    let seam = abs(fract(p.z / (cell_w * 4.0) + 0.5) - 0.5) * cell_w * 4.0;
    color = color + PHOSPHOR * line_mask(seam, fwidth(seam) * 1.2 + 0.020) * 0.85;
    let cable = abs(fract(p.z / 11.0 + 0.31) - 0.5) * 11.0;
    color = color + AMBER * line_mask(cable, fwidth(cable) * 1.1 + 0.012) * 0.20;

    // Distance fog and a soft glow above the racks.
    color = color * fade * top;
    color = color + PHOSPHOR * fade * top * 0.012;
    return color;
}

// The data gate at the end of the corridor: a bright core behind three
// slow-spinning segmented rings.
fn gate_scene(ro: vec3<f32>, rd: vec3<f32>, t: f32, energy: f32) -> vec3<f32> {
    if (abs(rd.z) < 0.0001) {
        return vec3<f32>(0.0);
    }
    let dist = (GATE_Z - ro.z) / rd.z;
    if (dist < 0.0) {
        return vec3<f32>(0.0);
    }
    let p = ro + rd * dist;
    let c = vec2<f32>(0.0, 2.30);
    let d = length(p.xy - c);
    let fade = exp(-dist * 0.030) * (1.0 - smoothstep(3.8, 7.0, d));

    let core = exp(-d * d * 4.5) * (0.45 + energy * 0.8);
    var color = ICE * core * 0.75;

    // Three segmented rings, each spinning at its own speed.
    for (var i = 0u; i < 3u; i = i + 1u) {
        let radius = 1.02 + f32(i) * 0.42;
        let ring = exp(-pow((d - radius) * 22.0, 2.0));
        let angle = atan2(p.y - c.y, p.x - c.x);
        let segments = 5.0 + f32(i) * 3.0;
        let spin = t * (0.45 + f32(i) * 0.31) * select(-1.0, 1.0, (i % 2u) == 0u);
        let arc = smoothstep(-0.25, 0.30, sin(angle * segments + spin));
        let tint = mix(PHOSPHOR, ICE, f32(i) * 0.35);
        color = color + tint * ring * (0.30 + 0.70 * arc) * 0.80;
    }

    // Vertical light shaft rising from the gate.
    let shaft = exp(-abs(p.x) * 18.0) * (1.0 - smoothstep(0.0, 4.0, abs(p.y - 2.3)));
    color = color + PHOSPHOR * shaft * 0.30;

    return color * fade;
}

// Ceiling light bars, visible when the camera looks up.
fn ceiling_scene(ro: vec3<f32>, rd: vec3<f32>, t: f32) -> vec3<f32> {
    if (abs(rd.y) < 0.0001) {
        return vec3<f32>(0.0);
    }
    let dist = (CEIL_Y - ro.y) / rd.y;
    if (dist < 0.0 || dist > 80.0) {
        return vec3<f32>(0.0);
    }
    let p = ro + rd * dist;
    if (abs(p.x) > WALL_X) {
        return vec3<f32>(0.0);
    }
    let fade = exp(-dist * 0.060);

    // Ceiling grid: every 2 m across and 4 m down the corridor.
    let gx = abs(fract(p.x * 0.5) - 0.5) * 2.0;
    let gz = abs(fract(p.z * 0.25) - 0.5) * 4.0;
    let aa = fwidth(gx) * 1.2 + 0.006;
    let grid = (1.0 - smoothstep(0.0, aa * 0.7, gx)) * 0.22
        + (1.0 - smoothstep(0.0, fwidth(gz) * 1.2 + 0.012, gz)) * 0.10;
    var color = PHOSPHOR * grid * fade * 0.55;

    // Central light rail and cove strips along the ceiling edges.
    let rail = exp(-p.x * p.x * 28.0) * step(0.35, fract(p.z * 0.5 - t * 0.05));
    color = color + ICE * rail * fade * 0.45;
    let cove = exp(-abs(abs(p.x) - WALL_X + 0.12) * 9.0);
    color = color + PHOSPHOR * cove * fade * 0.40;

    let bar_z = abs(fract(p.z / 4.0 + 0.5) - 0.5) * 4.0;
    let bar = line_mask(bar_z, fwidth(bar_z) * 1.3 + 0.035)
        * (1.0 - smoothstep(1.9, 2.9, abs(p.x)));
    let flicker = 0.7 + 0.3 * step(0.15, hash11(floor(p.z / 4.0) + floor(t * 3.0)));
    color = color + PHOSPHOR * bar * flicker * fade * 0.70;
    return color;
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(corners[index], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let res = vec2<f32>(max(g.width, 1.0), max(g.height, 1.0));
    let t = g.time;
    let energy = clamp(g.energy, 0.0, 1.0);

    // frag.y растёт вниз, поэтому вертикаль переворачиваем: верх кадра —
    // это небо и потолок, низ — пол. Иначе сцена висит вверх ногами.
    let uv = vec2<f32>(
        (frag.x / res.x - 0.5) * (res.x / res.y),
        0.5 - frag.y / res.y
    );

    // Camera: a slow drift down the corridor, breathing with the voice.
    let cam = vec3<f32>(
        sin(t * 0.10) * 0.26,
        1.34 + sin(t * 0.31) * 0.022,
        -2.65
    );
    let forward = normalize(vec3<f32>(sin(t * 0.07) * 0.025, -0.105, 1.0));
    let right = normalize(cross(forward, vec3<f32>(0.0, 1.0, 0.0)));
    let up = cross(right, forward);
    let rd = normalize(forward + right * uv.x * 1.18 + up * uv.y * 1.18);

    // Deep space backdrop with a soft glow at the vanishing point.
    var color = INK * (1.0 - 0.28 * length(uv));
    let horizon = exp(-abs(uv.y + 0.06) * 7.0);
    color = color + PHOSPHOR * horizon * 0.030 * (0.75 + energy * 0.5);

    color = color + floor_scene(cam, rd, t, energy);
    color = color + wall_scene(cam, rd, t, -1.0, energy);
    color = color + wall_scene(cam, rd, t, 1.0, energy);
    color = color + ceiling_scene(cam, rd, t);
    color = color + gate_scene(cam, rd, t, energy);

    // Rare horizontal tear: a single bright band every couple of seconds.
    let band = floor(uv.y * 30.0);
    let tear = step(0.986, hash11(band + floor(t * 2.2) * 37.0));
    color = color + PHOSPHOR * tear * 0.22;

    // CRT treatment: scanlines, vignette, grain, subtle RGB fringe.
    let scan = 0.93 + 0.07 * sin(frag.y * 1.65 + t * 5.0);
    color = color * scan;

    let vignette = smoothstep(1.30, 0.22, length(uv * vec2<f32>(1.02, 1.16)));
    color = color * mix(0.48, 1.0, vignette);

    let grain = hash21(frag.xy + fract(t) * 91.0) - 0.5;
    color = color + grain * 0.018;

    let fringe = 0.012 * sin(frag.y * 0.35 + t * 0.8);
    color = vec3<f32>(color.r * (1.0 + fringe), color.g, color.b * (1.0 - fringe));

    // Soft shoulder so the neon never clips to a flat white.
    color = color / (vec3<f32>(1.0) + color * 0.55);
    return vec4<f32>(pow(max(color, vec3<f32>(0.0)), vec3<f32>(0.92)), 1.0);
}

// J.A.R.V.I.S — спрайты интерфейса на WGSL.
//
// Один модуль на всю процедурную графику панели: глифы иконок, кольцо
// прогресса, ореол реактора, звёздное небо и перспективный дек. Раньше всё
// это было SVG-файлами, которые GPUI растрировал через usvg; теперь шейдер
// рисует то же самое напрямую.
//
// Uniform Globals (96 байт):
//   size          — логический размер кадра в пикселях
//   dpr           — плотность пикселей, запечём в size * dpr
//   time          — секунды с запуска
//   mode          — номер глифа (fs_icon) или сцены (fs_sky)
//   progress      — 0..1 для кольца прогресса
//   thickness     — множитель толщины штриха глифа
//   glow          — 0..1, сила внешнего свечения
//   scene_offset  — начало блока сцены в буфере данных неба
//   star_count    — число звёзд (небо)
//   nebula_count  — число туманностей (небо)
//   overlay_count — число заливок поверх неба
//   color         — основной цвет
//   color2        — второй цвет (светлее)
//   color3        — третий цвет (трек кольца)
//
// Данные неба лежат в storage-буфере (binding 1) и приходят из Rust-модуля
// sky_data.rs: те же числа, что были в SVG-файлах сцен.

struct Globals {
    size: vec2<f32>,
    dpr: f32,
    time: f32,
    mode: f32,
    progress: f32,
    thickness: f32,
    glow: f32,
    scene_offset: u32,
    star_count: u32,
    nebula_count: u32,
    overlay_count: u32,
    color: vec4<f32>,
    color2: vec4<f32>,
    color3: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var<storage, read> sky: array<f32>;

const PI: f32 = 3.14159265359;
const TAU: f32 = 6.28318530718;

// Фосфорная палитра интерфейса.
const PHOSPHOR: vec3<f32> = vec3<f32>(0.20, 1.00, 0.40);
const ICE: vec3<f32> = vec3<f32>(0.66, 1.00, 0.82);
const MINT: vec3<f32> = vec3<f32>(0.08, 0.88, 0.64);
const AMBER: vec3<f32> = vec3<f32>(1.00, 0.76, 0.28);
const INK: vec3<f32> = vec3<f32>(0.01, 0.04, 0.02);

// Опорный кадр неба: столько пикселей было в SVG-сценах.
const SKY_W: f32 = 1600.0;
const SKY_H: f32 = 1000.0;

// ---------------------------------------------------------------------------
// Вспомогательное
// ---------------------------------------------------------------------------

fn hash11(x: f32) -> f32 {
    return fract(sin(x * 127.1 + 311.7) * 43758.5453);
}

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    q = q + dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

/// Ширина сглаживания: один device-пиксель в нормализованных единицах.
fn aa() -> f32 {
    return 2.0 / max(g.size.y * max(g.dpr, 1.0), 1.0);
}

/// Покрытие по знаковому расстоянию с заданной шириной сглаживания.
fn cover_w(d: f32, w: f32) -> f32 {
    return 1.0 - smoothstep(-w, w, d);
}

/// Покрытие в нормализованных единицах кадра.
fn cover(d: f32) -> f32 {
    return cover_w(d, aa());
}

/// Знаковое расстояние до отрезка.
fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h);
}

/// Знаковое расстояние до окружности.
fn sd_circle(p: vec2<f32>, r: f32) -> f32 {
    return length(p) - r;
}

/// Знаковое расстояние до прямоугольника.
fn sd_box(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

/// Знаковое расстояние до шестиугольника.
fn sd_hexagon(p: vec2<f32>, r: f32) -> f32 {
    let k = vec3<f32>(-0.8660254, 0.5, 0.5773503);
    var q = abs(p);
    q = q - 2.0 * min(dot(k.xy, q), 0.0) * k.xy;
    q = q - vec2<f32>(clamp(q.x, -k.z * r, k.z * r), r);
    return length(q) * sign(q.y);
}

/// Штрих вокруг фигуры: расстояние до середины линии.
fn stroke(d: f32, width: f32) -> f32 {
    return abs(d) - width * 0.5;
}

/// Полилиния из отрезков: минимум расстояний до звеньев.
fn polyline(p: vec2<f32>, pts: array<vec2<f32>, 7>, count: i32) -> f32 {
    var best = 1e9;
    for (var i = 0; i < count - 1; i = i + 1) {
        best = min(best, sd_segment(p, pts[i], pts[i + 1]));
    }
    return best;
}

/// Кольцевая дуга с круглыми концами.
fn sd_arc(p: vec2<f32>, center: vec2<f32>, r: f32, a0: f32, a1: f32) -> f32 {
    let rel = p - center;
    var t = atan2(rel.y, rel.x) - a0;
    t = t - TAU * floor(t / TAU);
    let span = a1 - a0;
    if (t <= span) {
        return abs(length(rel) - r);
    }
    let e0 = vec2<f32>(cos(a0), sin(a0)) * r;
    let e1 = vec2<f32>(cos(a1), sin(a1)) * r;
    return min(length(rel - e0), length(rel - e1));
}

// ---------------------------------------------------------------------------
// Глифы
//
// Все фигуры строятся на сетке 24×24: координаты -10..10 соответствуют
// кадру -1..1. Прямые углы и ломаные — под пиксель-арт темы.
// ---------------------------------------------------------------------------

const GLYPH_W: f32 = 1.15;   // полуширина штриха в единицах сетки
const GLYPH_S: f32 = 0.1;     // клетка сетки в нормализованных единицах

fn glyph_core(q: vec2<f32>) -> f32 {
    let id = i32(g.mode + 0.5);
    let w = GLYPH_W * max(g.thickness, 0.2);

    if (id == 0) {
        // Core: шестигранная рамка, внутреннее кольцо и шесть спиц.
        var d = stroke(sd_hexagon(q, 8.6), w);
        d = min(d, stroke(sd_circle(q, 4.0), w));
        for (var i = 0; i < 6; i = i + 1) {
            let a = 1.5707963 + f32(i) * 1.0471976;
            let dir = vec2<f32>(cos(a), sin(a));
            d = min(d, stroke(sd_segment(q, dir * 5.2, dir * 8.2), w));
        }
        return d;
    }
    if (id == 1) {
        // Mic: капсула, держатель, ножка и база.
        var d = stroke(sd_segment(q, vec2<f32>(0.0, -4.0), vec2<f32>(0.0, 1.2)) - 2.1, w);
        var holder = array<vec2<f32>, 7>(
            vec2<f32>(-4.3, -0.4),
            vec2<f32>(-4.3, 2.4),
            vec2<f32>(-2.5, 4.6),
            vec2<f32>(2.5, 4.6),
            vec2<f32>(4.3, 2.4),
            vec2<f32>(4.3, -0.4),
            vec2<f32>(0.0, -0.4),
        );
        d = min(d, stroke(polyline(q, holder, 6), w));
        d = min(d, stroke(sd_segment(q, vec2<f32>(0.0, 4.6), vec2<f32>(0.0, 7.2)), w));
        d = min(d, stroke(sd_segment(q, vec2<f32>(-3.0, 7.2), vec2<f32>(3.0, 7.2)), w));
        return d;
    }
    if (id == 2) {
        // MicOff: та же капсула и диагональный зачёркнутый штрих.
        var d = stroke(sd_segment(q, vec2<f32>(0.0, -4.0), vec2<f32>(0.0, 1.2)) - 2.1, w);
        var holder = array<vec2<f32>, 7>(
            vec2<f32>(-4.3, -0.4),
            vec2<f32>(-4.3, 2.4),
            vec2<f32>(-2.5, 4.6),
            vec2<f32>(2.5, 4.6),
            vec2<f32>(4.3, 2.4),
            vec2<f32>(4.3, -0.4),
            vec2<f32>(0.0, -0.4),
        );
        d = min(d, stroke(polyline(q, holder, 6), w));
        // Ножка и основание — как у обычного микрофона: без них значок
        // выглядит срезанным снизу.
        d = min(d, stroke(sd_segment(q, vec2<f32>(0.0, 4.6), vec2<f32>(0.0, 7.2)), w));
        d = min(d, stroke(sd_segment(q, vec2<f32>(-3.0, 7.2), vec2<f32>(3.0, 7.2)), w));
        d = min(d, stroke(sd_segment(q, vec2<f32>(-6.4, 6.6), vec2<f32>(6.4, -6.6)), w * 1.15));
        return d;
    }
    if (id == 3) {
        // Terminal: рамка терминала и приглашение.
        var d = stroke(sd_box(q, vec2<f32>(8.2, 6.2)), w);
        // Стрелка приглашения и полоска курсора — двумя разными штрихами:
        // одной ломаной они слипались в общую букву.
        var chevron = array<vec2<f32>, 7>(
            vec2<f32>(-4.6, -3.8),
            vec2<f32>(-1.6, -1.2),
            vec2<f32>(-4.6, 1.4),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
        );
        d = min(d, stroke(polyline(q, chevron, 3), w));
        var cursor = array<vec2<f32>, 7>(
            vec2<f32>(-4.6, 3.4),
            vec2<f32>(4.4, 3.4),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
        );
        d = min(d, stroke(polyline(q, cursor, 2), w));
        return d;
    }
    if (id == 4) {
        // TaskList: три строки с угловыми отметками.
        var d = 1e9;
        for (var i = 0; i < 3; i = i + 1) {
            let y = 4.8 - f32(i) * 4.6;
            d = min(d, stroke(sd_segment(q, vec2<f32>(-0.6, y), vec2<f32>(7.8, y)), w));
            // Галочка: ось Y вниз, поэтому «вниз-вправо, вверх-вправо»
            // и есть правильная галочка — раньше она была перевёрнута.
            // Руки пологие: на мелком размере крутая галочка читалась
            // как «галочка вниз».
            let mark = array<vec2<f32>, 7>(
                vec2<f32>(-8.2, y - 0.4),
                vec2<f32>(-6.0, y + 1.6),
                vec2<f32>(-2.6, y - 2.6),
                vec2<f32>(0.0, 0.0),
                vec2<f32>(0.0, 0.0),
                vec2<f32>(0.0, 0.0),
                vec2<f32>(0.0, 0.0),
            );
            d = min(d, stroke(polyline(q, mark, 3), w));
        }
        return d;
    }
    if (id == 5) {
        // NeuralCore: шестигранник, ядро и узлы графа.
        var d = stroke(sd_hexagon(q, 8.4), w);
        d = min(d, stroke(sd_circle(q, 1.7), w * 1.1));
        for (var i = 0; i < 3; i = i + 1) {
            let a = 1.5707963 + f32(i) * 2.0943951;
            let node = vec2<f32>(cos(a), sin(a)) * 5.4;
            d = min(d, stroke(sd_segment(q, vec2<f32>(0.0, 0.0), node), w * 0.85));
            d = min(d, stroke(sd_circle(q - node, 1.5), w * 0.95));
        }
        return d;
    }
    if (id == 6) {
        // Config: шестерня — обод, восемь зубцов, ступица и спицы.
        // Раньше здесь был один-единственный указатель, который ещё и
        // торчал за грань шестигранника: зубцов и спиц не было вовсе.
        var d = stroke(sd_circle(q, 6.2), w);
        d = min(d, stroke(sd_circle(q, 2.5), w * 1.1));
        for (var i = 0; i < 8; i = i + 1) {
            let a = f32(i) * 0.7853982;
            let dir = vec2<f32>(cos(a), sin(a));
            // Зубец — короткий и жирный, за ободом.
            d = min(d, stroke(sd_segment(q, dir * 6.7, dir * 9.3), w * 1.55));
            // Спица — от ступицы к ободу, со сдвигом на полшага, чтобы
            // не сливаться с зубцами в сплошные лучи.
            let spoke = vec2<f32>(cos(a + 0.3926991), sin(a + 0.3926991));
            d = min(d, stroke(sd_segment(q, spoke * 3.1, spoke * 5.6), w * 0.8));
        }
        return d;
    }
    if (id == 7) {
        // BracketLeft.
        let a = stroke(sd_segment(q, vec2<f32>(-2.2, -6.4), vec2<f32>(-6.8, 0.0)), w * 1.6);
        let b = stroke(sd_segment(q, vec2<f32>(-6.8, 0.0), vec2<f32>(-2.2, 6.4)), w * 1.6);
        return min(a, b);
    }
    if (id == 8) {
        // BracketRight.
        let a = stroke(sd_segment(q, vec2<f32>(2.2, -6.4), vec2<f32>(6.8, 0.0)), w * 1.6);
        let b = stroke(sd_segment(q, vec2<f32>(6.8, 0.0), vec2<f32>(2.2, 6.4)), w * 1.6);
        return min(a, b);
    }
    if (id == 9) {
        // BracketDown.
        let a = stroke(sd_segment(q, vec2<f32>(-6.4, -2.2), vec2<f32>(0.0, 2.6)), w * 1.6);
        let b = stroke(sd_segment(q, vec2<f32>(0.0, 2.6), vec2<f32>(6.4, -2.2)), w * 1.6);
        return min(a, b);
    }
    if (id == 10) {
        // Signal: четыре столбика энергии.
        var d = 1e9;
        for (var i = 0; i < 4; i = i + 1) {
            let x = -6.0 + f32(i) * 4.0;
            let h = 2.4 + f32(i) * 2.3;
            d = min(d, stroke(sd_segment(q, vec2<f32>(x, -h), vec2<f32>(x, h)), w * 1.4));
        }
        return d;
    }
    if (id == 11) {
        // Waveform: осциллограмма.
        var wave = array<vec2<f32>, 7>(
            vec2<f32>(-8.4, 0.0),
            vec2<f32>(-5.4, -4.2),
            vec2<f32>(-2.4, 4.2),
            vec2<f32>(0.6, -2.2),
            vec2<f32>(3.6, 2.2),
            vec2<f32>(6.4, -4.2),
            vec2<f32>(8.4, 0.0),
        );
        return stroke(polyline(q, wave, 7), w * 1.15);
    }
    if (id == 12) {
        // OkMark: угловой чек-маркер.
        var mark = array<vec2<f32>, 7>(
            vec2<f32>(-6.0, 0.4),
            vec2<f32>(-1.8, 4.6),
            vec2<f32>(6.6, -5.8),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
            vec2<f32>(0.0, 0.0),
        );
        return stroke(polyline(q, mark, 3), w * 1.5);
    }
    if (id == 13) {
        return glyph_close(q, w);
    }
    // Запасной вариант: неизвестный номер глифа не должен оставлять панель
    // совсем без иконки.
    return glyph_close(q, w);
}

/// Close: крест в угловых скобках.
fn glyph_close(q: vec2<f32>, w: f32) -> f32 {
    var d = stroke(sd_segment(q, vec2<f32>(-5.0, -5.0), vec2<f32>(5.0, 5.0)), w * 1.35);
    d = min(d, stroke(sd_segment(q, vec2<f32>(-5.0, 5.0), vec2<f32>(5.0, -5.0)), w * 1.35));
    let br = GLYPH_W * 0.9;
    d = min(d, stroke(sd_segment(q, vec2<f32>(-8.4, -5.6), vec2<f32>(-8.4, -8.4)), br));
    d = min(d, stroke(sd_segment(q, vec2<f32>(-8.4, -8.4), vec2<f32>(-5.6, -8.4)), br));
    d = min(d, stroke(sd_segment(q, vec2<f32>(8.4, -5.6), vec2<f32>(8.4, -8.4)), br));
    d = min(d, stroke(sd_segment(q, vec2<f32>(8.4, -8.4), vec2<f32>(5.6, -8.4)), br));
    d = min(d, stroke(sd_segment(q, vec2<f32>(-8.4, 5.6), vec2<f32>(-8.4, 8.4)), br));
    d = min(d, stroke(sd_segment(q, vec2<f32>(-8.4, 8.4), vec2<f32>(-5.6, 8.4)), br));
    d = min(d, stroke(sd_segment(q, vec2<f32>(8.4, 5.6), vec2<f32>(8.4, 8.4)), br));
    d = min(d, stroke(sd_segment(q, vec2<f32>(8.4, 8.4), vec2<f32>(5.6, 8.4)), br));
    return d;
}

/// Минимум двух расстояний (для ломаных из двух отрезков).
fn pipe(a: f32, b: f32) -> f32 {
    return min(a, b);
}

// ---------------------------------------------------------------------------
// Точки входа
// ---------------------------------------------------------------------------

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = corners[index];
    var out: VertexOut;
    out.position = vec4<f32>(p, 0.0, 1.0);
    // y вниз: uv (0,0) — левый верхний угол кадра.
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

/// Глиф иконки: неоновый штрих с мягким ореолом.
@fragment
fn fs_icon(in: VertexOut) -> @location(0) vec4<f32> {
    // Глиф живёт на сетке -10..10: клетка GLYPH_S в нормализованных единицах.
    let q = (in.uv - vec2<f32>(0.5)) * 2.0 / GLYPH_S;
    let d = glyph_core(q);
    // Сглаживание считаем в клетках сетки глифа, иначе край рвётся в лесенку.
    let core = cover_w(d, aa() / GLYPH_S);
    let halo = exp(-max(d, 0.0) * 1.2) * clamp(g.glow, 0.0, 1.0) * 0.45;
    let a = clamp(core + halo, 0.0, 1.0);
    let tint = mix(g.color.rgb, g.color2.rgb, clamp(in.uv.y * 0.7 + 0.15, 0.0, 1.0));
    return vec4<f32>(tint, a * g.color.a);
}

/// Кольцо прогресса: трек, неоновая дуга и головка.
@fragment
fn fs_ring(in: VertexOut) -> @location(0) vec4<f32> {
    let p = (in.uv - vec2<f32>(0.5)) * 2.0;
    // Радиус 104/120 от полуразмера — тот же, что был у SVG-кольца,
    // иначе бегущая точка сойдёт с дуги.
    let radius = 0.8667;
    let half_w = 0.05;
    let d_track = abs(length(p) - radius) - half_w;

    let progress = clamp(g.progress, 0.0, 1.0);
    let a0 = -1.5707963;
    let a1 = a0 + TAU * progress;
    let d_arc = sd_arc(p, vec2<f32>(0.0, 0.0), radius, a0, a1) - half_w;

    let track_a = cover(d_track) * g.color3.a;
    var arc_a = cover(d_arc);

    // Головка дуги — круглая шапка на конце.
    if (progress > 0.001) {
        let head = vec2<f32>(cos(a1), sin(a1)) * radius;
        let d_head = length(p - head) - half_w * 0.58;
        arc_a = max(arc_a, cover(d_head));
    }

    // Цвет дуги — диагональный градиент, как в SVG.
    let t = clamp((in.uv.x + (1.0 - in.uv.y)) * 0.5, 0.0, 1.0);
    let tint = mix(g.color.rgb, g.color2.rgb, t);

    let a = clamp(track_a + arc_a, 0.0, 1.0);
    let halo = exp(-max(min(d_track, d_arc), 0.0) * 12.0) * clamp(g.glow, 0.0, 1.0) * 0.18 * arc_a;
    return vec4<f32>(mix(g.color3.rgb, tint, arc_a), clamp(a + halo, 0.0, 1.0) * g.color.a);
}

/// Ореол реактора: мягкое радиальное свечение.
@fragment
fn fs_glow(in: VertexOut) -> @location(0) vec4<f32> {
    let p = (in.uv - vec2<f32>(0.5)) * 2.0;
    let r = length(p);
    if (r > 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    // Четыре цвета, как у orb-glow.svg: белое ядро, мятный, бирюзовый, зелёный.
    let core = 1.0 - smoothstep(0.0, 0.22, r);
    let mid = 1.0 - smoothstep(0.22, 0.55, r);
    let edge = 1.0 - smoothstep(0.55, 0.82, r);
    let tail = 1.0 - smoothstep(0.82, 1.0, r);
    let rgb = vec3<f32>(0.91, 1.0, 0.94) * core
        + vec3<f32>(0.66, 1.0, 0.82) * mid * 0.62
        + vec3<f32>(0.08, 0.88, 0.64) * edge * 0.26
        + vec3<f32>(0.20, 1.0, 0.40) * tail * 0.10;
    let a = core * 0.55 + mid * 0.34 + edge * 0.14 + tail * 0.05;
    return vec4<f32>(rgb, a * g.color.a);
}

// ---------------------------------------------------------------------------
// Небо
// ---------------------------------------------------------------------------

/// Цвет стопа по его смещению в буфере: стоп занимает пять float'ов.
fn stop_color(offset: u32) -> vec4<f32> {
    return vec4<f32>(sky[offset], sky[offset + 1u], sky[offset + 2u], sky[offset + 3u]);
}

/// Смещение стопа в градиенте.
fn stop_offset(offset: u32) -> f32 {
    return sky[offset + 4u];
}

/// Цвет градиента по четырём стопам.
///
/// `base` — смещение первого стопа в буфере неба; четыре стопа идут подряд
/// через пять float'ов.
fn ramp4(base: u32, t: f32) -> vec4<f32> {
    let o0 = stop_offset(base);
    let o1 = stop_offset(base + 5u);
    let o2 = stop_offset(base + 10u);
    let o3 = stop_offset(base + 15u);
    let c0 = stop_color(base);
    let c1 = stop_color(base + 5u);
    let c2 = stop_color(base + 10u);
    let c3 = stop_color(base + 15u);
    var out = c0;
    if (t <= o1) {
        let k = clamp((t - o0) / max(o1 - o0, 1e-5), 0.0, 1.0);
        out = mix(c0, c1, k);
    } else if (t <= o2) {
        let k = clamp((t - o1) / max(o2 - o1, 1e-5), 0.0, 1.0);
        out = mix(c1, c2, k);
    } else {
        let k = clamp((t - o2) / max(o3 - o2, 1e-5), 0.0, 1.0);
        out = mix(c2, c3, k);
    }
    return out;
}

/// Звёздная пыль: ячейка 40×25 по опорному кадру, ~235 звёзд.
fn star_field(q: vec2<f32>, seed: f32) -> vec4<f32> {
    let cell_size = vec2<f32>(SKY_W / 40.0, SKY_H / 25.0);
    let cell = floor(q / cell_size);
    var acc = vec3<f32>(0.0);
    var a = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let c = cell + vec2<f32>(f32(dx), f32(dy));
            let h = hash21(c + vec2<f32>(seed, seed * 1.7));
            if (h < f32(g.star_count) / 1000.0) {
                let h2 = hash21(c * 1.31 + vec2<f32>(seed * 2.3, 11.0));
                let h3 = hash21(c * 2.17 + vec2<f32>(7.0, seed * 3.1));
                let pos = (c + vec2<f32>(h2, h3)) * cell_size;
                let d = length(q - pos) - (0.6 + h2 * 1.6);
                let s = smoothstep(1.1, -0.6, d);
                if (s > 0.0) {
                    let warm = step(0.84, h3);
                    let tint = mix(vec3<f32>(0.85, 1.0, 0.92), vec3<f32>(1.0, 0.78, 0.32), warm);
                    acc = acc + tint * s * (0.08 + h3 * 0.82);
                    a = max(a, s * (0.08 + h3 * 0.82));
                }
            }
        }
    }
    return vec4<f32>(acc, a);
}

/// Гряды-волны: три светлые линии поперёк кадра (как в SVG-сценах).
fn ridges(q: vec2<f32>, seed: f32) -> vec4<f32> {
    var acc = vec3<f32>(0.0);
    var a = 0.0;
    let tint = vec3<f32>(0.08, 0.88, 0.64);
    for (var i = 0; i < 3; i = i + 1) {
        let fi = f32(i);
        let base_y = 190.0 + fi * 168.0 + hash11(seed + fi * 1.7) * 36.0;
        let amp = 16.0 + hash11(seed + fi * 3.1) * 20.0;
        let freq = 1.2 + hash11(seed + fi * 7.7) * 1.1;
        let phase = hash11(seed + fi * 5.3) * TAU;
        let y = base_y + sin(q.x * freq / 130.0 + phase) * amp;
        let s = smoothstep(2.0, 0.0, abs(q.y - y));
        let k = s * (0.10 - fi * 0.02);
        acc = acc + tint * k;
        a = max(a, k);
    }
    return vec4<f32>(acc, a);
}

/// Редкие блики-крестики, как в SVG-сценах.
fn sparkles(q: vec2<f32>, seed: f32) -> vec4<f32> {
    let cell_size = vec2<f32>(SKY_W / 13.0, SKY_H / 9.0);
    let cell = floor(q / cell_size);
    var acc = vec3<f32>(0.0);
    var a = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let c = cell + vec2<f32>(f32(dx), f32(dy));
            let h = hash21(c * 3.7 + vec2<f32>(seed * 5.3, 41.0));
            if (h < 0.115) {
                let h2 = hash21(c * 1.9 + vec2<f32>(91.0, seed * 2.2));
                let h3 = hash21(c * 2.3 + vec2<f32>(seed, 13.0));
                let pos = (c + vec2<f32>(h2, h3)) * cell_size;
                let d = length(q - pos);
                let arm = 5.0 + h2 * 6.0;
                let bar_h = abs(q.y - pos.y);
                let bar_v = abs(q.x - pos.x);
                let cross = max(
                    smoothstep(1.0, -0.4, bar_h) * step(abs(q.x - pos.x), arm),
                    smoothstep(1.0, -0.4, bar_v) * step(abs(q.y - pos.y), arm),
                );
                let warm = step(0.55, h3);
                let tint = mix(vec3<f32>(0.85, 1.0, 0.92), vec3<f32>(0.35, 1.0, 0.55), warm);
                acc = acc + tint * cross * 0.3;
                a = max(a, cross * 0.3);
            }
        }
    }
    return vec4<f32>(acc, a);
}

@fragment
fn fs_sky(in: VertexOut) -> @location(0) vec4<f32> {
    let q = vec2<f32>(in.uv.x * SKY_W, in.uv.y * SKY_H);
    let seed = f32(g.scene_offset) * 0.37 + 3.0;

    // Базовый вертикальный градиент: четыре стопа подряд с шагом пять.
    let base = ramp4(g.scene_offset + 1u, in.uv.y);
    var rgb = base.rgb;
    var a = base.a;

    // Туманности — мягкие эллипсы с радиальным спадом.
    let nebulae_at = g.scene_offset + 111u;
    for (var i = 0u; i < g.nebula_count; i = i + 1u) {
        let n = nebulae_at + i * 25u;
        let center = vec2<f32>(sky[n], sky[n + 1u]);
        let radius = vec2<f32>(sky[n + 2u], sky[n + 3u]);
        let opacity = sky[n + 4u];
        let d = length((q - center) / max(radius, vec2<f32>(1e-4)));
        if (d < 1.0) {
            let c = ramp4(n + 5u, d);
            let k = c.a * opacity;
            rgb = rgb * (1.0 - k) + c.rgb * k;
            a = max(a, k);
        }
    }

    // Прямоугольные заливки поверх неба: сначала свечение, потом виньетки.
    let overlays_at = g.scene_offset + 21u;
    for (var i = 0u; i < g.overlay_count; i = i + 1u) {
        let o = overlays_at + i * 30u;
        let kind = u32(sky[o]);
        let rect = vec4<f32>(sky[o + 1u], sky[o + 2u], sky[o + 3u], sky[o + 4u]);
        let center = vec2<f32>(sky[o + 5u], sky[o + 6u]);
        let radius = vec2<f32>(sky[o + 7u], sky[o + 8u]);
        let opacity = sky[o + 9u];
        let inside = step(rect.x, q.x) * step(q.x, rect.x + rect.z)
            * step(rect.y, q.y) * step(q.y, rect.y + rect.w);
        if (inside > 0.5) {
            var t = 0.0;
            if (kind == 0u) {
                // Линейный градиент: сверху вниз по своей области.
                t = clamp((q.y - rect.y) / max(rect.w, 1e-4), 0.0, 1.0);
            } else {
                // Радиальный градиент: расстояние от центра в эллипсе.
                t = length((q - center) / max(radius, vec2<f32>(1e-4)));
            }
            let c = ramp4(o + 10u, t);
            let k = c.a * opacity;
            rgb = rgb * (1.0 - k) + c.rgb * k;
            a = max(a, k);
        }
    }

    // Гряды-волны — только в тех сценах, где они были в SVG.
    if (sky[g.scene_offset] > 0.5) {
        let lines = ridges(q, seed + 11.0);
        rgb = rgb + lines.rgb;
        a = max(a, lines.a);
    }

    // Звёздная пыль и блики.
    let stars = star_field(q, seed);
    let spark = sparkles(q, seed + 5.0);
    rgb = rgb + stars.rgb + spark.rgb;
    a = max(a, stars.a + spark.a);

    return vec4<f32>(rgb, clamp(a, 0.0, 1.0));
}

/// Сканлайн-оверлей: тёмные горизонтальные линии поверх панелей.
///
/// Шаг — три device-пикселя: на Retina это ровно одна строка развёртки
/// монитора, поэтому линии не «плывут» при масштабировании.
@fragment
fn fs_scanlines(in: VertexOut) -> @location(0) vec4<f32> {
    let device_px = in.uv.y * g.size.y * max(g.dpr, 1.0);
    let phase = fract(device_px / 3.0);
    let mask = 1.0 - smoothstep(0.0, 0.42, phase);
    return vec4<f32>(0.0, 0.0, 0.0, mask * 0.5);
}

// ---------------------------------------------------------------------------
// Дек
//
// Нижняя полоса сцены: перспективные лучи из точки схода, горизонтальные
// линии, неоновая полоса и радиальное свечение. Размер кадра 1600×260.
// ---------------------------------------------------------------------------

/// Ширина сглаживания в единицах опорного кадра дека (1600×260).
///
/// Расстояния в деке считаются в опорных единицах, а сглаживание обычно
/// берётся из размера кадра в uv — это в сотни раз уже нужного, и линии
/// идут лестницей. Пересчитываем явно: один device-пиксель равен
/// 1600 / (ширина кадра в пикселях) опорных единиц.
fn deck_aa() -> f32 {
    return 1600.0 / max(g.size.x * max(g.dpr, 1.0), 1.0);
}

@fragment
fn fs_deck(in: VertexOut) -> @location(0) vec4<f32> {
    let q = vec2<f32>(in.uv.x * 1600.0, in.uv.y * 260.0);
    let t = in.uv.y;

    // Вертикальный градиент: прозрачный верх, плотный низ.
    let c0 = vec4<f32>(0.008, 0.031, 0.016, 0.0);
    let c1 = vec4<f32>(0.012, 0.039, 0.020, 0.55);
    let c2 = vec4<f32>(0.008, 0.031, 0.016, 0.86);
    let c3 = vec4<f32>(0.004, 0.020, 0.010, 1.0);
    var col = c0;
    if (t <= 0.28) {
        col = mix(c0, c1, clamp(t / 0.28, 0.0, 1.0));
    } else if (t <= 0.62) {
        col = mix(c1, c2, clamp((t - 0.28) / 0.34, 0.0, 1.0));
    } else {
        col = mix(c2, c3, clamp((t - 0.62) / 0.38, 0.0, 1.0));
    }

    var rgb = col.rgb;
    var a = col.a;

    // Горизонтальные линии.
    var lines = array<f32, 4>(108.0, 152.0, 200.0, 236.0);
    for (var i = 0; i < 4; i = i + 1) {
        let d = abs(q.y - lines[i]) - 0.6;
        let k = cover_w(d, deck_aa()) * 0.045;
        rgb = rgb + vec3<f32>(1.0, 1.0, 1.0) * k;
        a = max(a, k);
    }

    // Перспективные лучи из точки схода.
    var rays = array<f32, 9>(-260.0, 140.0, 460.0, 700.0, 800.0, 900.0, 1140.0, 1460.0, 1860.0);
    for (var i = 0; i < 9; i = i + 1) {
        let d = sd_segment(q, vec2<f32>(800.0, 46.0), vec2<f32>(rays[i], 260.0)) - 0.7;
        let k = cover_w(d, deck_aa()) * 0.045;
        rgb = rgb + vec3<f32>(1.0, 1.0, 1.0) * k;
        a = max(a, k);
    }

    // Неоновая полоса: зелёный к бирюзовому.
    let strip = abs(q.y - 43.0) - 0.6;
    let sk = cover_w(strip, deck_aa());
    let st = clamp(in.uv.x, 0.0, 1.0);
    let strip_col = mix(vec3<f32>(0.20, 1.0, 0.40), vec3<f32>(0.08, 0.88, 0.64), st);
    rgb = rgb + strip_col * sk * 0.28;
    a = max(a, sk * 0.28);

    // Вторая полоса: бирюзовый через белый.
    let strip2 = abs(q.y - 44.0) - 0.5;
    let s2k = cover_w(strip2, deck_aa());
    let strip2_col = mix(vec3<f32>(0.08, 0.88, 0.64), vec3<f32>(0.66, 1.0, 0.82), sin(st * PI));
    rgb = rgb + strip2_col * s2k * 0.20;
    a = max(a, s2k * 0.20);

    // Радиальное свечение у пола.
    let d = length((q - vec2<f32>(800.0, 236.0)) / vec2<f32>(520.0, 40.0));
    if (d < 1.0) {
        let k = (1.0 - d) * 0.18;
        rgb = rgb + vec3<f32>(0.20, 1.0, 0.40) * k;
        a = max(a, k);
    }

    return vec4<f32>(rgb, clamp(a, 0.0, 1.0));
}

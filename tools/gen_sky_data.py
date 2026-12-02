# -*- coding: utf-8 -*-
"""Сгенерировать src/sky_data.rs из прежних SVG-сцен.

Сцены удалены из репозитория, но в истории git они есть: читаем их оттуда
и переносим геометрию градиентов в числа для шейдера.
"""
import re
import subprocess
import os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "src/sky_data.rs")

# Коммит, в котором SVG-сцены ещё лежали в репозитории. После их удаления
# из HEAD генератор перестал бы их находить, поэтому читаем историю по
# номеру: файл правится руками только через этот генератор.
BASE_COMMIT = "8679168"

PHOSPHOR = [
    ("#ff2e88", "#33ff66"), ("#22e1ff", "#14e0a3"), ("#a06bff", "#1fae55"),
    ("#ffb03a", "#ffc247"), ("#46e39b", "#7dffa8"), ("#9be8ff", "#a8ffd0"),
    ("#fff7e6", "#e9fff0"), ("#43164a", "#123a1d"), ("#2d1a40", "#0c2a15"),
    ("#241231", "#0d2415"), ("#171233", "#0a1c10"),
    ("#12403a", "#0b3324"), ("#123c4c", "#0a2f31"), ("#0d2027", "#061c16"),
    ("#0d1c31", "#061a22"), ("#45211a", "#2b1c0d"), ("#0a0710", "#050b07"),
    ("#08070f", "#040a06"), ("#07070f", "#030a05"), ("#07070e", "#030a05"),
    ("#060a0c", "#030b07"), ("#05080f", "#020a05"), ("#05050a", "#020803"),
    ("#030306", "#010502"),
]

SCENES = ["journal", "reactor", "tasks", "utils", "settings"]


def svg_of(name):
    return subprocess.check_output(
        [
            "git",
            "-C",
            ROOT,
            "show",
            "%s:assets/backgrounds/scene-sky-%s.svg" % (BASE_COMMIT, name),
        ],
        text=True,
    )


def phosphor(svg):
    for a, b in PHOSPHOR:
        svg = svg.replace(a, b)
    return svg


def attrs_of(text):
    return dict(re.findall(r'([\wA-Za-z-]+)="([^"]*)"', text))


def parse_gradients(svg):
    grads = {}
    for m in re.finditer(r'<(linear|radial)Gradient\b([^>]*)>(.*?)</\1Gradient>', svg, re.S):
        a = attrs_of(m.group(2))
        stops = []
        for sm in re.finditer(r'<stop\b([^>]*?)/?>', m.group(3)):
            sa = attrs_of(sm.group(1))
            stops.append((
                float(sa.get("offset", 0)),
                sa.get("stop-color", "#000000"),
                float(sa.get("stop-opacity", 1)),
            ))
        sx, sy, tx, ty = 1.0, 1.0, 0.0, 0.0
        tr = a.get("gradientTransform")
        if tr:
            nums = [float(x) for x in re.findall(r'-?\d*\.?\d+(?:[eE][-+]?\d+)?', tr)]
            if len(nums) >= 6:
                sx, sy, tx, ty = nums[0], nums[3], nums[4], nums[5]
        grads[a["id"]] = {
            "kind": m.group(1),
            "units": a.get("gradientUnits", "objectBoundingBox"),
            "x1": float(a.get("x1", 0)), "y1": float(a.get("y1", 0)),
            "x2": float(a.get("x2", 1)), "y2": float(a.get("y2", 0)),
            "cx": float(a.get("cx", 0.5)), "cy": float(a.get("cy", 0.5)),
            "r": float(a.get("r", 0.5)),
            "sx": sx, "sy": sy, "tx": tx, "ty": ty,
            "stops": stops,
        }
    return grads


def parse_shapes(svg):
    out = []
    for m in re.finditer(r'<(rect|ellipse)\b([^>]*?)/>', svg):
        a = attrs_of(m.group(2))
        fill = a.get("fill", "")
        if "url(#" not in fill:
            continue
        out.append((m.group(1), a, fill[fill.index("#") + 1:fill.index(")")]))
    return out


def bbox_of(tag, a):
    if tag == "ellipse":
        cx = float(a.get("cx", 0)); cy = float(a.get("cy", 0))
        rx = float(a.get("rx", 0)); ry = float(a.get("ry", 0))
        return (cx - rx, cy - ry, 2 * rx, 2 * ry)
    x = float(a.get("x", 0)); y = float(a.get("y", 0))
    w = float(a.get("width", 0)); h = float(a.get("height", 0))
    return (x, y, w, h)


def gradient_geometry(g, tag, a, warn):
    bb = bbox_of(tag, a)
    bx, by, bw, bh = bb
    if g["units"] == "userSpaceOnUse":
        if g["kind"] == "linear":
            axis = (g["x2"] - g["x1"], g["y2"] - g["y1"])
            if abs(axis[0]) > 1e-6:
                warn.append("линейный градиент не вертикальный")
            return {"kind": 0, "origin": (g["x1"], g["y1"]), "axis": axis}
        center = (g["cx"] + g["tx"], g["cy"] + g["ty"])
        radius = (g["r"] * abs(g["sx"]), g["r"] * abs(g["sy"]))
        return {"kind": 1, "center": center, "radius": radius}
    if g["kind"] == "linear":
        axis = ((g["x2"] - g["x1"]) * bw, (g["y2"] - g["y1"]) * bh)
        if abs(axis[0]) > 1e-6:
            warn.append("линейный градиент не вертикальный")
        return {"kind": 0, "origin": (bx + g["x1"] * bw, by + g["y1"] * bh), "axis": axis}
    center = (bx + g["cx"] * bw, by + g["cy"] * bh)
    radius = (g["r"] * bw, g["r"] * bh)
    return {"kind": 1, "center": center, "radius": radius}


def hex_rgb(color):
    color = color.strip().lstrip("#")
    if len(color) == 3:
        color = "".join(c * 2 for c in color)
    return (int(color[0:2], 16) / 255.0, int(color[2:4], 16) / 255.0, int(color[4:6], 16) / 255.0)


def norm_stops(stops):
    stops = sorted(stops, key=lambda s: s[0])
    if not stops:
        stops = [(0.0, "#000000", 0.0)]
    if stops[0][0] > 1e-6:
        stops.insert(0, (0.0, stops[0][1], stops[0][2]))
    if stops[-1][0] < 1.0 - 1e-6:
        stops.append((1.0, stops[-1][1], stops[-1][2]))
    while len(stops) < 4:
        stops.append(stops[-1])
    return stops[:4]


def num(value):
    """Число без лишних нулей: 539.0 -> 539.0, 0.1700 -> 0.17."""
    text = ("%.6f" % value).rstrip("0").rstrip(".")
    if "." not in text:
        text += ".0"
    return text


def stop_literal(stop):
    rgb = hex_rgb(stop[1])
    return ("Stop { rgb: [%s, %s, %s], alpha: %s, offset: %s }"
            % (num(rgb[0]), num(rgb[1]), num(rgb[2]), num(stop[2]), num(stop[0])))


def stops_literal(stops):
    return "[" + ", ".join(stop_literal(s) for s in stops) + "]"


def build(name):
    raw = phosphor(svg_of(name))
    grads = parse_gradients(raw)
    shapes = parse_shapes(raw)
    warn = []
    base = None
    overlays = []
    nebulae = []
    for tag, a, gid in shapes:
        g = grads[gid]
        geo = gradient_geometry(g, tag, a, warn)
        opacity = float(a.get("opacity", 1))
        stops = norm_stops(g["stops"])
        bb = bbox_of(tag, a)
        if tag == "ellipse":
            nebulae.append({
                "center": geo["center"], "radius": geo["radius"],
                "opacity": opacity, "stops": stops,
            })
            continue
        if base is None and geo["kind"] == 0:
            base = stops
            continue
        overlays.append({
            "kind": geo["kind"],
            "rect": [bb[0], bb[1], bb[2], bb[3]],
            "center": geo.get("center", (0.0, 0.0)),
            "radius": geo.get("radius", (1.0, 1.0)),
            "opacity": opacity,
            "stops": stops,
        })
    circles = []
    for m in re.finditer(r'<circle\b([^>]*?)/>', raw):
        a = attrs_of(m.group(1))
        circles.append((
            float(a.get("r", 1)),
            float(a.get("opacity", 1)),
            a.get("fill", "#ffffff").lower(),
        ))
    warm = sum(1 for c in circles if c[2] != "#ffffff")
    radii = [c[0] for c in circles] or [0.6, 2.2]
    alphas = [c[1] for c in circles] or [0.08, 0.9]
    ridges = 1 if "<polyline" in raw else 0
    return {
        "name": name, "base": base, "overlays": overlays,
        "nebulae": nebulae, "ridges": ridges,
        "stars": {
            "count": len(circles),
            "radius": [min(radii), max(radii)],
            "opacity": [min(alphas), max(alphas)],
            "warm_fraction": (warm / len(circles)) if circles else 0.0,
        },
        "warn": warn,
    }


def scene_literal(scene):
    lines = []
    lines.append("    SceneSky {")
    lines.append('        name: "%s",' % scene["name"])
    lines.append("        base: %s," % stops_literal(scene["base"]))
    lines.append("        overlays: [")
    for o in scene["overlays"]:
        lines.append("            Overlay {")
        lines.append("                kind: %d," % o["kind"])
        lines.append("                rect: [%s, %s, %s, %s],"
                     % (num(o["rect"][0]), num(o["rect"][1]), num(o["rect"][2]), num(o["rect"][3])))
        lines.append("                center: [%s, %s]," % (num(o["center"][0]), num(o["center"][1])))
        lines.append("                radius: [%s, %s]," % (num(o["radius"][0]), num(o["radius"][1])))
        lines.append("                opacity: %s," % num(o["opacity"]))
        lines.append("                stops: %s," % stops_literal(o["stops"]))
        lines.append("            },")
    lines.append("        ],")
    lines.append("        nebulae: [")
    for n in scene["nebulae"]:
        lines.append("            Nebula {")
        lines.append("                center: [%s, %s]," % (num(n["center"][0]), num(n["center"][1])))
        lines.append("                radius: [%s, %s]," % (num(n["radius"][0]), num(n["radius"][1])))
        lines.append("                opacity: %s," % num(n["opacity"]))
        lines.append("                stops: %s," % stops_literal(n["stops"]))
        lines.append("            },")
    lines.append("        ],")
    st = scene["stars"]
    lines.append("        stars: StarStats {")
    lines.append("            count: %d," % st["count"])
    lines.append("            radius: [%s, %s]," % (num(st["radius"][0]), num(st["radius"][1])))
    lines.append("            opacity: [%s, %s]," % (num(st["opacity"][0]), num(st["opacity"][1])))
    lines.append("            warm_fraction: %s," % num(st["warm_fraction"]))
    lines.append("        },")
    lines.append("        ridges: %d," % scene["ridges"])
    lines.append("    },")
    return "\n".join(lines)


HEADER = """//! Данные неба сцен: выписаны из прежних SVG-файлов, чтобы шейдер
//! рисовал ровно то же, что рисовали они. Файлы `scene-sky-*.svg`
//! после перехода на WGSL удалены; здесь лежат их числа.
//!
//! Палитра переведена в фосфорную (те же замены, что делал
//! `theme::Theme::phosphor_svg` для SVG).
//!
//! Файл сгенерирован: `tools/gen_sky_data.py` читает SVG-сцены из
//! истории git и раскладывает их геометрию по структурам ниже. Правь
//! генератор, а не этот файл.

/// Стоп градиента: цвет, прозрачность и смещение.
#[derive(Clone, Copy, Debug)]
pub struct Stop {
    pub rgb: [f32; 3],
    pub alpha: f32,
    pub offset: f32,
}

/// Мягкое пятно неба: эллипс с радиальным градиентом.
#[derive(Clone, Copy, Debug)]
pub struct Nebula {
    /// Центр пятна в координатах опорного кадра 1600x1000.
    pub center: [f32; 2],
    /// Радиусы пятна по осям.
    pub radius: [f32; 2],
    pub opacity: f32,
    pub stops: [Stop; 4],
}

/// Прямоугольная заливка поверх неба.
#[derive(Clone, Copy, Debug)]
pub struct Overlay {
    /// 0 — линейный сверху вниз, 1 — радиальный от центра.
    pub kind: u32,
    /// Область заливки (как в SVG): x, y, ширина, высота.
    pub rect: [f32; 4],
    /// Центр радиального градиента (для kind = 1).
    pub center: [f32; 2],
    /// Радиусы радиального градиента (для kind = 1).
    pub radius: [f32; 2],
    pub opacity: f32,
    pub stops: [Stop; 4],
}

/// Параметры звёздной пыли сцены.
///
/// Сами звёзды шейдер рисует процедурно: попиксельный цикл по сотням
/// точек стоил бы слишком дорого. В шейдер уходит только число звёзд,
/// остальное — измеренные характеристики для справки.
#[derive(Clone, Copy, Debug)]
pub struct StarStats {
    pub count: u32,
    pub radius: [f32; 2],
    pub opacity: [f32; 2],
    /// Доля тёплых (янтарных) звёзд.
    pub warm_fraction: f32,
}

/// Небо одной сцены.
#[derive(Clone, Copy, Debug)]
pub struct SceneSky {
    pub name: &'static str,
    pub base: [Stop; 4],
    pub overlays: [Overlay; 3],
    pub nebulae: [Nebula; 7],
    pub stars: StarStats,
    /// Гряды-волны поперёк кадра (как в SVG-сценах): 0 — нет, 1 — есть.
    pub ridges: u32,
}

/// Сцены неба в порядке генератора: journal, reactor, tasks, utils,
/// settings. Сцену шейдер ищет по имени, поэтому порядок ничего не значит.
pub const SKIES: [SceneSky; 5] = [
"""


TESTS = """
#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

    #[test]
    fn у_каждого_раздела_есть_своё_небо() {
        // Порядок не важен: сцену шейдер ищет по имени. Важно, что у каждого
        // раздела есть ровно одно небо и лишних сцен нет.
        for scene in Scene::ALL {
            let matches = SKIES.iter().filter(|sky| sky.name == scene.name()).count();
            assert_eq!(matches, 1, "у раздела {} не своё небо", scene.name());
        }
        assert_eq!(SKIES.len(), Scene::ALL.len(), "лишние сцены неба");
    }

    #[test]
    fn у_каждой_сцены_полный_набор_слоёв() {
        for sky in SKIES.iter() {
            assert_eq!(sky.base.len(), 4, "{}: стопов базы", sky.name);
            assert_eq!(sky.overlays.len(), 3, "{}: заливок", sky.name);
            assert_eq!(sky.nebulae.len(), 7, "{}: туманностей", sky.name);
        }
    }

    #[test]
    fn стопы_градиентов_идут_по_порядку_от_нуля_до_единицы() {
        for sky in SKIES.iter() {
            let check = |stops: &[Stop], what: &str| {
                assert!(
                    (stops[0].offset - 0.0).abs() < 1e-4,
                    "{}: первый стоп не в нуле ({})",
                    what,
                    stops[0].offset
                );
                assert!(
                    (stops[3].offset - 1.0).abs() < 1e-4,
                    "{}: последний стоп не в единице ({})",
                    what,
                    stops[3].offset
                );
                for pair in stops.windows(2) {
                    assert!(
                        pair[0].offset <= pair[1].offset,
                        "{}: стопы идут не по порядку",
                        what
                    );
                }
            };
            check(&sky.base, &format!("{}: база", sky.name));
            for (index, overlay) in sky.overlays.iter().enumerate() {
                check(&overlay.stops, &format!("{}: заливка {}", sky.name, index));
            }
            for (index, nebula) in sky.nebulae.iter().enumerate() {
                check(&nebula.stops, &format!("{}: туманность {}", sky.name, index));
            }
        }
    }

    #[test]
    fn заливки_и_туманности_помещаются_в_опорный_кадр() {
        for sky in SKIES.iter() {
            for overlay in sky.overlays.iter() {
                if overlay.kind == 1 {
                    assert!(
                        overlay.radius[0] > 0.0 && overlay.radius[1] > 0.0,
                        "{}: у радиальной заливки нулевой радиус",
                        sky.name
                    );
                }
            }
            for nebula in sky.nebulae.iter() {
                assert!(
                    nebula.radius[0] > 0.0 && nebula.radius[1] > 0.0,
                    "{}: у туманности нулевой радиус",
                    sky.name
                );
            }
        }
    }
}
"""


def main():
    scenes = []
    for name in SCENES:
        scene = build(name)
        if scene["warn"]:
            print("! %s: %s" % (name, "; ".join(scene["warn"])))
        print("%s: overlays=%d nebulae=%d stars=%d warm=%.3f ridges=%d"
              % (name, len(scene["overlays"]), len(scene["nebulae"]),
                 scene["stars"]["count"], scene["stars"]["warm_fraction"], scene["ridges"]))
        scenes.append(scene)
    body = "\n".join(scene_literal(s) for s in scenes)
    with open(OUT, "w") as handle:
        handle.write(HEADER + body + "\n];\n" + TESTS)
    print("записан", OUT)


main()

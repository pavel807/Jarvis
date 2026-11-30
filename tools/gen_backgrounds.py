#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Генератор фонов Джарвиса: небо разделов, дек комнаты, ореол, сканлайны.

Запуск:
    python3 tools/gen_backgrounds.py

Правила, зафиксированные здесь (иначе фон ломается визуально):

* viewBox неба — 1600x1000. Окно 1040x780 режет SVG по
  preserveAspectRatio="xMidYMid slice": слева и справа уходит ~13%.
  Поэтому значимый контент держим в полосе x = 240..1360.
* Свечение ядра реактора — МЯГКИЙ радиальный градиент, полностью внутри
  viewBox. Круг с жёстким краем, вылезающий за нижнюю границу, читается
  как «срезанный реактор» — такого быть не должно.
* Низ неба не уходит в чистый чёрный: под реактором нужен свет, иначе
  нижняя четверть корпуса сливается с фоном и выглядит обрезанной.
* Дек — полоса 1600x260, привязанная к низу окна. Стык с небом мягкий,
  никаких «висящих» штрихов у краёв и жёсткой линии горизонта.
"""

import math
import random
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BG = ROOT / "assets" / "backgrounds"
BG.mkdir(parents=True, exist_ok=True)

W, H = 1600, 1000
SAFE_L, SAFE_R = 240, 1360


def stars(rng, count, ymax, color="#ffffff"):
    """Звёзды + редкие «спутники» с лучами."""
    out = []
    for _ in range(count):
        x = rng.uniform(0, W)
        y = rng.uniform(0, ymax)
        r = rng.choice([0.6, 0.7, 0.9, 1.1, 1.4, 1.8, 2.2])
        a = rng.uniform(0.08, 0.72)
        out.append(
            '<circle cx="%.1f" cy="%.1f" r="%s" fill="%s" opacity="%.2f"/>'
            % (x, y, r, color, a)
        )
    for _ in range(max(4, count // 26)):
        x = rng.uniform(SAFE_L, SAFE_R)
        y = rng.uniform(0, ymax * 0.8)
        s = rng.uniform(7, 13)
        out.append(
            '<g stroke="%s" stroke-opacity=".30" stroke-width=".8">'
            '<path d="M%.1f %.1fH%.1fM%.1f %.1fV%.1f"/></g>'
            '<circle cx="%.1f" cy="%.1f" r="1.8" fill="%s" opacity=".9"/>'
            % (color, x - s, y, x + s, x, y - s, y + s, x, y, color)
        )
    return "".join(out)


def sky(seed, top, mid, hor, acc, acc2, core_x=800.0, core_y=600.0):
    rng = random.Random(seed)
    u = "s%d" % seed
    nebula = []
    for _ in range(5):
        cx = rng.uniform(120, W - 120)
        cy = rng.uniform(80, 600)
        rx = rng.uniform(280, 560)
        ry = rng.uniform(160, 330)
        col = acc if rng.random() < 0.6 else acc2
        op = rng.uniform(0.10, 0.22)
        nebula.append(
            '<ellipse cx="%.0f" cy="%.0f" rx="%.0f" ry="%.0f" fill="url(#%sn)" opacity="%.2f"/>'
            % (cx, cy, rx, ry, u, op)
        )

    ribbons = []
    for i in range(3):
        base = 210 + i * 130 + rng.uniform(-40, 40)
        amp = rng.uniform(40, 90)
        pts = 7
        seg = []
        for k in range(pts + 1):
            x = -120 + (W + 240) * k / pts
            y = base + math.sin(k * 0.9 + i) * amp
            seg.append("%.0f %.0f" % (x, y))
        ribbons.append(
            '<polyline points="%s" fill="none" stroke="%s" stroke-opacity="%.2f" stroke-width="%.1f"/>'
            % (" ".join(seg), acc2, 0.10 - i * 0.02, 1.6 - i * 0.3)
        )

    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" preserveAspectRatio="xMidYMid slice">\n'
        "<defs>\n"
        '<linearGradient id="%sk" x1="0" y1="0" x2="0" y2="1">'
        '<stop offset="0" stop-color="%s"/><stop offset=".52" stop-color="%s"/>'
        '<stop offset=".86" stop-color="%s"/><stop offset="1" stop-color="%s"/></linearGradient>\n'
        '<radialGradient id="%sn" cx=".5" cy=".5" r=".5">'
        '<stop offset="0" stop-color="%s" stop-opacity=".55"/>'
        '<stop offset=".55" stop-color="%s" stop-opacity=".16"/>'
        '<stop offset="1" stop-color="%s" stop-opacity="0"/></radialGradient>\n'
        '<radialGradient id="%sh" cx=".5" cy=".62" r=".62">'
        '<stop offset="0" stop-color="%s" stop-opacity=".42"/>'
        '<stop offset=".5" stop-color="%s" stop-opacity=".12"/>'
        '<stop offset="1" stop-color="%s" stop-opacity="0"/></radialGradient>\n'
        '<radialGradient id="%sc" cx=".5" cy=".5" r=".5">'
        '<stop offset="0" stop-color="#fff7e6" stop-opacity=".32"/>'
        '<stop offset=".34" stop-color="%s" stop-opacity=".20"/>'
        '<stop offset=".68" stop-color="%s" stop-opacity=".06"/>'
        '<stop offset="1" stop-color="%s" stop-opacity="0"/></radialGradient>\n'
        '<radialGradient id="%sf" cx=".5" cy=".5" r=".5">'
        '<stop offset="0" stop-color="%s" stop-opacity=".22"/>'
        '<stop offset=".55" stop-color="%s" stop-opacity=".07"/>'
        '<stop offset="1" stop-color="%s" stop-opacity="0"/></radialGradient>\n'
        '<linearGradient id="%sd" x1="0" y1="0" x2="0" y2="1">'
        '<stop offset="0" stop-color="%s" stop-opacity="0"/>'
        '<stop offset=".55" stop-color="%s" stop-opacity=".26"/>'
        '<stop offset="1" stop-color="%s" stop-opacity=".70"/></linearGradient>\n'
        '<radialGradient id="%sv" cx=".5" cy=".42" r=".78">'
        '<stop offset=".55" stop-color="#000000" stop-opacity="0"/>'
        '<stop offset="1" stop-color="#000000" stop-opacity=".45"/></radialGradient>\n'
        "</defs>\n"
        '<rect width="%d" height="%d" fill="url(#%sk)"/>\n'
        "%s\n"
        '<rect width="%d" height="%d" fill="url(#%sh)"/>\n'
        "%s\n"
        '<g>%s</g>\n'
        '<g fill="%s" opacity=".8">%s</g>\n'
        '<ellipse cx="%.0f" cy="%.0f" rx="330" ry="300" fill="url(#%sc)"/>\n'
        '<ellipse cx="%.0f" cy="%.0f" rx="640" ry="250" fill="url(#%sf)"/>\n'
        '<rect y="340" width="%d" height="%d" fill="url(#%sd)"/>\n'
        '<rect width="%d" height="%d" fill="url(#%sv)"/>\n'
        "</svg>\n"
        % (
            W, H,
            u, top, mid, hor, hor,
            u, acc, acc, acc,
            u, acc, acc, acc,
            u, acc, acc, acc,
            u, acc2, acc2, acc2,
            u, top, top, top,
            u,
            W, H, u,
            "".join(nebula),
            W, H, u,
            "".join(ribbons),
            stars(rng, 190, 640),
            acc, stars(rng, 34, 600, acc),
            core_x, core_y, u,
            core_x, core_y + 330, u,
            W, H - 340, u,
            W, H, u,
        )
    )


def deck():
    """Полоса пола: мягкий стык, сетка, отражение. Без висящих штрихов."""
    grid = []
    for y in (108, 152, 200, 236):
        grid.append('<path d="M0 %dH1600"/>' % y)
    for x in (-260, 140, 460, 700, 800, 900, 1140, 1460, 1860):
        grid.append('<path d="M800 46L%d 260"/>' % x)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 260" preserveAspectRatio="xMidYMax slice">\n'
        "<defs>\n"
        '<linearGradient id="df" x1="0" y1="0" x2="0" y2="1">'
        '<stop offset="0" stop-color="#05050a" stop-opacity="0"/>'
        '<stop offset=".28" stop-color="#07070e" stop-opacity=".55"/>'
        '<stop offset=".62" stop-color="#05050a" stop-opacity=".86"/>'
        '<stop offset="1" stop-color="#030306"/></linearGradient>\n'
        '<linearGradient id="dg" x1="0" y1="0" x2="1" y2="0">'
        '<stop offset="0" stop-color="#ff2e88" stop-opacity="0"/>'
        '<stop offset=".5" stop-color="#ff2e88" stop-opacity=".28"/>'
        '<stop offset="1" stop-color="#22e1ff" stop-opacity="0"/></linearGradient>\n'
        '<radialGradient id="dr" cx=".5" cy=".5" r=".5">'
        '<stop offset="0" stop-color="#ff2e88" stop-opacity=".18"/>'
        '<stop offset=".55" stop-color="#ff2e88" stop-opacity=".06"/>'
        '<stop offset="1" stop-color="#ff2e88" stop-opacity="0"/></radialGradient>\n'
        '<linearGradient id="dh" x1="0" y1="0" x2="1" y2="0">'
        '<stop offset="0" stop-color="#22e1ff" stop-opacity="0"/>'
        '<stop offset=".5" stop-color="#9be8ff" stop-opacity=".20"/>'
        '<stop offset="1" stop-color="#22e1ff" stop-opacity="0"/></linearGradient>\n'
        "</defs>\n"
        '<rect width="1600" height="260" fill="url(#df)"/>\n'
        '<g stroke="#ffffff" stroke-opacity=".045" fill="none">%s</g>\n'
        '<rect x="0" y="43" width="1600" height="1" fill="url(#dg)"/>\n'
        '<rect x="0" y="44" width="1600" height="1" fill="url(#dh)"/>\n'
        '<ellipse cx="800" cy="236" rx="520" ry="40" fill="url(#dr)"/>\n'
        "</svg>\n" % "".join(grid)
    )


ORB = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 240" preserveAspectRatio="xMidYMid meet">\n'
    '<defs><radialGradient id="orb-g" cx=".5" cy=".5" r=".5">\n'
    '<stop offset="0" stop-color="#fff7e6" stop-opacity=".55"/>\n'
    '<stop offset=".22" stop-color="#9be8ff" stop-opacity=".34"/>\n'
    '<stop offset=".55" stop-color="#22e1ff" stop-opacity=".14"/>\n'
    '<stop offset=".82" stop-color="#ff2e88" stop-opacity=".05"/>\n'
    '<stop offset="1" stop-color="#ff2e88" stop-opacity="0"/>\n'
    "</radialGradient></defs>\n"
    '<circle cx="120" cy="120" r="120" fill="url(#orb-g)"/>\n'
    "</svg>\n"
)

SCAN = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8" preserveAspectRatio="none">\n'
    '<rect width="8" height="8" fill="#000000" fill-opacity="0"/>\n'
    '<rect y="0" width="8" height="1" fill="#000000" fill-opacity=".14"/>\n'
    '<rect y="4" width="8" height="1" fill="#ffffff" fill-opacity=".012"/>\n'
    "</svg>\n"
)

SKIES = {
    # имя        seed  верх      середина   горизонт   акцент    второй
    "reactor": (11, "#07070f", "#171233", "#43164a", "#ff2e88", "#22e1ff"),
    "tasks": (37, "#0a0710", "#241231", "#45211a", "#ffb03a", "#ff2e88"),
    "utils": (51, "#05080f", "#0d1c31", "#123c4c", "#22e1ff", "#46e39b"),
    "journal": (23, "#060a0c", "#0d2027", "#12403a", "#46e39b", "#22e1ff"),
    "settings": (67, "#08070f", "#1a1430", "#2d1a40", "#a06bff", "#ff2e88"),
}


def main():
    for name, args in SKIES.items():
        path = BG / ("scene-sky-%s.svg" % name)
        path.write_text(sky(*args), encoding="utf-8")
        print("OK", path.relative_to(ROOT))
    path = BG / "scene-deck-room.svg"
    path.write_text(deck(), encoding="utf-8")
    print("OK", path.relative_to(ROOT))
    for name, content in (("orb-glow.svg", ORB), ("gt-scan.svg", SCAN)):
        path = BG / name
        path.write_text(content, encoding="utf-8")
        print("OK", path.relative_to(ROOT))


if __name__ == "__main__":
    main()

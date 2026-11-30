#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Крупные удобные кнопки + высокодетализированные фоны. Запуск: python3 tools/upgrade_ui_and_scenes.py"""

import os
import random
import re
from pathlib import Path

# ===========================================================================
# 1. UI: кнопки
# ===========================================================================

UI = Path("src/ui.rs")
s = UI.read_text()
n = 0


def sub(pat, rep, flags=0):
    global s, n
    s, k = re.subn(pat, rep, s, flags=flags)
    n += k


# Ghost-кнопка: видимая поверхность + граница + высота 36.
sub(r'fn ghost_button.*?\n\}', '''fn ghost_button(id: impl Into<gpui_kit::ElementId>, s: &Skin, cx: &gpui_kit::App) -> Button {
    let variant = ButtonCustomVariant::new(cx)
        .color(s.fg.opacity(0.40))
        .foreground(s.fg.opacity(0.88))
        .hover(s.fg.opacity(0.14))
        .active(s.fg.opacity(0.20));
    Button::new(id)
        .custom(variant)
        .with_size(px(36.))
        .px(px(16.))
        .rounded(px(12.))
        .border_1()
        .border_color(s.hairline_strong)
}''', re.S)

# Accent: плотная магента с границей, высота 36.
sub(r'fn accent_button.*?\n\}', '''fn accent_button(id: impl Into<gpui_kit::ElementId>, s: &Skin, cx: &gpui_kit::App) -> Button {
    let variant = ButtonCustomVariant::new(cx)
        .color(s.accent)
        .foreground(s.accent_light)
        .hover(s.accent.opacity(0.32))
        .active(s.accent.opacity(0.44));
    Button::new(id)
        .custom(variant)
        .with_size(px(36.))
        .px(px(18.))
        .rounded(px(12.))
        .border_1()
        .border_color(s.accent.opacity(0.55))
}''', re.S)

# Danger: нейтральная в покое, красная на hover, высота 36.
sub(r'fn danger_button.*?\n\}', '''fn danger_button(id: impl Into<gpui_kit::ElementId>, s: &Skin, cx: &gpui_kit::App) -> Button {
    let variant = ButtonCustomVariant::new(cx)
        .color(s.danger.opacity(0.30))
        .foreground(s.fg.opacity(0.85))
        .hover(s.danger.opacity(0.22))
        .active(s.danger.opacity(0.32));
    Button::new(id)
        .custom(variant)
        .with_size(px(36.))
        .px(px(16.))
        .rounded(px(12.))
        .border_1()
        .border_color(s.hairline)
}''', re.S)

# Все мелкие размеры — в комфортные.
sub(r'\.xsmall\(\)', '.with_size(px(30.))')
sub(r'\.small\(\)', '.with_size(px(36.))')

# Кнопки действий растягиваются на всю строку — крупные зоны нажатия.
sub(r'(let (?:mic_request|llm_reload|api_test|stop_speech) = [a-z_]+_button\("[a-z-]+", &s, cx\)\n        \.with_size\(px\(36\.\)\))',
    r'\1\n        .flex_1()')

# Кнопка каталога — на всю ширину карточки.
sub(r'(let open_dir = ghost_button\("open-models-dir", &s, cx\)\n        \.with_size\(px\(36\.\)\))',
    r'\1\n        .w_full()')

# Воздух между кнопками действий.
sub(r'(\.flex_wrap\(\)\n        \.gap\(px\()8(\.\))', r'\g<1>10\g<2>')

# Док: крупнее круги и подписи.
sub(r'\.clamp\(30\., 104\.\)', '.clamp(40., 112.)')
sub(r'(let caption = div\(\)\n            \.font_family\(Tokens::MONO\)\n            \.text_size\(px\()9(\.\))', r'\g<1>10\g<2>')
sub(r'\.px\(px\(12\.\)\)\n            \.py\(px\(6\.\)\)', '.px(px(14.))\n            .py(px(8.))')

# Путь каталога читается, а не шепчет.
sub(r'\.text_size\(px\(10\.\)\)\n                    \.text_color\(s\.muted\)\n                    \.child\(cwd\)',
    '.text_size(px(12.))\n                    .text_color(s.muted)\n                    .child(cwd)')

# Крестик удаления задачи — заметнее.
sub(r'Icon::new\(IconName::Close\)\.with_size\(px\(16\.\)\)',
    'Icon::new(IconName::Close).with_size(px(18.))')

bak = UI.with_suffix(".rs.bak4")
if not bak.exists():
    bak.write_text(UI.read_text())
UI.write_text(s)
print(f"src/ui.rs: {n} правок")

# ===========================================================================
# 2. Фоны: высокодетализированные SVG
# ===========================================================================


def find_dir(filename):
    for root, dirs, files in os.walk("."):
        dirs[:] = [d for d in dirs if d not in {"target", ".git", "node_modules"}]
        if filename in files:
            return Path(root)
    return None


BG = find_dir("scene-sky-reactor.svg") or Path("assets/backgrounds")
BG.mkdir(parents=True, exist_ok=True)
ORB = find_dir("orb-glow.svg") or BG
SCAN = find_dir("gt-scan.svg") or BG


def stars(rng, count, w, ymax, color):
    out = []
    for _ in range(count):
        x = rng.uniform(0, w)
        y = rng.uniform(0, ymax)
        r = rng.choice([0.7, 0.9, 1.1, 1.4, 1.7, 2.1])
        o = rng.uniform(0.12, 0.7)
        out.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{r}" fill="{color}" opacity="{o:.2f}"/>')
    return "".join(out)


def flares(rng, count):
    out = []
    for _ in range(count):
        x = rng.uniform(120, 1480)
        y = rng.uniform(60, 420)
        r = rng.uniform(6, 13)
        out.append(
            f'<g stroke="#ffffff" stroke-opacity=".32" stroke-width=".8">'
            f'<path d="M{x - r:.1f} {y:.1f}H{x + r:.1f}M{x:.1f} {y - r:.1f}V{y + r:.1f}"/></g>'
            f'<circle cx="{x:.1f}" cy="{y:.1f}" r="1.8" fill="#ffffff" opacity=".9"/>'
        )
    return "".join(out)


def sky(seed, top, mid, hor, acc, acc2):
    rng = random.Random(seed)
    w = 1600
    grid_h = "".join(f'<path d="M0 {y}H1600"/>' for y in range(872, 1000, 16))
    grid_r = "".join(f'<path d="M800 872L{x} 1000"/>' for x in [-400, 0, 300, 550, 800, 1050, 1300, 1600, 2000])
    const = " ".join(f"{rng.uniform(150, 1450):.0f},{rng.uniform(80, 420):.0f}" for _ in range(7))
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 1000" preserveAspectRatio="xMidYMin slice">
<defs>
<linearGradient id="base" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset=".55" stop-color="{mid}"/><stop offset="1" stop-color="{hor}"/></linearGradient>
<radialGradient id="horizon" cx=".5" cy=".88" r=".8"><stop offset="0" stop-color="{acc}" stop-opacity=".55"/><stop offset=".45" stop-color="{acc}" stop-opacity=".16"/><stop offset="1" stop-color="{acc}" stop-opacity="0"/></radialGradient>
<radialGradient id="neb1" cx=".5" cy=".5" r=".5"><stop offset="0" stop-color="{acc}" stop-opacity=".20"/><stop offset="1" stop-color="{acc}" stop-opacity="0"/></radialGradient>
<radialGradient id="neb2" cx=".5" cy=".5" r=".5"><stop offset="0" stop-color="{acc2}" stop-opacity=".16"/><stop offset="1" stop-color="{acc2}" stop-opacity="0"/></radialGradient>
<radialGradient id="core" cx=".5" cy=".5" r=".5"><stop offset="0" stop-color="#fff7e6" stop-opacity=".9"/><stop offset=".4" stop-color="{acc}" stop-opacity=".5"/><stop offset="1" stop-color="{acc}" stop-opacity="0"/></radialGradient>
<linearGradient id="aurora" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="{acc2}" stop-opacity="0"/><stop offset=".5" stop-color="{acc2}" stop-opacity=".5"/><stop offset="1" stop-color="{acc}" stop-opacity="0"/></linearGradient>
<linearGradient id="fade" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#05050a" stop-opacity="0"/><stop offset="1" stop-color="#05050a" stop-opacity=".92"/></linearGradient>
<radialGradient id="vig" cx=".5" cy=".45" r=".75"><stop offset=".6" stop-color="#000000" stop-opacity="0"/><stop offset="1" stop-color="#000000" stop-opacity=".5"/></radialGradient>
</defs>
<rect width="1600" height="1000" fill="url(#base)"/>
<ellipse cx="380" cy="240" rx="520" ry="300" fill="url(#neb1)"/>
<ellipse cx="1240" cy="180" rx="460" ry="260" fill="url(#neb2)"/>
<ellipse cx="820" cy="420" rx="700" ry="330" fill="url(#neb1)" opacity=".6"/>
<rect width="1600" height="1000" fill="url(#horizon)"/>
<path d="M0 300 C 300 220 520 340 800 260 C 1080 180 1300 300 1600 220 L1600 340 C 1300 420 1080 300 800 380 C 520 460 300 340 0 420 Z" fill="url(#aurora)" opacity=".10"/>
<path d="M0 480 C 340 420 600 520 900 450 C 1200 380 1400 480 1600 420 L1600 500 C 1400 560 1200 460 900 530 C 600 600 340 500 0 560 Z" fill="url(#aurora)" opacity=".07"/>
<g>{stars(rng, 110, w, 620, "#ffffff")}{stars(rng, 26, w, 560, acc)}{flares(rng, 5)}</g>
<polyline points="{const}" fill="none" stroke="{acc2}" stroke-opacity=".14" stroke-width="1"/>
<circle cx="800" cy="872" r="250" fill="url(#core)" opacity=".8"/>
<circle cx="800" cy="872" r="300" fill="none" stroke="{acc}" stroke-opacity=".12" stroke-dasharray="3 9"/>
<circle cx="800" cy="872" r="360" fill="none" stroke="{acc2}" stroke-opacity=".08" stroke-dasharray="2 12"/>
<g stroke="{acc}" stroke-opacity=".09" fill="none">{grid_h}{grid_r}</g>
<rect y="620" width="1600" height="380" fill="url(#fade)"/>
<rect width="1600" height="1000" fill="url(#vig)"/>
</svg>
'''


def deck():
    rng = random.Random(7)
    grid_h = "".join(f'<path d="M0 {y}H1600"/>' for y in [96, 128, 164, 204, 248])
    grid_r = "".join(f'<path d="M800 58L{x} 260"/>' for x in [-200, 200, 520, 800, 1080, 1400, 1800])
    dust = "".join(
        f'<circle cx="{rng.uniform(0, 1600):.0f}" cy="{rng.uniform(70, 250):.0f}" '
        f'r="{rng.choice([0.7, 1.0, 1.3])}" fill="#9be8ff" opacity="{rng.uniform(.05, .2):.2f}"/>'
        for _ in range(26)
    )
    return '''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 260" preserveAspectRatio="xMidYMax slice">
<defs>
<linearGradient id="floor" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#0c0c14" stop-opacity="0"/><stop offset=".35" stop-color="#0a0a10" stop-opacity=".85"/><stop offset="1" stop-color="#050508"/></linearGradient>
<linearGradient id="edge" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#ff2e88" stop-opacity="0"/><stop offset=".5" stop-color="#ff2e88" stop-opacity=".26"/><stop offset="1" stop-color="#22e1ff" stop-opacity="0"/></linearGradient>
<linearGradient id="pylon" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#22e1ff" stop-opacity="0"/><stop offset=".5" stop-color="#22e1ff" stop-opacity=".35"/><stop offset="1" stop-color="#22e1ff" stop-opacity="0"/></linearGradient>
<radialGradient id="reflect" cx=".5" cy=".5" r=".5"><stop offset="0" stop-color="#ff2e88" stop-opacity=".14"/><stop offset="1" stop-color="#ff2e88" stop-opacity="0"/></radialGradient>
</defs>
<rect width="1600" height="260" fill="url(#floor)"/>
<rect x="0" y="58" width="1600" height="1.5" fill="url(#edge)"/>
<g stroke="#ffffff" stroke-opacity=".05" fill="none">''' + grid_h + grid_r + '''</g>
<rect x="58" y="18" width="10" height="44" fill="url(#pylon)"/>
<rect x="1532" y="18" width="10" height="44" fill="url(#pylon)"/>
<ellipse cx="800" cy="252" rx="620" ry="42" fill="url(#reflect)"/>
<g fill="#22e1ff" opacity=".55"><rect x="140" y="54" width="26" height="2"/><rect x="1434" y="54" width="26" height="2"/></g>
<g fill="#ff2e88" opacity=".55"><rect x="470" y="54" width="14" height="2"/><rect x="1116" y="54" width="14" height="2"/></g>
<g>''' + dust + '''</g>
</svg>
'''


ORB_SVG = '''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 248 204" preserveAspectRatio="xMidYMid meet">
<defs><radialGradient id="orb-g" cx=".5" cy=".5" r=".5">
<stop offset="0" stop-color="#9be8ff" stop-opacity=".9"/>
<stop offset=".35" stop-color="#22e1ff" stop-opacity=".45"/>
<stop offset=".7" stop-color="#ff2e88" stop-opacity=".18"/>
<stop offset="1" stop-color="#ff2e88" stop-opacity="0"/>
</radialGradient></defs>
<ellipse cx="124" cy="102" rx="122" ry="100" fill="url(#orb-g)"/>
</svg>
'''

SCAN_SVG = '''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8" preserveAspectRatio="none">
<rect width="8" height="8" fill="#000000" fill-opacity="0"/>
<rect y="0" width="8" height="1" fill="#000000" fill-opacity=".16"/>
<rect y="4" width="8" height="1" fill="#ffffff" fill-opacity=".012"/>
</svg>
'''

scenes = {
    "scene-sky-reactor.svg": sky(11, "#07070f", "#141031", "#3d1140", "#ff2e88", "#22e1ff"),
    "scene-sky-journal.svg": sky(23, "#060a0c", "#0d2027", "#12403a", "#46e39b", "#22e1ff"),
    "scene-sky-tasks.svg": sky(37, "#0a0710", "#241231", "#40201a", "#ffb03a", "#ff2e88"),
    "scene-sky-utils.svg": sky(51, "#05080f", "#0d1c31", "#123a4a", "#22e1ff", "#46e39b"),
    "scene-sky-settings.svg": sky(67, "#08070f", "#1a1430", "#2c1a3d", "#a06bff", "#ff2e88"),
    "scene-deck-room.svg": deck(),
}
for name, content in scenes.items():
    (BG / name).write_text(content)
    print(f"фон: {BG / name}")

(ORB / "orb-glow.svg").write_text(ORB_SVG)
(SCAN / "gt-scan.svg").write_text(SCAN_SVG)
print("orb-glow.svg и gt-scan.svg обновлены")
print("Готово. cargo check && cargo run --release")

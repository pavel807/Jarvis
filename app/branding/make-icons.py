#!/usr/bin/env python3
"""Значок приложения J.A.R.V.I.S.

Источник — branding/core.png: тот самый реактор, который рисует интерфейс.
Он снят с живого экрана (scripts/capture-core.mjs) и обрезан от фона.

Отсюда собирается весь набор: плитка для macOS/Windows, .icns, .ico,
логотипы Windows Store, фавикон и маленькая отметка для заголовка окна.

Требуется Pillow; iconutil и ImageMagick нужны только для .icns и .ico.
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent
PROJECT = ROOT.parent.parent
BRANDING = ROOT
ICONS = PROJECT / "app" / "src-tauri" / "icons"
STATIC = PROJECT / "app" / "static"
ASSETS = PROJECT / "app" / "src" / "lib" / "assets"

# Палитра прибора: глубокая ночь и один живой сигнал.
TILE = (10, 20, 36, 255)
TILE_EDGE = (165, 194, 235, 34)
GLOW = (77, 141, 255, 52)

TILE_INSET = 64
TILE_SIZE = 896
TILE_RADIUS = 196
CORE_SIZE = 588


def load_core() -> Image.Image:
    core = Image.open(BRANDING / "core.png").convert("RGBA")
    return core


def tile(core: Image.Image, size: int) -> Image.Image:
    """Плитка со знаком: глубокая ночь, ядро и мягкое свечение."""
    scale = size / 1024
    tile_img = Image.new("RGBA", (size, size), (0, 0, 0, 0))

    # Свечение вокруг ядра: не украшение, а то, что ядро действино светится.
    glow = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    r = int(CORE_SIZE * 0.62 * scale)
    gd.ellipse(
        [size // 2 - r, size // 2 - r, size // 2 + r, size // 2 + r],
        fill=GLOW,
    )
    glow = glow.filter(ImageFilter.GaussianBlur(radius=max(1, int(26 * scale))))
    tile_img.alpha_composite(glow)

    # Плитка.
    shape = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    sd = ImageDraw.Draw(shape)
    pad = int(TILE_INSET * scale)
    sd.rounded_rectangle(
        [pad, pad, size - pad - 1, size - pad - 1],
        radius=int(TILE_RADIUS * scale),
        fill=TILE,
    )
    tile_img.alpha_composite(shape)

    # Волосяная линия по краю — прибор виден даже на светлом фоне.
    edge = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    ed = ImageDraw.Draw(edge)
    inner = int((TILE_INSET + 5) * scale)
    ed.rounded_rectangle(
        [inner, inner, size - inner - 1, size - inner - 1],
        radius=int((TILE_RADIUS - 5) * scale),
        outline=TILE_EDGE,
        width=max(1, int(4 * scale)),
    )
    tile_img.alpha_composite(edge)

    # Ядро.
    mark = core.resize(
        (int(CORE_SIZE * scale), int(CORE_SIZE * scale)), Image.LANCZOS
    )
    tile_img.alpha_composite(mark, ((size - mark.width) // 2, (size - mark.height) // 2))
    return tile_img


def recolor(core: Image.Image) -> Image.Image:
    """Точки ядра — от сигнального синего по краю к почти белому в центре."""
    arr = np.asarray(core).astype(np.float32) / 255.0
    alpha = arr[..., 3]
    lum = (
        arr[..., :3] * np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    ).sum(axis=2)
    t = np.clip((lum - 0.46) / 0.38, 0.0, 1.0)[..., None]
    lo = np.array([40, 100, 214], dtype=np.float32)
    hi = np.array([214, 230, 255], dtype=np.float32)
    rgb = lo + (hi - lo) * (t ** 0.85)
    out = np.dstack([rgb, alpha * 255.0]).astype(np.uint8)
    return Image.fromarray(out)


def main() -> int:
    core = recolor(load_core())

    sizes = [16, 32, 64, 128, 256, 512, 1024]
    rendered = {}
    for s in sizes:
        rendered[s] = tile(core, s)

    ICONS.mkdir(parents=True, exist_ok=True)
    STATIC.mkdir(parents=True, exist_ok=True)
    ASSETS.mkdir(parents=True, exist_ok=True)

    rendered[1024].save(ICONS / "icon.png")
    rendered[32].save(ICONS / "32x32.png")
    rendered[128].save(ICONS / "128x128.png")
    rendered[256].save(ICONS / "128x128@2x.png")
    rendered[64].save(STATIC / "favicon.png")

    # Отметка в заголовке окна и в онбординге: то же ядро, только знак.
    core.resize((128, 128), Image.LANCZOS).save(ASSETS / "core.png")

    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        iconset = tmp_path / "icon.iconset"
        iconset.mkdir()
        for name, size in [
            ("icon_16x16.png", 16),
            ("icon_16x16@2x.png", 32),
            ("icon_32x32.png", 32),
            ("icon_32x32@2x.png", 64),
            ("icon_128x128.png", 128),
            ("icon_128x128@2x.png", 256),
            ("icon_256x256.png", 256),
            ("icon_256x256@2x.png", 512),
            ("icon_512x512.png", 512),
            ("icon_512x512@2x.png", 1024),
        ]:
            rendered[size].save(iconset / name)

        if shutil.which("iconutil"):
            subprocess.run(
                ["iconutil", "-c", "icns", str(iconset), "-o", str(ICONS / "icon.icns")],
                check=True,
            )
        else:
            print("iconutil не найден — .icns пропущен", file=sys.stderr)

        if shutil.which("magick"):
            ico_src = tmp_path / "icon-256.png"
            rendered[256].save(ico_src)
            subprocess.run(
                [
                    "magick",
                    str(ico_src),
                    "-define",
                    "icon:auto-resize=256,128,64,48,32,16",
                    str(ICONS / "icon.ico"),
                ],
                check=True,
            )
        else:
            print("ImageMagick не найден — .ico пропущен", file=sys.stderr)

    # Логотипы Windows Store: только ядро, прозрачный фон.
    for s in (30, 44, 71, 89, 107, 142, 150, 284, 310):
        mark = core.resize((int(s * 0.92), int(s * 0.92)), Image.LANCZOS)
        out = Image.new("RGBA", (s, s), (0, 0, 0, 0))
        out.alpha_composite(mark, ((s - mark.width) // 2, (s - mark.height) // 2))
        out.save(ICONS / f"Square{s}x{s}Logo.png")
    store = Image.new("RGBA", (50, 50), (0, 0, 0, 0))
    mark = core.resize((46, 46), Image.LANCZOS)
    store.alpha_composite(mark, (2, 2))
    store.save(ICONS / "StoreLogo.png")

    print(f"Значки пересобраны: {ICONS}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

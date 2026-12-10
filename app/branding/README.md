# Значок приложения

Значок J.A.R.V.I.S — это тот же реактор, который рисует интерфейс. Никакого
отдельного рисунка: плитка собирается из снимка живого экрана, поэтому
значок и ядро в окне всегда совпадают.

## Файлы

| файл | что это |
|---|---|
| `core.png` | источник: ядро, снятое с экрана, на прозрачном фоне |
| `capture-core.mjs` | снимает ядро с работающего интерфейса |
| `make-icons.py` | собирает из `core.png` весь набор значков |

## Как пересобрать

```bash
cd app
bun run build                       # интерфейс должен быть собран
node branding/capture-core.mjs      # снимок ядра -> branding/core-raw.png
python3 branding/make-icons.py      # весь набор -> src-tauri/icons, static, assets
```

`make-icons.py` кладёт:

- `src-tauri/icons/icon.png`, `32x32.png`, `128x128.png`, `128x128@2x.png`
- `src-tauri/icons/icon.icns` (macOS, через `iconutil`)
- `src-tauri/icons/icon.ico` (Windows, через ImageMagick)
- `src-tauri/icons/Square*Logo.png` и `StoreLogo.png` — знак без плитки
- `static/favicon.png`
- `src/lib/assets/core.png` — маленькая отметка в заголовке окна

## Требования

Pillow обязателен. `iconutil` входит в macOS, ImageMagick нужен только для
`.ico`; без него скрипт соберёт всё остальное и скажет об этом.
`capture-core.mjs` требует Playwright с Chromium.

## Цвета

Палитра прибора: плитка `#0a1424`, волосяная линия по краю, ядро — от
сигнального синего `#2864d6` по краю до почти белого `#d6e6ff` в центре.
Свечение вокруг ядра намеренно слабое: ядро и так живое.

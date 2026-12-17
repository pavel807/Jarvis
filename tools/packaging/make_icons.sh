#!/usr/bin/env bash
# Пересборка иконок приложения из векторного источника.
#
# Источник: resources/icons/icon.svg (1024×1024, скруглённый квадрат).
# Выход:
#   resources/icons/icon.png        — 1024×1024 для Linux/упаковщика
#   resources/icons/icon.icns       — macOS (все размеры 16…1024)
#   resources/icons/icon.ico        — Windows (16…256)
#   resources/icons/32x32.png       — Linux hicolor
#   resources/icons/128x128.png     — Linux hicolor
#   resources/icons/128x128@2x.png  — Linux hicolor (256)
#   resources/icons/icon-ios.svg    — квадратный вариант без скруглений
#   resources/icons/icon-ios.png    — 1024×1024 для iOS
#
# Зависимости: rsvg-convert (librsvg), iconutil (macOS), ImageMagick.
set -euo pipefail
cd "$(dirname "$0")/../.."

icons="resources/icons"
svg="$icons/icon.svg"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

render() { # <size> <out>
  rsvg-convert -w "$1" -h "$1" "$svg" -o "$2"
}

echo "🎨 Рендер 1024×1024"
render 1024 "$icons/icon.png"
render 32 "$icons/32x32.png"
render 128 "$icons/128x128.png"
render 256 "$icons/128x128@2x.png"

# iOS: система сама скругляет углы, поэтому исходник — без радиуса.
sed 's/rx="228"/rx="0"/g' "$svg" > "$icons/icon-ios.svg"
rsvg-convert -w 1024 -h 1024 "$icons/icon-ios.svg" -o "$icons/icon-ios.png"

echo "🍎 icon.icns"
set_dir="$tmp/icon.iconset"
mkdir -p "$set_dir"
render 16 "$set_dir/icon_16x16.png"
render 32 "$set_dir/icon_16x16@2x.png"
render 32 "$set_dir/icon_32x32.png"
render 64 "$set_dir/icon_32x32@2x.png"
render 128 "$set_dir/icon_128x128.png"
render 256 "$set_dir/icon_128x128@2x.png"
render 256 "$set_dir/icon_256x256.png"
render 512 "$set_dir/icon_256x256@2x.png"
render 512 "$set_dir/icon_512x512.png"
cp "$icons/icon.png" "$set_dir/icon_512x512@2x.png"
iconutil -c icns "$set_dir" -o "$icons/icon.icns"

echo "🪟 icon.ico"
if command -v magick >/dev/null 2>&1; then
  magick "$icons/icon.png" -define icon:auto-resize=256,128,64,48,32,16 "$icons/icon.ico"
elif command -v convert >/dev/null 2>&1; then
  convert "$icons/icon.png" -define icon:auto-resize=256,128,64,48,32,16 "$icons/icon.ico"
else
  echo "⚠️  ImageMagick не найден — icon.ico пропущен" >&2
fi

echo "✅ Готово:"
ls -lh "$icons"/icon.png "$icons"/icon.icns "$icons"/icon.ico 2>/dev/null || true

#!/usr/bin/env bash
# Собирает macOS-бандл Jarvis.app из готового release-бинарника.
#
# Зачем свой скрипт, а не cargo-packager: packager ставится через
# `cargo install` (минуты на каждом CI-запуске) и тянет свои зависимости.
# Бандл устроен просто: бинарник + Info.plist + иконка + библиотека
# audio.cpp (её ищет rpath @executable_path/../Resources) + payload с
# ассетами интерфейса.
#
# Зачем .app, а не голый бинарник: запущенный из Finder голый бинарник
# открывает окно Терминала. Бандл запускается как обычное приложение —
# окно GUI сразу, без консоли.
#
# Использование:
#   bash scripts/make_macos_app.sh [каталог_для_бандла]
set -euo pipefail
cd "$(dirname "$0")/.."

OUT="${1:-dist}"
APP="$OUT/Jarvis.app"
BIN="target/release/jarvis"

if [ ! -f "$BIN" ]; then
  echo "❌ Нет $BIN — сначала: cargo build --release -p jarvis" >&2
  exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/payload"

cp "$BIN" "$APP/Contents/MacOS/Jarvis"
chmod +x "$APP/Contents/MacOS/Jarvis"

# Иконка приложения.
if [ -f resources/icons/icon.icns ]; then
  cp resources/icons/icon.icns "$APP/Contents/Resources/"
fi

# Библиотека audio.cpp: rpath @executable_path/../Resources.
for lib in target/release/libaudiocpp*; do
  [ -f "$lib" ] && cp -p "$lib" "$APP/Contents/Resources/"
done

# Payload с ассетами интерфейса: приложение распаковывает его при первом
# запуске (см. find_payload в src/logic.rs).
if [ -f payload/jarvis-data.tar.gz ]; then
  cp payload/jarvis-data.tar.gz "$APP/Contents/Resources/payload/"
fi

VERSION="$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')"
BUNDLE_ID="com.soshimi.jarvis"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Jarvis</string>
  <key>CFBundleDisplayName</key><string>Джарвис</string>
  <key>CFBundleExecutable</key><string>Jarvis</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Джарвис — Soshimi Software</string>
  <key>NSMicrophoneUsageDescription</key><string>Джарвис слушает микрофон: слышит фразу-активацию и распознаёт речь.</string>
</dict>
</plist>
PLIST

# Проверка: без бинарника и Info.plist macOS не запустит бандл.
test -x "$APP/Contents/MacOS/Jarvis" || { echo "❌ нет бинарника в бандле" >&2; exit 1; }
test -f "$APP/Contents/Info.plist" || { echo "❌ нет Info.plist" >&2; exit 1; }

echo "✅ $APP (версия $VERSION)"

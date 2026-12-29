#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
test -x Jarvis.app/Contents/MacOS/Jarvis
out="${JARVIS_RELEASE_DIR:-$PWD/release-files}"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
ditto -c -k --sequesterRsrc --keepParent Jarvis.app "$out/Jarvis-macOS-arm64-portable.zip"
pkgbuild --component "$PWD/Jarvis.app" --install-location /Applications --identifier local.jarvis.adaptive.voice.pkg \
  --version "$(plutil -extract CFBundleVersion raw -o - Jarvis.app/Contents/Info.plist)" "$out/Jarvis-macOS-arm64.pkg"
pkgutil --expand "$out/Jarvis-macOS-arm64.pkg" "$work/package"
python3 -m venv "$work/venv"
"$work/venv/bin/python" -m pip install --disable-pip-version-check 'dmgbuild==1.6.6'
export JARVIS_DMG_BACKGROUND="$work/background.tiff"
xcrun swift tools/packaging/Backdrop.swift "$JARVIS_DMG_BACKGROUND"
dmg="$out/Jarvis-macOS-arm64.dmg"
"$work/venv/bin/dmgbuild" -s tools/packaging/dmg-settings.py Jarvis "$work/Jarvis.dmg"
hdiutil verify "$work/Jarvis.dmg"
mv "$work/Jarvis.dmg" "$dmg"

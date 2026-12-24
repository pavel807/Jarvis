#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
bin="${1:-$PWD/target/release/jarvis-ui}"
[[ -x "$bin" && -f "$bin" ]] || { echo 'Сначала выполните cargo build --release -p jarvis-ui'; exit 1; }
bin=$(realpath "$bin")
if [[ ${bin##*/} == jarvis-ui ]]; then
    # Keep audio.cpp next to the executable and replace the old build only after copying.
    tmp=$(mktemp "${bin%/*}/.jarvis.XXXXXX")
    trap 'rm -f "$tmp"' EXIT
    install -m 755 "$bin" "$tmp"
    mv -f "$tmp" "${bin%/*}/Jarvis"
    bin="${bin%/*}/Jarvis"
fi
data="${XDG_DATA_HOME:-$HOME/.local/share}"
id=local.jarvis.adaptive.voice
mkdir -p "$data/applications" "$data/icons/hicolor/512x512/apps"
install -m 644 crates/jarvis-ui/assets/app/Jarvis.png "$data/icons/hicolor/512x512/apps/$id.png"
[[ "$bin" != *[$'\r\n']* && "$bin" != *'"'* && "$bin" != *'$'* && "$bin" != *'%'* && "$bin" != *'\'* && "$bin" != *'`'* ]] || { echo "Переместите программу в папку без специальных символов"; exit 1; }
cat > "$data/applications/$id.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Jarvis
Exec="$bin"
Icon=$id
StartupWMClass=$id
Categories=AudioVideo;Utility;
Terminal=false
DESKTOP
echo "Готово — $data/applications/$id.desktop"

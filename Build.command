#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ "$(uname -s)" == Darwin ]] || fail "Этот скрипт собирает приложение на Mac."
command -v cargo >/dev/null || fail "Установите стабильный Rust через rustup.rs"
xcrun --find clang >/dev/null 2>&1 || fail "Установите Xcode и выберите его в настройках разработчика."
xcrun --find metal >/dev/null 2>&1 || fail "Установите Metal Toolchain в компонентах Xcode."
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.2}"
unset DOCS_RS AUDIOCPP_SKIP_LINK
out="$PWD/target"
mkdir -p "$out"
stage="$(mktemp -d "$out/bundle.XXXXXX")"
# Only discard a previous bundle once its verified replacement is in place.
previous="$stage/previous.app"
cleanup() {
  if [[ -d "$previous" && ! -e "$dest" ]]; then
    mv "$previous" "$original" || { echo "Предыдущая сборка сохранена в $previous" >&2; return; }
  fi
  rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 130' INT TERM
mode="${1:-voice}"
case "$mode" in
 voice)
  bin=jarvis-ui
  process=Jarvis
  dest="$PWD/Jarvis.app"
  legacy="$PWD/Jarvis Adaptive.app"
  plist=macos/Info.plist
  echo "Собираю помощника и остров. При первом запуске Cargo загрузит зависимости."
  cargo rustc --release --locked --target-dir "$out" -p jarvis-ui --bin jarvis-ui -- -C link-arg=-Wl,-rpath,@executable_path
  cargo build --release --locked --target-dir "$out" -p jarvis-dive_exp -p jarvis-island --features jarvis-dive_exp/freefall --bin jarvis_dive_exp --bin island
  ;;
 island)
  process="Jarvis Island"
  mkdir -p "$PWD/dist/Island"
  dest="$PWD/dist/Island/Jarvis.app"
  legacy="$PWD/Jarvis Island.app"
  bin=island
  plist=crates/adaptive/Info.plist
  mkdir -p "$stage/music"
  cp -R crates/adaptive "$stage/music/adaptive"
  cp macos/Music.toml "$stage/music/Cargo.toml"
  cp macos/Music.lock "$stage/music/Cargo.lock"
  cargo build --manifest-path "$stage/music/Cargo.toml" --locked --release --target-dir "$out" --bin island
  ;;
 *) fail "Допустимы voice или island." ;;
esac
app="$stage/Jarvis.app"
exe="$app/Contents/MacOS"
res="$app/Contents/Resources"
mkdir -p "$exe" "$res"
install -m 755 "$out/release/$bin" "$exe/$process"
install -m 644 "$plist" "$app/Contents/Info.plist"
if [[ "$mode" == voice ]]; then
  helpers="$app/Contents/Helpers"
  mkdir -p "$helpers"
  install -m 755 "$out/release/island" "$helpers/Jarvis Island"
  install -m 755 "$out/release/jarvis_dive_exp" "$helpers/Jarvis Dive"
  for f in "$helpers"/*; do codesign --force --sign - "$f"; done
  shopt -s nullglob
  dylibs=("$out/release"/libaudiocpp*.dylib "$out/release"/libggml*.dylib)
  [[ ${#dylibs[@]} -gt 0 ]] || fail "В папке сборки нет audio.cpp. Проверьте AUDIOCPP_LIB_DIR и повторите сборку."
  for lib in "${dylibs[@]}"; do
    install -m 755 "$lib" "$exe/$(basename "$lib")"
  done
  for f in "$exe"/*; do
    while IFS= read -r dep; do
      base="$(basename "$dep")"
      if [[ -f "$exe/$base" && "$base" != "$(basename "$f")" && "$dep" != "@executable_path/$base" ]]; then
        install_name_tool -change "$dep" "@executable_path/$base" "$f"
      fi
    done < <(otool -L "$f" | tail -n +2 | sed -E 's/^[[:space:]]+//; s/ \(compatibility version.*$//')
  done
  for f in "$exe"/*.dylib; do codesign --force --sign - "$f"; done
fi
icons="$stage/Reactor.iconset"
mkdir -p "$icons"
for n in 16 32 128 256 512; do
  sips -z "$n" "$n" macos/Reactor.png --out "$icons/icon_${n}x${n}.png" >/dev/null
  sips -z "$((2*n))" "$((2*n))" macos/Reactor.png --out "$icons/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$res/Reactor.icns"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
[[ ! -L "$dest" ]] || fail "Путь приложения является ссылкой. Сборка остановлена."
expected="$(plutil -extract CFBundleIdentifier raw -o - "$app/Contents/Info.plist")"
original="$dest"
if [[ ! -e "$original" && -d "$legacy" && ! -L "$legacy" ]]; then
  old_id="$(plutil -extract CFBundleIdentifier raw -o - "$legacy/Contents/Info.plist" 2>/dev/null || true)"
  if [[ -n "$expected" && "$old_id" == "$expected" ]]; then original="$legacy"; fi
fi
if [[ -e "$original" ]]; then
  old_id="$(plutil -extract CFBundleIdentifier raw -o - "$original/Contents/Info.plist")" || fail "Не удалось опознать $original"
  [[ -n "$expected" && "$old_id" == "$expected" ]] || fail "По этому пути находится другое приложение. Его файлы сохранены."
  mv "$original" "$previous"
fi
mv "$app" "$dest"
echo "Готово. Для следующих запусков открывайте $dest"
if [[ -z "${CI:-}" && -z "${JARVIS_NO_OPEN:-}" ]]; then
  if [[ "$mode" == voice && "${JARVIS_SETUP_PERMISSIONS:-}" == 1 ]]; then
    open "$dest" --args --setup-permissions
  else
    open "$dest"
  fi
fi

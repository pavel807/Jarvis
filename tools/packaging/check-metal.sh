#!/bin/bash
# uzu-engine компилирует Metal-ядра стандартом Metal 4.0 с минимальной
# версией macOS 26.4. Нужен Xcode 26.4+ (SDK 26.4+): Xcode 16 знает только
# metal3.2 и падает с "invalid value 'metal4.0'". Проверяем компилятор до
# тяжёлой сборки и при необходимости ставим компонент MetalToolchain.
set -euo pipefail

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/check.metal" <<'EOF'
#include <metal_stdlib>
using namespace metal;

kernel void jarvis_metal_check(device float* out [[buffer(0)]], uint id [[thread_position_in_grid]]) {
    out[id] = 1.0f;
}
EOF

check() {
  xcrun -sdk macosx metal -std=metal4.0 -mmacosx-version-min=26.4 -x metal "$work/check.metal" -fsyntax-only
}

download_toolchain() {
  xcodebuild -downloadComponent MetalToolchain || sudo xcodebuild -downloadComponent MetalToolchain
}

if ! xcrun --find metal >/dev/null 2>&1; then
  download_toolchain
fi
if ! check; then
  echo "Metal 4.0 недоступен; пробую скачать MetalToolchain для установленного Xcode." >&2
  download_toolchain || true
  check
fi

xcodebuild -version
xcrun --find metal
xcrun -sdk macosx metal --version

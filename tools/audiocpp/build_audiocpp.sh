#!/usr/bin/env bash

# Сборка audio.cpp для продакшна и установка в models/audiocpp/.
#
# Зачем именно так, а не prebuilt-релиз:
#   * нужны GigaAM-v4 (Zapformer) и стриминг OmniVoice — оба есть в v0.9.7;
#   * AUDIOCPP_DEPLOYMENT_BUILD=ON вшивает каталог model_specs в библиотеку —
#     без него приложение падает с "model spec not found for family 'omnivoice'";
#   * AUDIOCPP_MODEL_SET=custom собирает только нужные семейства (gigaam_asr +
#     omnivoice) — заметно меньше время сборки и размер библиотеки.
#
# Использование:
#   tools/audiocpp/build_audiocpp.sh                        # хост (macOS/Linux), v0.9.7
#   AUDIOCPP_REF=<commit> tools/audiocpp/build_audiocpp.sh  # зафиксировать коммит
#   AUDIOCPP_PLATFORM=linux tools/audiocpp/build_audiocpp.sh # контейнер/Linux
#   TOOLS_OUT=/opt/audiocpp tools/audiocpp/build_audiocpp.sh # другой каталог установки

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

# Ветка/тег/коммит audio.cpp. По умолчанию — последний релизный тег:
# GigaAM-v4 и стриминг OmniVoice нужны с v0.9.7, а новее — лучше.
# Задать конкретную версию: AUDIOCPP_REF=v0.9.7 tools/audiocpp/build_audiocpp.sh
if [[ -z "${AUDIOCPP_REF:-}" ]]; then
  AUDIOCPP_REF="$("$SCRIPT_DIR/audiocpp_version.sh" --min v0.9.7)"
fi
# Куда ставить библиотеку.
TOOLS_OUT="${TOOLS_OUT:-$REPO_ROOT/models/audiocpp}"
# Платформа сборки: auto | macos | linux.
AUDIOCPP_PLATFORM="${AUDIOCPP_PLATFORM:-auto}"
# Каталог исходников (пусто — клонируем сами).
AUDIOCPP_SRC="${AUDIOCPP_SRC:-}"
BUILD_DIR="${BUILD_DIR:-$REPO_ROOT/build/audiocpp}"
if [[ -z "${JOBS:-}" ]]; then
  JOBS="$(sysctl -n hw.logicalcpu 2>/dev/null || nproc 2>/dev/null || echo 4)"
fi
# Семейства моделей, нужные приложению.
AUDIOCPP_MODELS="${AUDIOCPP_MODELS:-gigaam_asr;omnivoice}"

if [[ "$AUDIOCPP_PLATFORM" == "auto" ]]; then
  case "$(uname -s)" in
    Darwin) AUDIOCPP_PLATFORM=macos ;;
    Linux)  AUDIOCPP_PLATFORM=linux ;;
    *) echo "Неизвестная платформа: $(uname -s)" >&2; exit 1 ;;
  esac
fi

# ── Исходники ────────────────────────────────────────────────────────────
if [[ -z "$AUDIOCPP_SRC" ]]; then
  AUDIOCPP_SRC="${TMPDIR:-/tmp}/audio.cpp-src"
  if [[ ! -d "$AUDIOCPP_SRC/.git" ]]; then
    echo "▸ клонирую audio.cpp ($AUDIOCPP_REF)"
    git clone --depth 1 --branch "$AUDIOCPP_REF" https://github.com/0xShug0/audio.cpp.git "$AUDIOCPP_SRC"
  else
    echo "▸ обновляю audio.cpp до $AUDIOCPP_REF"
    git -C "$AUDIOCPP_SRC" fetch --depth 1 origin "$AUDIOCPP_REF"
    git -C "$AUDIOCPP_SRC" checkout -q FETCH_HEAD
  fi
fi

# ── Флаги сборки ─────────────────────────────────────────────────────────
CMAKE_ARGS=(
  -S "$AUDIOCPP_SRC"
  -B "$BUILD_DIR"
  -DCMAKE_BUILD_TYPE=Release
  # C API — это то, что линкует Rust-крейт.
  -DAUDIOCPP_BUILD_C_API=ON
  # Спеки моделей внутрь библиотеки: приложению не нужен каталог
  # model_specs рядом с бинарником.
  -DAUDIOCPP_DEPLOYMENT_BUILD=ON
  # Только нужные семейства: gigaam_asr (ASR) и omnivoice (TTS).
  -DAUDIOCPP_MODEL_SET=custom
  "-DAUDIOCPP_MODELS=$AUDIOCPP_MODELS"
  # Менеджер моделей со скачиванием не нужен — модели тянет приложение.
  -DAUDIOCPP_BUILD_NATIVE_MODEL_MANAGER=OFF
  # Metal-библиотека вшивается в dylib: .metallib рядом не нужен.
  -DGGML_METAL_EMBED_LIBRARY=ON
)

if command -v ninja >/dev/null 2>&1; then
  CMAKE_ARGS+=(-G Ninja)
fi

if [[ "$AUDIOCPP_PLATFORM" == "macos" ]]; then
  CMAKE_ARGS+=(
    -DENGINE_ENABLE_METAL=ON
    # Accelerate: BLAS и векторные ядра Apple — быстрее CPU-пути.
    -DGGML_ACCELERATE=ON
    -DENGINE_ENABLE_OPENMP=OFF
    -DENGINE_ENABLE_LLAMAFILE=ON
    -DENGINE_ENABLE_NATIVE_CPU=ON
  )
else
  CMAKE_ARGS+=(
    -DENGINE_ENABLE_METAL=OFF
    # Переносимое ARM64-ядро: без -march=native.
    -DGGML_NATIVE=OFF
    -DGGML_OPENMP=OFF
    # llamafile SGEMM — x86-специфика, на ARM64 выключаем.
    -DENGINE_ENABLE_LLAMAFILE=OFF
  )
fi

echo "▸ cmake ${CMAKE_ARGS[*]}"
cmake "${CMAKE_ARGS[@]}"
echo "▸ сборка (jobs=$JOBS)"
cmake --build "$BUILD_DIR" --target audiocpp audiocpp_gguf --parallel "$JOBS"

# ── Установка ────────────────────────────────────────────────────────────
if [[ "$AUDIOCPP_PLATFORM" == "macos" ]]; then
  mkdir -p "$TOOLS_OUT/lib/libs" "$TOOLS_OUT/lib/include"
  cp "$BUILD_DIR/bin/libaudiocpp.0.1.0.dylib" "$TOOLS_OUT/lib/libs/"
  cp "$BUILD_DIR/bin/libaudiocpp.0.dylib" "$TOOLS_OUT/lib/libs/"
  cp "$BUILD_DIR/bin/libaudiocpp.dylib" "$TOOLS_OUT/lib/libs/"
  cp "$AUDIOCPP_SRC/include/audiocpp.h" "$TOOLS_OUT/lib/include/"
  # CLI audio.cpp — имя цели менялось между версиями; приложению он не
  # нужен, копируем что есть.
  for cli in "$BUILD_DIR"/bin/audiocpp_cli "$BUILD_DIR"/bin/audio-cli "$BUILD_DIR"/bin/audiocpp_gguf; do
    [ -f "$cli" ] && cp "$cli" "$TOOLS_OUT/" || true
  done
else
  mkdir -p "$TOOLS_OUT/libs" "$TOOLS_OUT/include"
  cp "$BUILD_DIR/bin/libaudiocpp.0.1.0.so" "$TOOLS_OUT/libs/"
  cp "$BUILD_DIR/bin/libaudiocpp.0.so" "$TOOLS_OUT/libs/"
  cp "$BUILD_DIR/bin/libaudiocpp.so" "$TOOLS_OUT/libs/"
  cp "$AUDIOCPP_SRC/include/audiocpp.h" "$TOOLS_OUT/include/"
fi

echo "✓ audio.cpp собран и установлен: $TOOLS_OUT"
echo "  спеки моделей вшиты в библиотеку (AUDIOCPP_DEPLOYMENT_BUILD=ON)"

#!/usr/bin/env bash
# Конвертация весов OmniVoice (k2-fsa) в нативный GGUF audio.cpp (Q8_0).
#
# Результат — один файл omnivoice-Q8_0.gguf (~1.3 ГБ) с зашитым пакетным
# спеком: его качает приложение из релиза jarvis-models. Скрипт нужен,
# когда релиза ещё нет или модель надо перегнать заново (новая версия
# audio.cpp / новые квантизации).
#
# Использование:
#   ./tools/omnivoice/make_omnivoice_gguf.sh <audiocpp_gguf> <папка с весами k2-fsa> <выходной .gguf>
#
# Веса k2-fsa: https://huggingface.co/k2-fsa/OmniVoice
#   config.json, model.safetensors, tokenizer.json, tokenizer_config.json,
#   chat_template.jinja, audio_tokenizer/{config.json,model.safetensors,preprocessor_config.json}
#
# Бинарник audiocpp_gguf берётся из релизного архива audio.cpp
# (audio-<ver>-bin-<платформа>-...tar.gz) — см. models/audiocpp.

set -euo pipefail

GGUF_TOOL="${1:?usage: make_omnivoice_gguf.sh <audiocpp_gguf> <k2fsa-dir> <out.gguf>}"
SRC_DIR="${2:?usage: make_omnivoice_gguf.sh <audiocpp_gguf> <k2fsa-dir> <out.gguf>}"
OUT="${3:?usage: make_omnivoice_gguf.sh <audiocpp_gguf> <k2fsa-dir> <out.gguf>}"

for f in config.json model.safetensors tokenizer.json tokenizer_config.json chat_template.jinja \
         audio_tokenizer/config.json audio_tokenizer/model.safetensors audio_tokenizer/preprocessor_config.json; do
    [[ -f "$SRC_DIR/$f" ]] || { echo "✗ нет $SRC_DIR/$f"; exit 1; }
done

"$GGUF_TOOL" \
    --input "weights=$SRC_DIR/model.safetensors" \
    --input "audio_tokenizer_weights=$SRC_DIR/audio_tokenizer/model.safetensors" \
    --root "$SRC_DIR" \
    --output "$OUT" \
    --family omnivoice \
    --type q8_0 \
    --sidecar "$SRC_DIR/config.json=config.json" \
    --sidecar "$SRC_DIR/tokenizer.json=tokenizer.json" \
    --sidecar "$SRC_DIR/tokenizer_config.json=tokenizer_config.json" \
    --sidecar "$SRC_DIR/chat_template.jinja=chat_template.jinja" \
    --overwrite

echo "✓ $OUT"
echo "  Выложи его в релиз jarvis-models (тег models-v1): приложение найдёт"
echo "  его первым же путём и не будет качать полный пакет k2-fsa."

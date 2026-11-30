#!/usr/bin/env bash
# Готовит payload для упакованного приложения: один архив, который
# распаковывается в JARVIS_HOME при первом запуске (см. provision_data).
#
# Внутри — только то, что нужно в рантайме: ассеты интерфейса, звуки,
# иконки и пустой конфиг команд. Модели не входят: они скачиваются
# приложением в системную папку данных.
set -euo pipefail
cd "$(dirname "$0")/.."

out="payload"
archive="$out/jarvis-data.tar.gz"

rm -rf "$out"
mkdir -p "$out"

tar -czf "$archive" \
  --exclude '.DS_Store' \
  --exclude '*.blend' \
  assets \
  resources/audio \
  resources/icons \
  commands.toml \
  settings.example.toml

echo "📦 payload: $archive ($(du -h "$archive" | cut -f1))"

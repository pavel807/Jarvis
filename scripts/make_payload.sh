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
  resources/audio \
  resources/icons \
  commands.toml \
  settings.example.toml

# Библиотека audio.cpp едет вместе с приложением: без неё динамический
# загрузчик не найдёт её, и озвучка с распознаванием речи не поднимутся.
# Копируем все варианты имени: install_name бывает версионным
# (libaudiocpp.0.dylib), а грузить надо именно тот, что прописан.
# Профиль сборки любой — берём release, а если его нет, debug.
profile="target/release"
if ! compgen -G "target/release/libaudiocpp*" > /dev/null 2>&1 \
  && ! compgen -G "target/release/audiocpp.dll" > /dev/null 2>&1; then
  profile="target/debug"
fi
for lib in "$profile"/libaudiocpp* "$profile"/audiocpp.dll; do
  if [ -f "$lib" ]; then
    cp -p "$lib" "$out/"
  fi
done

echo "📦 payload: $archive ($(du -h "$archive" | cut -f1))"

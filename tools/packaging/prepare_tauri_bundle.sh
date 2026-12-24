#!/usr/bin/env bash
# Подготовка бандла Tauri-приложения: payload и библиотека audio.cpp.
#
# Два артефакта должны попасть внутрь пакета:
# 1. payload/jarvis-data.tar.gz — конфиг команд, звуки, ассеты. Ядро
#    распаковывает его в каталог данных при первом запуске.
# 2. libaudiocpp — разделяемая библиотека audio.cpp: без неё озвучка и
#    распознавание речи не поднимутся.
#
# Скрипт вызывается Taurim как beforeBundleCommand: переменные
# TAURI_ENV_PLATFORM и TAURI_ENV_TARGET_TRIPLE уже заданы.
set -euo pipefail

# Скрипт запускается из корня репозитория: Tauri вызывает его из app/,
# а путь к скрипту — относительный, поэтому корень считаем от него самого.
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

echo "📦 Готовлю payload для бандла"

# --- 1. Архив ресурсов ---
bash tools/packaging/make_payload.sh

# --- 2. Библиотека audio.cpp под текущую платформу ---
#
# На macOS библиотека уже лежит в payload/ (её кладёт make_payload.sh).
# На Windows и Linux её берём из кэша сборки ядра: ядро скачивает
# prebuilt-библиотеку audio.cpp при сборке и оставляет её в
# models/audiocpp/lib/.
case "${TAURI_ENV_PLATFORM:-$(uname -s)}" in
  Darwin|darwin)
    # make_payload.sh уже скопировал варианты имени — ничего не делаем.
    ;;
  Linux|linux)
    # Ядро при сборке кладёт библиотеку и в каталог профиля, и в кэш
    # models/audiocpp/lib — берём оттуда, где она есть.
    if compgen -G "target/release/libaudiocpp.so*" > /dev/null; then
      cp -p target/release/libaudiocpp.so* payload/
    elif compgen -G "models/audiocpp/lib/libaudiocpp.so*" > /dev/null; then
      cp -p models/audiocpp/lib/libaudiocpp.so* payload/
    else
      echo "⚠️ libaudiocpp.so не найден — озвучка в пакете не заработает"
    fi
    ;;
  *)
    # Windows: DLL лежит рядом с exe.
    if [ -f "target/release/audiocpp.dll" ]; then
      cp -p target/release/audiocpp.dll payload/
    elif [ -f "models/audiocpp/lib/audiocpp.dll" ]; then
      cp -p models/audiocpp/lib/audiocpp.dll payload/
    else
      echo "⚠️ audiocpp.dll не найден — озвучка в пакете не заработает"
    fi
    ;;
esac

# --- 3. Проверка ---
for needed in payload/jarvis-data.tar.gz; do
  if [ ! -f "$needed" ]; then
    echo "❌ Не найден $needed — бандл будет без ресурсов"
    exit 1
  fi
done

echo "✅ payload готов: $(du -sh payload | cut -f1)"

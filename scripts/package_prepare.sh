#!/usr/bin/env bash
# Хук cargo-packager: собирает release-бинарник и payload до упаковки.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "🔨 release-сборка Jarvis"
cargo build --release -p jarvis

echo "📦 подготовка payload"
bash scripts/make_payload.sh

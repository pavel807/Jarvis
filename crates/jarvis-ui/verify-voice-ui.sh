#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
bash -n Build.command
bash -n Build-Island.command
plutil -lint macos/Info.plist
plutil -lint crates/adaptive/Info.plist
cargo metadata --locked --format-version 1 --no-deps >/dev/null
cargo check --locked -p jarvis-ui
cargo test --locked -p jarvis-dive_exp --features freefall --lib
cargo test --locked -p jarvis-island -p island-macos --lib
cargo test --locked -p jarvis-ui --bin jarvis-ui layout::tests
cargo test --locked -p jarvis-ui --bin jarvis-ui downloads::tests
cargo test --locked -p jarvis-core --lib catalog_runtime_survives_ui_roundtrip
cargo test --locked -p jarvis-core --lib voice::model_fetch::tests
cargo test --locked -p jarvis-core --lib latency::tests
cargo test --locked -p jarvis-core --lib streaming::tests
cargo test --locked -p jarvis-core --lib desktop_intent::
cargo test --locked -p jarvis-core --lib net_guard::tests
cargo test --locked -p jarvis-core --lib summary_prompt_sanitizes_injection
echo "Проверка завершена. Отдельно проверьте микрофон, системный звук, область наведения и смену трека на реальном Mac."

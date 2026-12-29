#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for file in crates/jarvis-core/src/llm/final_answer.rs tools/packaging/check-pc.rs crates/adaptive/src/orbit.rs tools/packaging/check-timers.rs; do
  rustc --edition 2024 --crate-name checks --test "$file" -o "$work/check"
  "$work/check"
done

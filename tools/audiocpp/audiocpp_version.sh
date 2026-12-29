#!/usr/bin/env bash
set -euo pipefail
# Match the prebuilt C API used by jarvis-core/build.rs.
version=v0.9.9
if [[ "${1:-}" == --min && "$(printf '%s\n' "$version" "v${2#v}" | sort -V | tail -1)" != "$version" ]]; then
  echo "audio.cpp $version is older than $2" >&2
  exit 1
fi
echo "$version"

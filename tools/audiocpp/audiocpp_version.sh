#!/usr/bin/env bash
# Последний релизный тег audio.cpp — единственный источник правды о версии
# библиотеки. Используется в CI, в tools/audiocpp/build_audiocpp.sh и в build.rs
# (тот спрашивает GitHub API напрямую).
#
#   tools/audiocpp/audiocpp_version.sh                 # напечатать тег, напр. v0.9.8
#   tools/audiocpp/audiocpp_version.sh --min v0.9.8    # упасть, если версия старее
#
# Переопределение: AUDIOCPP_REF=v0.9.8 задаёт конкретный тег/коммит.

set -euo pipefail

REPO_URL="${AUDIOCPP_REPO:-https://github.com/0xShug0/audio.cpp.git}"

# Минимальная версия: GigaAM-v4 (Zapformer) и потоковый OmniVoice в C API
# появились в v0.9.7, потоковое распознавание GigaAM-v4 (audiocpp_stream_push) —
# в v0.9.8. На более старых нет ни audiocpp_stream_*, ни модели gigaam_asr —
# приложение собиралось бы, но не работало.
MIN_VERSION="${AUDIOCPP_MIN_VERSION:-v0.9.8}"

# Последний тег vX.Y.Z среди тегов репозитория.
latest_tag() {
  git ls-remote --tags --refs "$REPO_URL" 2>/dev/null \
    | awk -F/ '{print $NF}' \
    | grep -E '^v?[0-9]+\.[0-9]+\.[0-9]+$' \
    | sed 's/^v//' \
    | sort -V \
    | tail -1
}

# Сравнение версий: 0 — равны, -1 — первая меньше, 1 — больше.
version_cmp() {
  local a="${1#v}" b="${2#v}"
  local -a pa pb
  IFS='.' read -r -a pa <<< "$a"
  IFS='.' read -r -a pb <<< "$b"
  local i
  for i in 0 1 2; do
    local x="${pa[$i]:-0}" y="${pb[$i]:-0}"
    if (( x < y )); then echo -1; return; fi
    if (( x > y )); then echo 1; return; fi
  done
  echo 0
}

# Заданный пользователем реф (тег/коммит) — не ищем последний.
if [[ -n "${AUDIOCPP_REF:-}" ]]; then
  echo "$AUDIOCPP_REF"
  exit 0
fi

tag="v$(latest_tag)"
if [[ -z "$tag" || "$tag" == "v" ]]; then
  echo "Не удалось определить последний релиз audio.cpp ($REPO_URL)" >&2
  echo "Задай AUDIOCPP_REF=<тег> вручную." >&2
  exit 1
fi

# Проверка минимума: слишком старая версия не умеет нужного API.
if [[ -n "${1:-}" && "$1" == "--min" ]]; then
  need="${2:-$MIN_VERSION}"
  cmp="$(version_cmp "$tag" "$need")"
  if (( cmp < 0 )); then
    echo "audio.cpp $tag старее нужной $need: нет потокового GigaAM-v4 и OmniVoice" >&2
    exit 1
  fi
fi

echo "$tag"

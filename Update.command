#!/bin/bash
# Apply only to matching Jarvis Adaptive 7.0.6 sources. Compatible with macOS Bash 3.
set -euo pipefail
fail() { echo "$*" >&2; exit 1; }
[[ $# = 1 ]] || fail 'Укажите корень старого проекта. Пример — bash Update.command ~/Projects/Rust/Jarvis_GPUI'
src=$(cd "$(dirname "$0")" && pwd -P)
dst=$(cd "$1" && pwd -P)
[[ -f "$dst/Cargo.toml" && -f "$dst/crates/adaptive/Cargo.toml" && -f "$dst/crates/jarvis-ui/Cargo.toml" ]] || fail 'Нужен корень проекта Jarvis Adaptive 7.0.6.'
digest() {
    local line
    line=$(shasum -a 256 < "$1") || return 1
    printf '%s' "${line%% *}"
}
files=()
bad=0
while read -r f original patched updated; do
    [[ -f "$src/$f" && "$(digest "$src/$f")" = "$updated" ]] || fail "Повреждён исходник архива $f"
    dir=$(dirname "$f")
    [[ "$(cd "$dst/$dir" && pwd -P)" = "$dst/$dir" && ! -L "$dst/$f" ]] || fail "Неожиданный путь $f"
    old=-
    if [[ -e "$dst/$f" ]]; then
        [[ -f "$dst/$f" ]] || fail "Некорректный файл $f"
        old=$(digest "$dst/$f")
    fi
    if [[ "$old" = "$updated" ]]; then continue; fi
    if [[ "$old" != "$original" && "$old" != "$patched" ]]; then
        echo "Локальные отличия в $f" >&2
        bad=1
    else
        files+=("$f")
    fi
done <<'FILES'
crates/adaptive/machining.rs eec33507526a0cf78be7af4896be77bc863fd702aee5b83e1053eb199304d7f4 eec33507526a0cf78be7af4896be77bc863fd702aee5b83e1053eb199304d7f4 7db3a851b8c3fef0a9f657868af2a55926232b16274f74eaf3b030c3f514cef0
crates/adaptive/native/src/hal.rs 270e76ee6fd4de399b21d4ee8d31a593173b87c65a128124cad0ba9386c3779e 270e76ee6fd4de399b21d4ee8d31a593173b87c65a128124cad0ba9386c3779e 49a4d94f64b230b128c7d342b79b4383b0c27714573a04eb46b5c3a635d45c43
crates/adaptive/native/src/mod.rs 3d34cd67eed6840223c8222b6e2332473d740a9b070bef0680137afccd56cb11 3d34cd67eed6840223c8222b6e2332473d740a9b070bef0680137afccd56cb11 c7476822def8576f0a48294be68ed669055a63b0f2f1b86b60af5f13c2aeca72
crates/adaptive/src/app.rs 1f41869a4aebe7003feeddb2621ea03391faf4c15a4755273e65e96da4eefe2e 1f41869a4aebe7003feeddb2621ea03391faf4c15a4755273e65e96da4eefe2e ceb39adcac24dc349837ecdecc15f6926514b53be024f50a50649b6ed94a45c6
crates/adaptive/src/bridge.rs f8a0ae2610f7034358c5a6fde0ef68335a4d4aa23f0bf46601b50607cac2dad4 f8a0ae2610f7034358c5a6fde0ef68335a4d4aa23f0bf46601b50607cac2dad4 b3548b687e9e019103b1c11089ec40d722faf8523b4df2984188a8aaeab81033
crates/adaptive/src/island/remote.rs f03b1d944b6b91a6056382cd88cbc02efbee20d92e1e0083bbf49c1c3a1b74ef f03b1d944b6b91a6056382cd88cbc02efbee20d92e1e0083bbf49c1c3a1b74ef 74b55ebb77d5592a64d1e00f55682d55335cebd4f02982947d109d91e9f88cb1
crates/adaptive/src/lib.rs 8a602d03442bb2201baa0efa8b52ed2ed885c21a0e24c57e3f4e676da2b6d22e 8a602d03442bb2201baa0efa8b52ed2ed885c21a0e24c57e3f4e676da2b6d22e b1f9a59a5f67bb81c1c3a6dd5d0cd03cb859bab18d8a578df7c824e139a182f7
crates/adaptive/src/media/now_playing.rs 649e11bf90ccf75f49644d59c7ed2f3eae01830553ff09ce6466685b5b59e5b5 ed97bff54d88e5cf36d53f832d6afe22e2d3b3ae5cd37f578e386a099e6d8763 6fe13b4fc84f6da1b9c5b313e3fedaad7f3c0b19b54da459229e64914e5fc2da
crates/adaptive/src/media/routing.rs cf35ade6b2b18fa112041c5372f964b773f2c10c959402bb606df0a294f0fb57 cf35ade6b2b18fa112041c5372f964b773f2c10c959402bb606df0a294f0fb57 e75eb1fce607e4cb6ee762fed15ab41bc06ca3578a950317c57cae7d75f153c8
crates/adaptive/src/media/view.rs fd6e2c62abd1879cbad5f2dbdd16263c4daa44d0e2d165ffe62c2063d0e4fa34 fd6e2c62abd1879cbad5f2dbdd16263c4daa44d0e2d165ffe62c2063d0e4fa34 74080b34bfd9380ce0773c5ec8abf855f98d5918b3a348ead70e2ebc36ca53be
crates/adaptive/src/sound.rs - - 391ad1c2ff6f47921821b5da7a5a5e1f4f0b2a9bb46cc8a2e5a7120ed4dae952
crates/jarvis-core/src/agent/agent_loop/mod.rs 8b39dc9911eea084891ffe2d32f713bdb4b811c9b6fa3d4a1b7699d2bfa3bc70 8b39dc9911eea084891ffe2d32f713bdb4b811c9b6fa3d4a1b7699d2bfa3bc70 714cefef6a20d1a25a4c36dcd9fe323f011f9642fedfd19c4a82474c3bc25223
crates/jarvis-core/src/desktop_intent.rs 6a0e2fda8df92028e65a0d7699bd9c0d9a55b5bec617e7a9ee24dfa3d0bf32be 6a0e2fda8df92028e65a0d7699bd9c0d9a55b5bec617e7a9ee24dfa3d0bf32be ee125fbcee7a3579c363b732324fa7a65580793fd58b25a3a5a2ec020f53af87
crates/jarvis-ui/assets/icons/muted.svg - - 053367c510f9457a3601bc466814757c433e6354490ef187c6b30febe219e0ef
crates/jarvis-ui/assets/icons/speaker.svg - - f9b3bdcd7f2256518b0edfa1e58bd870a77b9fab725905a9f943779a83d10ac5
crates/jarvis-ui/build.rs - a7ead4bad6a2efdc35c6c377e5c5396812f43a5292b11063a674ac78accd0bbc a7ead4bad6a2efdc35c6c377e5c5396812f43a5292b11063a674ac78accd0bbc
crates/jarvis-ui/src/assets.rs af8a319bd3d5a1b4607c645b8da51b86122d7f16833d7830dbc541b497499209 af8a319bd3d5a1b4607c645b8da51b86122d7f16833d7830dbc541b497499209 6402b1ee4c248eda25c2d1025ebea837cbbdb75c96a8b1e4d7f17a4ef7f0af68
crates/jarvis-ui/src/backend.rs 2d2446b1e794b2137b3660ab98c39faef973c09e5eadacc8485aa119318b4cd6 f82cb80f2db9efdc2b6bd11dcc510d112e1c3791ff5768b532e34856bf0c7adf f82cb80f2db9efdc2b6bd11dcc510d112e1c3791ff5768b532e34856bf0c7adf
crates/jarvis-ui/src/layout.rs - - 63c4084ae8d932dfa24f9b9213485d1d6c138d53ff2663fefd1bfbe16d0dc829
crates/jarvis-ui/src/main.rs fac14f6792e202131e5104635ee0d2da8c263fa5c5d9ad9d2fcfdedb1d000832 11a40165738da0c423c8c63bfbae121a18dddb90091af09ec8fa4b7db8ca80a9 725bb3d1b62cc37d1057395daee1bf6d67a739c1ca87ffeb89aaf1f579d603d7
crates/jarvis-ui/src/view.rs ef8c0a6332e40533713a87cf4777f993af51b77797d7a6cd8cd9ddf9d391b742 ef8c0a6332e40533713a87cf4777f993af51b77797d7a6cd8cd9ddf9d391b742 d52db6faa24a806c67f15bef3992623e1e3eea1c4c32ae5837bd5efb819d99e5
FILES
[[ $bad = 0 ]] || fail 'Остановлено до записи. Сохраните локальные изменения или собирайте проект отдельно из архива.'
if [[ ${#files[@]} = 0 ]]; then echo 'Эти изменения уже установлены.'; exit 0; fi
backup=$(mktemp -d "$dst/.jarvis-backup.XXXXXXXX")
echo "Резервная копия — $backup"
for f in "${files[@]}"; do
    if [[ -f "$dst/$f" ]]; then
        mkdir -p "$backup/$(dirname "$f")"
        cp -p "$dst/$f" "$backup/$f"
    else
        echo "$f" >> "$backup/new-files.txt"
    fi
done
for f in "${files[@]}"; do
    cp "$src/$f" "$backup/staged"
    mv -f "$backup/staged" "$dst/$f"
done
echo "Файлов обновлено — ${#files[@]}. Для запуска выполните cargo run -p jarvis-ui из корня проекта."

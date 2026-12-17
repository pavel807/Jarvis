#!/usr/bin/env python3
"""Подготовка каталога модели GigaAM-v4 RNN-T для jarvis-core.

Веса GigaAM-v4 уже лежат в safetensors (HF: ai-sage/GigaAM-v4, revision main =
rnnt, MIT) — конвертация не нужна, скрипт собирает каталог `models/gigaam/`:

  model.safetensors   — веса энкодера + двух RNNT-голов (e2e/raw), ~486 МБ;
  config.json         — параметры архитектуры (копия с HF);
  tokenizer_raw.txt   — 1024 куска SentencePiece raw-головы, по строке на id;
  tokenizer_e2e.txt   — то же для e2e-головы;
  fixtures/*.json     — эталонные транскрипты и шейпы для gigaam_verify.

Запуск (нужен python 3.11+; torch/sentencepiece — только для эталонов):
  uv run --with torch --index-url https://download.pytorch.org/whl/cpu \
      --with torchaudio,sentencepiece,safetensors,numpy tools/gigaam/convert_gigaam.py

Токенизаторы собираются БЕЗ sentencepiece: в скрипте встроен минимальный
разбор ModelProto (protobuf) — ровно тот же алгоритм, что в Rust
(crates/jarvis-core/src/asr/gigaam/tokenizer.rs). Поэтому каталог модели
можно собрать одним python-скриптом без внешних зависимостей; точно так же
его собирает model_fetch::ensure_gigaam из самого приложения.

Фичиксы (build/gigaam/fixtures.json) — эталонные шейпы и транскрипты от
ОФИЦИАЛЬНОЙ реализации: для них нужен torch и пакет gigaam из репозитория
(путь задаётся переменной GIGAAM_PKG_PATH). Без них проверка работает, но
без численной сверки с эталоном.

Модель скачивается с HF автоматически (нужен доступ к huggingface.co).
Голос — РУССКИЙ ASR: raw-голова даёт дословный текст для команд, e2e —
форматированный с пунктуацией для чата.
"""

import json
import os
import shutil
import sys
import urllib.request

REPO = "ai-sage/GigaAM-v4"
REVISION = "main"  # rnnt-ревизия: энкодер + головы e2e/raw
SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.abspath(os.path.join(SCRIPT_DIR, "..", ".."))
OUT = os.path.join(
    os.environ.get("JARVIS_MODELS_DIR", os.path.join(REPO_ROOT, "models")), "gigaam"
)
BUILD = os.path.join(REPO_ROOT, "build", "gigaam")
FILES = [
    "model.safetensors",
    "config.json",
    "e2e_tokenizer.model",
    "raw_tokenizer.model",
]


def hf_download(name: str, dest: str) -> None:
    url = f"https://huggingface.co/{REPO}/resolve/{REVISION}/{name}"
    print(f"📥 {name}...")
    tmp = dest + ".part"
    for attempt in range(6):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "jarvis/1.0"})
            with urllib.request.urlopen(req, timeout=600) as r, open(tmp, "wb") as f:
                shutil.copyfileobj(r, f)
            os.replace(tmp, dest)
            return
        except Exception as e:  # noqa: BLE001 — сеть рвётся, ретраим целиком
            print(f"  ⚠️ попытка {attempt + 1}: {e}")
    raise RuntimeError(f"Не скачать {url}")


def _read_varint(buf: bytes, i: int) -> tuple[int, int]:
    """Читает varint protobuf, возвращает (значение, новая позиция)."""
    result = 0
    shift = 0
    while True:
        b = buf[i]
        i += 1
        result |= (b & 0x7F) << shift
        if not b & 0x80:
            return result, i
        shift += 7


def _skip(buf: bytes, i: int, wire: int) -> int:
    """Пропускает поле protobuf по wire-типу, возвращает новую позицию."""
    if wire == 0:
        _, i = _read_varint(buf, i)
    elif wire == 1:
        i += 8
    elif wire == 2:
        length, i = _read_varint(buf, i)
        i += length
    elif wire == 5:
        i += 4
    else:
        raise ValueError(f"неизвестный wire-тип {wire}")
    return i


def sp_pieces(path: str) -> list[str]:
    """Куски SentencePiece из .model без зависимости от sentencepiece.

    ModelProto: repeated SentencePiece pieces = 1; в SentencePiece строка
    куска — поле 1. Разбор ровно такой же, как в Rust-порте
    (crates/jarvis-core/src/asr/gigaam/tokenizer.rs), поэтому id куска в
    файле tokenizer_*.txt совпадает с id модели.
    """
    with open(path, "rb") as f:
        data = f.read()
    pieces: list[str] = []
    i = 0
    while i < len(data):
        key, i = _read_varint(data, i)
        field, wire = key >> 3, key & 7
        if wire == 2:
            length, i = _read_varint(data, i)
            payload = data[i : i + length]
            i += length
            if field == 1:
                pieces.append(_sp_piece_text(payload))
        else:
            i = _skip(data, i, wire)
    return pieces


def _sp_piece_text(buf: bytes) -> str:
    """Текст одного SentencePiece (поле 1) из его protobuf-сообщения."""
    i = 0
    text = ""
    while i < len(buf):
        key, i = _read_varint(buf, i)
        field, wire = key >> 3, key & 7
        if wire == 2:
            length, i = _read_varint(buf, i)
            payload = buf[i : i + length]
            i += length
            if field == 1:
                text = payload.decode("utf-8")
        else:
            i = _skip(buf, i, wire)
    return text


def main() -> None:
    os.makedirs(OUT, exist_ok=True)
    os.makedirs(BUILD, exist_ok=True)

    for name in FILES:
        dest = os.path.join(OUT, name)
        if not os.path.exists(dest):
            hf_download(name, dest)

    # Токенизаторы: SentencePiece BPE → построчный список кусков (id = строка).
    # Руст-сторона декодит конкатенацией (▁ → пробел) — энкод не нужен.
    for head, sp_name in (("raw", "raw_tokenizer.model"), ("e2e", "e2e_tokenizer.model")):
        pieces = sp_pieces(os.path.join(OUT, sp_name))
        with open(os.path.join(OUT, f"tokenizer_{head}.txt"), "w", encoding="utf-8") as f:
            f.write("\n".join(pieces))
        print(f"✓ tokenizer_{head}.txt: {len(pieces)} кусков")

    # Фичиксы: транскрипты и шейпы на синтетическом и реальном аудио.
    try:
        fixtures(BUILD)
    except Exception as e:  # noqa: BLE001 — фичиксы опциональны для сборки
        print(f"⚠️ Фичиксы не собраны (верификация будет без эталона): {e}")

    print(f"✓ Каталог модели готов: {OUT}")


def fixtures(build_dir: str) -> None:
    """Эталоны через официальный класс: шейпы/статы + транскрипты двух голов."""
    import types as pytypes  # noqa: PLC0415
    import importlib  # noqa: PLC0415
    import subprocess  # noqa: PLC0415

    import torch  # noqa: PLC0415
    import omegaconf  # noqa: PLC0415
    import soundfile  # noqa: PLC0415
    from safetensors.torch import load_file  # noqa: PLC0415

    # hydra _target_ "gigaam.*" — алиасим пакет
    sys.path.insert(0, os.environ.get("GIGAAM_PKG_PATH", "/tmp/gigaam"))
    pkg = pytypes.ModuleType("gigaam")
    for name in ("preprocess", "encoder", "decoder", "decoding"):
        mod = importlib.import_module("gigaam_pkg." + name)
        sys.modules["gigaam." + name] = mod
        setattr(pkg, name, mod)
    sys.modules["gigaam"] = pkg
    from gigaam_pkg import model as gmodel  # noqa: PLC0415

    cfg_d = json.load(open(os.path.join(OUT, "config.json"), encoding="utf-8"))
    cfg = omegaconf.OmegaConf.create(cfg_d["cfg"])
    cfg.model_name = "v4_rnnt"
    model = gmodel.GigaAMDualASR(cfg)
    model.load_state_dict(
        {k.removeprefix("model."): v for k, v in load_file(os.path.join(OUT, "model.safetensors")).items()},
        strict=True,
    )
    model.eval()

    sr = cfg.preprocessor.sample_rate
    fixture = {"config_sha": "v4-rnnt-main"}

    def run_case(tag: str, wav: "torch.Tensor") -> None:
        feats, flen = model.preprocessor(wav[None], torch.tensor([wav.numel()]))
        with torch.no_grad():
            encoded, elen = model.encoder(feats, flen)
        entry = {
            "samples": int(wav.numel()),
            "feat_shape": list(feats.shape),
            "feat_len": int(flen[0]),
            "feat_mean": float(feats.mean()),
            "feat_std": float(feats.std()),
            "enc_shape": list(encoded.shape),
            "enc_len": int(elen[0]),
            "enc_mean": float(encoded.mean()),
            "enc_std": float(encoded.std()),
            "enc_head_rows": [[float(v) for v in row[:6]] for row in encoded[0].transpose(0, 1)[:4]],
            "transcripts": {},
        }
        with torch.no_grad():
            for name, head in model.heads.items():
                decoding = model.decodings[name]
                entry["transcripts"][name] = decoding.decode(head, encoded, elen)[0][0]
        fixture[tag] = entry

    # Синтетика: тон 220 Гц, 2 с — сверка шейпов и статистик.
    tone = 0.4 * torch.cos(2 * 3.14159 * 220 * torch.arange(sr * 2) / sr)
    run_case("synthetic", tone)

    # Реальная речь: запись рядом со скриптом и смоук-файл TTS во временном каталоге.
    candidates = [
        os.path.join(SCRIPT_DIR, "jarvis.mp3"),
        "/tmp/jarvis_tts_smoke.wav",
    ]
    seen = 0
    for idx, path in enumerate(candidates):
        if seen >= 2 or not os.path.exists(path):
            continue
        proc = subprocess.run(
            ["ffmpeg", "-nostdin", "-i", path, "-f", "f32le", "-ac", "1",
             "-acodec", "pcm_f32le", "-ar", str(sr), "-"],
            capture_output=True, check=True,
        )
        wav = torch.frombuffer(bytearray(proc.stdout), dtype=torch.float32)
        wav = wav[: (wav.numel() // sr) * sr]
        run_case(f"audio_{seen}", wav)
        fixture[f"audio_{seen}"]["source"] = path
        seen += 1

    out_path = os.path.join(build_dir, "fixtures.json")
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(fixture, f, ensure_ascii=False, indent=1)
    for key in fixture:
        if key.startswith("audio"):
            print(f"  {key}: {fixture[key]['transcripts']}")
    print(f"✓ Фичиксы: {out_path}")


if __name__ == "__main__":
    main()

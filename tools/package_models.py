"""Run python3 tools/package_models.py [--upload owner/Jarvis-models]."""
import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'Jarvis-models'
PACKAGES = {
    'gigaam-v4': ('gigaam', ['gigaam-v4-rnnt-f16.gguf']),
    'gigaedge-tts': ('gigaedge-tts', ['gigaedge-tts-f32.gguf']),
    'giga-embeddings-480m-burn': ('giga-embeddings', ['encoder.bpk', 'tokenizer.json']),
    'speakrs': ('speakrs', [
        'segmentation-3.0.safetensors', 'wespeaker-multimask-tail.safetensors',
        'wespeaker-voxceleb-resnet34.min_num_samples.txt', 'plda_lda.npy',
        'plda_tr.npy', 'plda_mu.npy', 'plda_psi.npy', 'plda_mean1.npy', 'plda_mean2.npy',
    ]),
}


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--upload', metavar='OWNER/REPO')
    args = parser.parse_args()
    checksums = []
    for package, (runtime, names) in PACKAGES.items():
        folder = OUT / package
        if folder.is_symlink():
            raise ValueError(f'Symlink: {folder}')
        folder.mkdir(exist_ok=True)
        for entry in folder.iterdir():
            if entry.name not in names or entry.is_symlink() or not entry.is_file():
                raise ValueError(f'Unexpected file: {entry}')
        for name in names:
            source = ROOT / 'models' / runtime / name
            dest = folder / name
            if not source.is_file() or source.is_symlink() or not source.stat().st_size:
                raise ValueError(f'Missing or invalid model: {source}')
            checksum = digest(source)
            if not dest.exists() or digest(dest) != checksum:
                shutil.copyfile(source, dest)
                if digest(dest) != checksum:
                    raise ValueError(f'Copy failed: {dest}')
            checksums.append(f'{checksum}  {package}/{name}\n')
    (OUT / 'SHA256SUMS').write_text(''.join(checksums), encoding='utf-8')
    if args.upload:
        if args.upload.count('/') != 1 or args.upload.startswith('-'):
            parser.error('Expected owner/repository')
        subprocess.run(['hf', 'auth', 'whoami'], check=True)
        for item in [*PACKAGES, 'README.md', 'SHA256SUMS']:
            subprocess.run(['hf', 'upload', args.upload, OUT / item, item, '--repo-type', 'model'], check=True)


if __name__ == '__main__':
    main()

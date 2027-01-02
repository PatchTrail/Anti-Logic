# Optional Neural Worker Bridge (`anti-logic-worker`)

Anti-Logic intentionally **never commits or bundles pretrained neural weights in git**.
To run heavier open-source audio models (with CPU or optional CUDA/ROCm/DirectML GPU acceleration), point **Prefs → Neural Models → Choose Worker…** at a small local script or executable matching the protocol below.

All generated stems and MIDI outputs are cached inside `<session_dir>/neural_cache/` and packed directly into self-contained **`.alo` v2** archives so anyone without a GPU or worker can open and listen identically.

## CLI Contract

### 1. Stem Separation (`Demucs`)
```text
<worker> stem-split --input <source.wav> --out-dir <cache_dir> [--model <path>]
```
Anti-Logic's own worker also accepts `--two-stems` and `--voice-model kim|viperx|demucs`; only the
built-in one receives `--voice-model`. Lines starting with `PROGRESS <0..1> <text>` update the progress
card, and a `NOTE <text>` line is shown with the result.

Must write any subset of these WAV files into `<cache_dir>`:
- `vocals.wav`
- `drums.wav`
- `bass.wav`
- `other.wav`
- *(optional `htdemucs_6s`)*: `guitar.wav`, `piano.wav`

### 2. Polyphonic Audio-to-MIDI (`Basic Pitch`)
```text
<worker> audio-to-midi --input <source.wav> --out-midi <out.mid> [--model <path>]
```
Must write a standard `.mid` file to `<out.mid>`.

*(If no worker is configured, Anti-Logic's built-in zero-download **YIN Hum-to-MIDI** converter continues to work directly on CPU.)*

## Minimal Python Wrapper Example (`anti-logic-worker.py`)

```python
#!/usr/bin/env python3
import argparse, shutil, subprocess
from pathlib import Path

def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)

    sp = sub.add_parser("stem-split")
    sp.add_argument("--input", required=True)
    sp.add_argument("--out-dir", required=True)
    sp.add_argument("--model", default="htdemucs")

    mp = sub.add_parser("audio-to-midi")
    mp.add_argument("--input", required=True)
    mp.add_argument("--out-midi", required=True)
    mp.add_argument("--model", default=None)

    args = ap.parse_args()
    if args.cmd == "stem-split":
        out = Path(args.out_dir)
        tmp = out / "_demucs"
        tmp.mkdir(parents=True, exist_ok=True)
        subprocess.check_call(["demucs", "-n", Path(args.model).name, "-o", str(tmp), args.input])
        for wav in tmp.rglob("*.wav"):
            if wav.stem in {"vocals", "drums", "bass", "other", "guitar", "piano"}:
                shutil.copy2(wav, out / f"{wav.stem}.wav")
        shutil.rmtree(tmp, ignore_errors=True)
    elif args.cmd == "audio-to-midi":
        from basic_pitch.inference import predict_and_save
        out_path = Path(args.out_midi)
        predict_and_save([args.input], str(out_path.parent), save_midi=True, sonify_midi=False, save_model_outputs=False, save_notes=False)
        generated = next(out_path.parent.glob(f"{Path(args.input).stem}*.mid"), None)
        if generated and generated != out_path:
            generated.replace(out_path)

if __name__ == "__main__":
    main()
```

Auto-discovery order:
1. Custom path saved in **Prefs → Neural Models → Choose Worker…** (`config.json` → `neural_worker_cmd`).
2. `anti-logic-worker` or `anti-logic-worker.py` inside your configured **Models Folder**.
3. `anti-logic-worker` on system `PATH`.

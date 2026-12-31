#!/usr/bin/env python3
"""Optional companion Neural Worker for Anti-Logic (zero weights bundled in git).

Implements the CLI contract documented in `docs/neural-worker.md`:
  - `anti-logic-worker.py --check`
  - `anti-logic-worker.py stem-split --input <source.wav> --out-dir <cache_dir> [--model <name_or_path>]`
  - `anti-logic-worker.py audio-to-midi --input <source.wav> --out-midi <out.mid> [--model <path>]`

Outputs are written directly into Anti-Logic's `<session_dir>/neural_cache/` directory so
self-contained `.alo` v2 archives play back identically on systems without a GPU or Python.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import shutil
import subprocess
import sys
from pathlib import Path

STEM_NAMES = ("vocals", "drums", "bass", "other", "guitar", "piano")


def has_module(name: str) -> bool:
    return importlib.util.find_spec(name) is not None


def check_env() -> int:
    report = {
        "demucs_cli": shutil.which("demucs") is not None,
        "demucs_module": has_module("demucs"),
        "basic_pitch_module": has_module("basic_pitch"),
        "onnxruntime_module": has_module("onnxruntime"),
        "torch_module": has_module("torch"),
    }
    print(json.dumps(report, indent=2))
    return 0


def run_stem_split(input_path: Path, out_dir: Path, model_arg: str | None) -> int:
    if not input_path.is_file():
        print(f"Input audio not found: {input_path}", file=sys.stderr)
        return 1
    demucs_bin = shutil.which("demucs")
    if demucs_bin is None and not has_module("demucs"):
        print(
            "Demucs is not installed. Install locally (e.g. `pip install demucs`) "
            "and retry; Anti-Logic never bundles pretrained weights.",
            file=sys.stderr,
        )
        return 2

    model_name = "htdemucs"
    if model_arg:
        candidate = Path(model_arg)
        # Accept either a Demucs model name (`htdemucs_6s`) or a local filename hint.
        model_name = candidate.stem if candidate.suffix else candidate.name

    out_dir.mkdir(parents=True, exist_ok=True)
    tmp_dir = out_dir / "_demucs_tmp"
    shutil.rmtree(tmp_dir, ignore_errors=True)
    tmp_dir.mkdir(parents=True, exist_ok=True)
    try:
        cmd = [demucs_bin] if demucs_bin else [sys.executable, "-m", "demucs"]
        cmd += ["-n", model_name, "-o", str(tmp_dir), str(input_path)]
        subprocess.check_call(cmd)
        copied = 0
        for wav in tmp_dir.rglob("*.wav"):
            if wav.stem in STEM_NAMES:
                shutil.copy2(wav, out_dir / f"{wav.stem}.wav")
                copied += 1
        if copied == 0:
            print(f"Demucs produced no recognized stem WAVs under {tmp_dir}", file=sys.stderr)
            return 3
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)
    return 0


def run_audio_to_midi(input_path: Path, out_midi: Path, model_arg: str | None) -> int:
    if not input_path.is_file():
        print(f"Input audio not found: {input_path}", file=sys.stderr)
        return 1
    if not has_module("basic_pitch"):
        print(
            "spotify/basic-pitch is not installed. Install locally "
            "(e.g. `pip install basic-pitch`) or use Anti-Logic's built-in CPU Hum-to-MIDI.",
            file=sys.stderr,
        )
        return 2

    from basic_pitch.inference import predict_and_save  # type: ignore[import-not-found]

    out_midi.parent.mkdir(parents=True, exist_ok=True)
    kwargs = {
        "audio_path_list": [str(input_path)],
        "output_directory": str(out_midi.parent),
        "save_midi": True,
        "sonify_midi": False,
        "save_model_outputs": False,
        "save_notes": False,
    }
    if model_arg and Path(model_arg).exists():
        kwargs["model_or_model_path"] = model_arg
    predict_and_save(**kwargs)
    generated = next(out_midi.parent.glob(f"{input_path.stem}*.mid"), None)
    if generated is None:
        print(f"Basic Pitch did not emit a .mid file in {out_midi.parent}", file=sys.stderr)
        return 3
    if generated != out_midi:
        generated.replace(out_midi)
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description="Optional Anti-Logic Neural Worker Bridge")
    ap.add_argument("--check", action="store_true", help="Print JSON capability probe and exit")
    sub = ap.add_subparsers(dest="cmd")

    sp = sub.add_parser("stem-split", help="Separate an audio file into WAV stems via Demucs")
    sp.add_argument("--input", required=True)
    sp.add_argument("--out-dir", required=True)
    sp.add_argument("--model", default=None)

    mp = sub.add_parser("audio-to-midi", help="Transcribe polyphonic audio to MIDI via Basic Pitch")
    mp.add_argument("--input", required=True)
    mp.add_argument("--out-midi", required=True)
    mp.add_argument("--model", default=None)

    args = ap.parse_args()
    if args.check:
        return check_env()
    if args.cmd == "stem-split":
        return run_stem_split(Path(args.input), Path(args.out_dir), args.model)
    if args.cmd == "audio-to-midi":
        return run_audio_to_midi(Path(args.input), Path(args.out_midi), args.model)
    ap.print_help()
    return 1


if __name__ == "__main__":
    raise SystemExit(main())

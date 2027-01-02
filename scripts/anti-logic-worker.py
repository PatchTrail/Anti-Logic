#!/usr/bin/env python3
"""Optional companion Neural Worker for Anti-Logic (zero weights bundled in git).

Implements the CLI contract documented in `docs/neural-worker.md`:
  - `anti-logic-worker.py --check`
  - `anti-logic-worker.py stem-split --input <source.wav> --out-dir <cache_dir> [--model <name_or_path>] [--two-stems]`
  - `anti-logic-worker.py setup [--model <name>]`
  - `anti-logic-worker.py audio-to-midi --input <source.wav> --out-midi <out.mid> [--model <path>]`

Outputs are written directly into Anti-Logic's `<session_dir>/neural_cache/` directory so
self-contained `.alo` v2 archives play back identically on systems without a GPU or Python.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import shutil
import sys
from pathlib import Path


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
    if report["torch_module"]:
        report["device"] = pick_device("auto")
    print(json.dumps(report, indent=2))
    return 0


def progress(fraction: float, message: str) -> None:
    """One line per step; Anti-Logic shows it in its progress card."""
    print(f"PROGRESS {min(max(fraction, 0.0), 1.0):.3f} {message}", flush=True)


def load_demucs(model_name: str):
    import torch
    from demucs import pretrained

    # Demucs' official checkpoints are pickled model packages. Newer PyTorch refuses those unless
    # told otherwise; they come from Demucs' own server and their checksum is verified on download.
    original_load = torch.load

    def load(*args, **kwargs):
        kwargs["weights_only"] = False
        return original_load(*args, **kwargs)

    torch.load = load
    try:
        model = pretrained.get_model(model_name)
    finally:
        torch.load = original_load
    model.eval()
    return model


def run_setup(model_name: str) -> int:
    """Download the model now, so that the first separation does not need the internet."""
    progress(0.0, "Downloading the separation model")
    load_demucs(model_name)
    progress(1.0, "Ready")
    return 0


def pick_device(name: str) -> str:
    import torch

    if name != "auto":
        return name
    if torch.cuda.is_available():
        return "cuda"
    if getattr(torch.backends, "mps", None) and torch.backends.mps.is_available():
        return "mps"
    return "cpu"


def run_stem_split(
    input_path: Path, out_dir: Path, model_arg: str | None, two_stems: bool = False, device_arg: str = "auto"
) -> int:
    if not input_path.is_file():
        print(f"Input audio not found: {input_path}", file=sys.stderr)
        return 1
    if not has_module("demucs"):
        print(
            "Demucs is not installed. Use Prefs -> Advanced / AI -> Install in Anti-Logic, "
            "or `pip install demucs soundfile`.",
            file=sys.stderr,
        )
        return 2

    progress(0.01, "Loading the model")
    import demucs.apply as demucs_apply
    import julius
    import numpy as np
    import soundfile as sf
    import torch

    device = pick_device(device_arg)
    if model_arg:
        candidate = Path(model_arg)
        # Accept either a Demucs model name (`htdemucs_6s`) or a local filename hint.
        model_name = candidate.stem if candidate.suffix else candidate.name
    else:
        model_name = "htdemucs"
    model = load_demucs(model_name)

    audio, rate = sf.read(str(input_path), dtype="float32", always_2d=True)
    frames = audio.shape[0]
    if frames == 0:
        print("The clip is empty.", file=sys.stderr)
        return 1
    stereo = np.repeat(audio, 2, axis=1) if audio.shape[1] == 1 else audio[:, :2]
    source = torch.from_numpy(np.ascontiguousarray(stereo.T))
    mix = julius.resample_frac(source, rate, model.samplerate)

    ref = mix.mean(0)
    mean, std = ref.mean(), ref.std() + 1e-8

    # Demucs reports its position through tqdm: forward it.
    bags = len(getattr(model, "models", [None]))
    finished = 0

    class Bar:
        def __init__(self, items, **_):
            self.items = list(items)

        def __iter__(self):
            nonlocal finished
            for i, item in enumerate(self.items):
                done = (finished + i / max(len(self.items), 1)) / bags
                progress(0.05 + 0.88 * done, "Separating")
                yield item
            finished += 1

    demucs_apply.tqdm.tqdm = Bar

    def separate(on: str):
        nonlocal finished
        finished = 0
        with torch.no_grad():
            return demucs_apply.apply_model(
                model, ((mix - mean) / std)[None], device=on, shifts=1, split=True, overlap=0.25, progress=True
            )[0].cpu()

    try:
        parts = separate(device)
    except RuntimeError as err:  # typically: the GPU is out of memory
        if device == "cpu":
            raise
        print(f"{device} failed ({err}), continuing on the CPU", file=sys.stderr)
        progress(0.05, "Not enough GPU memory, using the CPU")
        parts = separate("cpu")
    parts = parts * std + mean

    progress(0.95, "Saving")
    stems = {}
    for name, part in zip(model.sources, parts):
        back = julius.resample_frac(part, model.samplerate, rate)
        fitted = torch.zeros(2, frames)
        n = min(frames, back.shape[-1])
        fitted[:, :n] = back[:, :n]
        stems[name] = fitted
    if two_stems:
        # Everything that is not the voice: both files together give exactly the original.
        stems = {"vocals": stems["vocals"], "instrumental": source - stems["vocals"]}

    out_dir.mkdir(parents=True, exist_ok=True)
    for name, part in stems.items():
        peak = float(part.abs().max())
        # 24 bit keeps files small; only audio above full scale needs floating point.
        subtype = "FLOAT" if peak > 1.0 else "PCM_24"
        sf.write(str(out_dir / f"{name}.wav"), part.numpy().T, rate, subtype=subtype)
    progress(1.0, "Done")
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

    sp.add_argument("--two-stems", action="store_true", help="Write vocals.wav and instrumental.wav only")
    sp.add_argument("--device", default="auto", help="auto, cuda, mps or cpu")

    st = sub.add_parser("setup", help="Download the separation model")
    st.add_argument("--model", default="htdemucs")

    mp = sub.add_parser("audio-to-midi", help="Transcribe polyphonic audio to MIDI via Basic Pitch")
    mp.add_argument("--input", required=True)
    mp.add_argument("--out-midi", required=True)
    mp.add_argument("--model", default=None)

    args = ap.parse_args()
    if args.check:
        return check_env()
    if args.cmd == "stem-split":
        return run_stem_split(Path(args.input), Path(args.out_dir), args.model, args.two_stems, args.device)
    if args.cmd == "setup":
        return run_setup(args.model)
    if args.cmd == "audio-to-midi":
        return run_audio_to_midi(Path(args.input), Path(args.out_midi), args.model)
    ap.print_help()
    return 1


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Optional companion Neural Worker for Anti-Logic (zero weights bundled in git).

Implements the CLI contract documented in `docs/neural-worker.md`:
  - `anti-logic-worker.py --check`
  - `anti-logic-worker.py stem-split --input <source.wav> --out-dir <cache_dir> [--model <name_or_path>] [--two-stems]`
        [--voice-model kim|viperx|demucs]
  - `anti-logic-worker.py setup [--model <name>] [--voice-model kim|viperx|demucs]`
  - `anti-logic-worker.py audio-to-midi --input <source.wav> --out-midi <out.mid> [--model <path>]`

Outputs are written directly into Anti-Logic's `<session_dir>/neural_cache/` directory so
self-contained `.alo` v2 archives play back identically on systems without a GPU or Python.
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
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


# Voice models, downloaded from where they are published. The checksum is verified before use.
VOICE_MODELS = {
    # Mel-Band RoFormer by Kimberley Jensen, MIT license.
    "kim": {
        "url": "https://huggingface.co/KimberleyJSN/melbandroformer/resolve/main/MelBandRoformer.ckpt",
        "sha256": "87201f4d31afb5bc79993230fc49446918425574db48c01c405e44f365c7559e",
        "chunk": 441 * 1100,
    },
    # BS-RoFormer by Viperx. Its maker has not published a license.
    "viperx": {
        "url": "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/"
        "model_bs_roformer_ep_368_sdr_12.9628.ckpt",
        "sha256": "f6c94864adfb73bbb0ca58ec14d58dd0b364549e9fb61433ae51916f3e2f8d0b",
        "chunk": 441 * 800,
    },
}
VOICE_RATE = 44100
# Free GPU memory needed; below this, or without a GPU, they would take far too long.
VOICE_GPU_BYTES = 4 * 1024**3


def voice_model_path(name: str) -> Path:
    base = os.environ.get("TORCH_HOME") or Path.home() / ".cache" / "anti-logic"
    return Path(base) / "voice" / f"{name}.ckpt"


def fetch_voice_model(name: str, start: float, end: float) -> Path:
    """Download the model unless it is there already. An interrupted download continues later."""
    import urllib.request

    path = voice_model_path(name)
    if path.is_file():
        return path
    spec = VOICE_MODELS[name]
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_suffix(".part")
    have = part.stat().st_size if part.is_file() else 0
    request = urllib.request.Request(spec["url"], headers={"User-Agent": "anti-logic"})
    if have:
        request.add_header("Range", f"bytes={have}-")
    try:
        response = urllib.request.urlopen(request, timeout=30)
    except urllib.error.HTTPError as err:
        if err.code != 416:  # 416: everything is here already, only the check is missing
            raise
        response = None
    if response is not None:
        with response:
            if response.status != 206:
                have = 0
            total = have + int(response.headers.get("Content-Length") or 0)
            shown = -1
            with open(part, "ab" if have else "wb") as out:
                while block := response.read(1 << 20):
                    out.write(block)
                    have += len(block)
                    if total and have * 100 // total != shown:
                        shown = have * 100 // total
                        text = f"Downloading the voice model ({have >> 20} of {total >> 20} MB)"
                        progress(start + (end - start) * have / total, text)
            if have < total:
                raise OSError("the download stopped early")
    digest = hashlib.sha256()
    with open(part, "rb") as f:
        while block := f.read(1 << 22):
            digest.update(block)
    if digest.hexdigest() != spec["sha256"]:
        part.unlink()
        raise OSError("the downloaded voice model is damaged")
    part.replace(path)
    return path


class VoiceModel:
    """Runs a BS-RoFormer or Mel-Band RoFormer directly from its weights.

    The spectrum is cut into 60 bands. Attention runs along time and then along the bands, and the
    result is a mask that keeps the voice.
    """

    HEADS = 8
    BANDS = (2,) * 24 + (4,) * 12 + (12,) * 8 + (24,) * 8 + (48,) * 8 + (128, 129)

    def __init__(self, path: Path, device: str):
        import torch

        self.w = {k: v.to(device) for k, v in torch.load(path, map_location="cpu", weights_only=True).items()}
        self.device = device
        self.window = torch.hann_window(2048, device=device)
        self.depth = 1 + max(int(k.split(".")[1]) for k in self.w if k.startswith("layers."))
        # Only the BS variant normalises once at the end; the other overlaps its bands on a mel scale.
        self.mel = "final_norm.gamma" not in self.w
        if self.mel:
            bands = self.mel_bands()
            self.sizes = [4 * len(b) for b in bands]
            bins = torch.cat([torch.as_tensor(b) for b in bands])
            self.overlaps = torch.bincount(bins, minlength=1025).clamp(min=1).repeat_interleave(2)[:, None].to(device)
            self.bins = (bins[:, None] * 2 + torch.arange(2)).flatten().to(device)
        else:
            self.sizes = [4 * n for n in self.BANDS]

    @staticmethod
    def mel_bands():
        """The frequency bins of each of 60 triangular bands on the Slaney mel scale."""
        import numpy as np

        per_mel, knee, log_step = 200.0 / 3, 1000.0, np.log(6.4) / 27
        top = knee / per_mel + np.log(VOICE_RATE / 2 / knee) / log_step
        mels = np.linspace(0.0, top, 62)
        hz = np.where(mels < 15.0, mels * per_mel, knee * np.exp(log_step * (mels - 15.0)))
        bins = np.fft.rfftfreq(2048, 1.0 / VOICE_RATE)
        bands = [np.flatnonzero((bins > lo) & (bins < hi)) for lo, hi in zip(hz[:-2], hz[2:])]
        bands[0] = np.union1d(bands[0], [0])
        bands[-1] = np.union1d(bands[-1], [1024])
        return bands

    def norm(self, x, name: str):
        import torch.nn.functional as F

        gamma = self.w[name + ".gamma"]
        return (F.normalize(x.float(), dim=-1) * gamma.shape[0] ** 0.5 * gamma).to(x.dtype)

    def linear(self, x, name: str):
        import torch.nn.functional as F

        return F.linear(x, self.w[name + ".weight"], self.w.get(name + ".bias"))

    def rotate(self, x, freqs):
        import torch

        angle = torch.outer(torch.arange(x.shape[-2], device=x.device, dtype=torch.float32), freqs.float())
        angle = angle.repeat_interleave(2, dim=-1)
        turned = torch.stack((-x[..., 1::2], x[..., ::2]), dim=-1).flatten(-2)
        return (x.float() * angle.cos() + turned.float() * angle.sin()).to(x.dtype)

    def transformer(self, x, name: str):
        import torch.nn.functional as F

        attn, ff = name + ".layers.0.0", name + ".layers.0.1.net"
        h = self.norm(x, attn + ".norm")
        b, n, _ = h.shape
        q, k, v = self.linear(h, attn + ".to_qkv").view(b, n, 3, self.HEADS, -1).permute(2, 0, 3, 1, 4)
        freqs = self.w[attn + ".rotary_embed.freqs"]
        out = F.scaled_dot_product_attention(self.rotate(q, freqs), self.rotate(k, freqs), v)
        gates = self.linear(h, attn + ".to_gates").sigmoid().transpose(1, 2)[..., None]
        x = x + self.linear((out * gates).transpose(1, 2).flatten(2), attn + ".to_out.0")
        x = x + self.linear(F.gelu(self.linear(self.norm(x, ff + ".0"), ff + ".1")), ff + ".4")
        return self.norm(x, name + ".norm") if self.mel else x

    def voice_of(self, audio):
        """`audio`: stereo samples at 44.1 kHz."""
        import torch
        import torch.nn.functional as F

        spec = torch.stft(audio, 2048, 441, window=self.window, return_complex=True)
        spec = spec.transpose(0, 1).flatten(0, 1)  # left and right side by side for every frequency
        picked = spec[self.bins] if self.mel else spec
        x = torch.view_as_real(picked).transpose(0, 1).flatten(1)
        half = self.device == "cuda"
        with torch.autocast("cuda", dtype=torch.float16, enabled=half):
            x = torch.stack(
                [
                    self.linear(self.norm(part, f"band_split.to_features.{i}.0"), f"band_split.to_features.{i}.1")
                    for i, part in enumerate(x.split(self.sizes, dim=-1))
                ],
                dim=1,
            )
            for layer in range(self.depth):
                x = self.transformer(x.transpose(0, 1), f"layers.{layer}.0").transpose(0, 1)
                x = self.transformer(x, f"layers.{layer}.1")
            if not self.mel:
                x = self.norm(x, "final_norm")
            masks = []
            for i, h in enumerate(x.unbind(1)):
                name, step = f"mask_estimators.0.to_freqs.{i}.0", 0
                while f"{name}.{step + 2}.weight" in self.w:
                    h = torch.tanh(self.linear(h, f"{name}.{step}"))
                    step += 2
                masks.append(F.glu(self.linear(h, f"{name}.{step}"), dim=-1))
        mask = torch.cat(masks, dim=-1).float()
        mask = torch.view_as_complex(mask.unflatten(-1, (-1, 2)).contiguous()).transpose(0, 1)
        if self.mel:
            mask = torch.zeros_like(spec).index_add_(0, self.bins, mask) / self.overlaps
        voice = (spec * mask).unflatten(0, (-1, 2)).transpose(0, 1)
        return torch.istft(voice, 2048, 441, window=self.window, length=audio.shape[-1])


def extract_voice(source, rate: int, name: str, device: str, start: float, end: float):
    """The voice in `source` (stereo, any sample rate), with exactly the same length."""
    import julius
    import torch

    path = fetch_voice_model(name, start, start + 0.3 * (end - start))
    progress(start, "Loading the voice model")
    model = VoiceModel(path, device)
    mix = julius.resample_frac(source, rate, VOICE_RATE)
    # The models know songs up to full scale only.
    level = max(float(mix.abs().max()), 1.0)
    mix = mix / level
    chunk = VOICE_MODELS[name]["chunk"]
    total = mix.shape[-1]
    last = max(total - chunk, 0)
    starts = sorted({*range(0, last, chunk // 4), last})
    fade = torch.hann_window(chunk) + 1e-5
    voice, weight = torch.zeros_like(mix), torch.zeros(total)
    with torch.inference_mode():
        for i, at in enumerate(starts):
            progress(start + (end - start) * i / len(starts), "Finding the voice")
            part = mix[:, at : at + chunk]
            n = part.shape[-1]
            # A clip shorter than one window still needs a few frames to work with.
            padded = torch.nn.functional.pad(part, (0, max(VOICE_RATE - n, 0)))
            voice[:, at : at + n] += model.voice_of(padded.to(device)).cpu()[:, :n] * fade[:n]
            weight[at : at + n] += fade[:n]
    back = julius.resample_frac(voice / weight * level, VOICE_RATE, rate)
    fitted = torch.zeros_like(source)
    n = min(source.shape[-1], back.shape[-1])
    fitted[:, :n] = back[:, :n]
    return fitted


def voice_device(device: str) -> str | None:
    """Where the voice model can run in a reasonable time, if anywhere."""
    import torch

    if device == "cuda":
        return device if torch.cuda.mem_get_info()[0] >= VOICE_GPU_BYTES else None
    return device if device == "mps" else None


def run_setup(model_name: str, voice_model: str = "demucs") -> int:
    """Download the model now, so that the first separation does not need the internet."""
    progress(0.0, "Downloading the separation model")
    load_demucs(model_name)
    if voice_model in VOICE_MODELS:
        fetch_voice_model(voice_model, 0.2, 0.99)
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
    input_path: Path,
    out_dir: Path,
    model_arg: str | None,
    two_stems: bool = False,
    device_arg: str = "auto",
    voice_model: str = "demucs",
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

    audio, rate = sf.read(str(input_path), dtype="float32", always_2d=True)
    frames = audio.shape[0]
    if frames == 0:
        print("The clip is empty.", file=sys.stderr)
        return 1
    stereo = np.repeat(audio, 2, axis=1) if audio.shape[1] == 1 else audio[:, :2]
    source = torch.from_numpy(np.ascontiguousarray(stereo.T))

    # First take out the voice with the model made for it; Demucs then splits what is left.
    voice = None
    if voice_model in VOICE_MODELS:
        end = 0.94 if two_stems else 0.8
        on = voice_device(device)
        if on is None:
            note("Used the fast method: the chosen voice model needs a graphics card with 4 GB of free memory.")
        else:
            try:
                voice = extract_voice(source, rate, voice_model, on, 0.02, end)
            except torch.cuda.OutOfMemoryError:
                note("Used the fast method: the graphics card ran out of memory.")
            except OSError as err:
                note(f"Used the fast method: the voice model could not be downloaded ({err}).")
            if on == "cuda":
                torch.cuda.empty_cache()
    if voice is not None and two_stems:
        return save_stems({"vocals": voice, "instrumental": source - voice}, out_dir, rate)

    music = source if voice is None else source - voice
    begin = 0.05 if voice is None else 0.82
    model = load_demucs(model_name)
    mix = julius.resample_frac(music, rate, model.samplerate)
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
                progress(begin + (0.93 - begin) * done, "Separating")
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
        progress(begin, "Not enough GPU memory, using the CPU")
        parts = separate("cpu")
    parts = parts * std + mean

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
    elif voice is not None:
        # What the voice model left behind belongs to the music, so that all parts give the original.
        stems["vocals"] = voice
        stems["other"] = source - sum(part for name, part in stems.items() if name != "other")
    return save_stems(stems, out_dir, rate)


def note(message: str) -> None:
    """Something the user should know about the finished result."""
    print(f"NOTE {message}", flush=True)


def save_stems(stems: dict, out_dir: Path, rate: int) -> int:
    import soundfile as sf

    progress(0.95, "Saving")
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
    voices = [*VOICE_MODELS, "demucs"]
    sp.add_argument("--voice-model", default="demucs", choices=voices, help="What takes out the voice")

    st = sub.add_parser("setup", help="Download the separation model")
    st.add_argument("--model", default="htdemucs")
    st.add_argument("--voice-model", default="demucs", choices=voices)

    mp = sub.add_parser("audio-to-midi", help="Transcribe polyphonic audio to MIDI via Basic Pitch")
    mp.add_argument("--input", required=True)
    mp.add_argument("--out-midi", required=True)
    mp.add_argument("--model", default=None)

    args = ap.parse_args()
    if args.check:
        return check_env()
    if args.cmd == "stem-split":
        return run_stem_split(Path(args.input), Path(args.out_dir), args.model, args.two_stems, args.device, args.voice_model)
    if args.cmd == "setup":
        return run_setup(args.model, args.voice_model)
    if args.cmd == "audio-to-midi":
        return run_audio_to_midi(Path(args.input), Path(args.out_midi), args.model)
    ap.print_help()
    return 1


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env bash
# Portable installer for Anti-Logic DAW on Linux.
# Detects system package manager, installs missing build/audio dependencies (optional prompt),
# fetches the optional GeneralUser GS SoundFont once, builds release binaries, and installs
# desktop entry + icons cleanly into $HOME (zero hardcoded paths).
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/anti-logic"
BUNDLED_DIR="$DATA_DIR/bundled"
BIN_DIR="${HOME}/.local/bin"
APPS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICON_BASE="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"

AUTO_YES=0
SKIP_DEPS=0
SKIP_SF2=0
for arg in "$@"; do
  case "$arg" in
    -y|--yes) AUTO_YES=1 ;;
    --skip-deps) SKIP_DEPS=1 ;;
    --skip-soundfont) SKIP_SF2=1 ;;
    -h|--help)
      echo "Usage: ./scripts/install.sh [-y|--yes] [--skip-deps] [--skip-soundfont]"
      exit 0
      ;;
  esac
done

echo "==> Anti-Logic Installer"
echo "    Source: $REPO_ROOT"
echo "    Data:   $DATA_DIR"
echo "    Bin:    $BIN_DIR"

# 1. Check / install distro build & runtime dependencies
install_deps() {
  local pm=""
  local -a pkgs=()
  if command -v pacman >/dev/null 2>&1; then
    pm="pacman"
    pkgs=(base-devel pkgconf clang pipewire alsa-lib libx11 libxkbcommon wayland fontconfig freetype2 curl ffmpeg)
  elif command -v apt-get >/dev/null 2>&1; then
    pm="apt"
    pkgs=(build-essential pkg-config clang libclang-dev libpipewire-0.3-dev libspa-0.2-dev libasound2-dev libx11-dev libxkbcommon-dev libwayland-dev libfontconfig1-dev libfreetype-dev curl ffmpeg)
  elif command -v dnf >/dev/null 2>&1; then
    pm="dnf"
    pkgs=(gcc gcc-c++ make pkgconf-pkg-config clang clang-devel pipewire-devel alsa-lib-devel libX11-devel libxkbcommon-devel wayland-devel fontconfig-devel freetype-devel curl ffmpeg)
  elif command -v zypper >/dev/null 2>&1; then
    pm="zypper"
    pkgs=(gcc gcc-c++ make pkg-config clang pipewire-devel alsa-devel libX11-devel libxkbcommon-devel wayland-devel fontconfig-devel freetype2-devel curl ffmpeg)
  fi

  if [[ -z "$pm" ]]; then
    echo "NOTE: Unknown package manager. Please ensure these dependencies are installed:"
    echo "  C/C++ compiler, pkg-config, libclang, PipeWire dev, ALSA dev, X11 dev, Wayland dev, libxkbcommon dev, fontconfig/freetype dev, curl."
    return
  fi

  # Check whether core build deps are already present to avoid unnecessary sudo calls.
  if command -v cc >/dev/null 2>&1 && command -v pkg-config >/dev/null 2>&1 \
     && pkg-config --exists libpipewire-0.3 alsa x11 wayland-client xkbcommon fontconfig 2>/dev/null \
     && command -v clang >/dev/null 2>&1; then
    echo "==> System dependencies already satisfied ($pm)."
    return
  fi

  echo "==> Missing build/audio dependencies detected for $pm:"
  echo "    ${pkgs[*]}"
  local proceed=0
  if [[ "$AUTO_YES" -eq 1 ]]; then
    proceed=1
  else
    read -r -p "Install them now using sudo? [Y/n] " ans || ans="n"
    [[ -z "$ans" || "$ans" =~ ^[Yy]$ ]] && proceed=1
  fi

  if [[ "$proceed" -ne 1 ]]; then
    echo "Skipping package installation. Re-run with --skip-deps once installed."
    return
  fi

  case "$pm" in
    pacman) sudo pacman -S --needed --noconfirm "${pkgs[@]}" ;;
    apt)    sudo apt-get update && sudo apt-get install -y "${pkgs[@]}" ;;
    dnf)    sudo dnf install -y "${pkgs[@]}" ;;
    zypper) sudo zypper --non-interactive install "${pkgs[@]}" ;;
  esac
}

if [[ "$SKIP_DEPS" -eq 0 ]]; then
  install_deps
fi

# 2. Check / install Rust toolchain
if ! command -v cargo >/dev/null 2>&1; then
  if [[ -x "$HOME/.cargo/bin/cargo" ]]; then
    export PATH="$HOME/.cargo/bin:$PATH"
  else
    echo "==> Rust toolchain (cargo) not found."
    if [[ "$AUTO_YES" -eq 1 ]]; then
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
      export PATH="$HOME/.cargo/bin:$PATH"
    else
      read -r -p "Install Rust via rustup.rs now? [Y/n] " ans || ans="n"
      if [[ -z "$ans" || "$ans" =~ ^[Yy]$ ]]; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
        export PATH="$HOME/.cargo/bin:$PATH"
      else
        echo "ERROR: cargo is required to build Anti-Logic." >&2
        exit 1
      fi
    fi
  fi
fi

# 3. Install bundled CC0 drum kits & optional GeneralUser GS SoundFont
mkdir -p "$BUNDLED_DIR"
cp -rn "$REPO_ROOT/assets/drums" "$BUNDLED_DIR/" 2>/dev/null || cp -r "$REPO_ROOT/assets/drums" "$BUNDLED_DIR/"
if [[ "$SKIP_SF2" -eq 0 ]]; then
  "$REPO_ROOT/scripts/fetch-assets.sh"
fi

# 4. Build release binaries (`anti-logic` + `daw-scan`)
echo "==> Building Anti-Logic (release)..."
(cd "$REPO_ROOT" && cargo build --release -p daw-ui -p daw-scan)

# 5. Install binaries, icons, and desktop entry into $HOME
mkdir -p "$BIN_DIR" "$APPS_DIR"
cp "$REPO_ROOT/target/release/anti-logic" "$BIN_DIR/anti-logic"
cp "$REPO_ROOT/target/release/daw-scan" "$BIN_DIR/daw-scan"
chmod +x "$BIN_DIR/anti-logic" "$BIN_DIR/daw-scan"

for sz in 64 128 256 512; do
  mkdir -p "$ICON_BASE/${sz}x${sz}/apps"
  cp "$REPO_ROOT/assets/branding/anti-logic-${sz}.png" "$ICON_BASE/${sz}x${sz}/apps/anti-logic.png"
done

cat > "$APPS_DIR/anti-logic.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Anti-Logic
Comment=Native Linux Digital Audio Workstation
Exec=$BIN_DIR/anti-logic --open %f
Icon=anti-logic
Terminal=false
Categories=AudioVideo;Audio;Midi;Sequencer;
MimeType=application/x-anti-logic-project;
StartupWMClass=anti-logic
EOF

if [[ -f "$REPO_ROOT/scripts/anti-logic.xml" ]]; then
  MIME_DIR="$HOME/.local/share/mime/packages"
  mkdir -p "$MIME_DIR"
  cp "$REPO_ROOT/scripts/anti-logic.xml" "$MIME_DIR/anti-logic.xml"
  command -v update-mime-database >/dev/null 2>&1 && update-mime-database "$HOME/.local/share/mime" 2>/dev/null || true
fi

command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" 2>/dev/null || true

# 6. Friendly realtime-audio check (non-fatal)
if ! id -nG "$USER" | tr ' ' '\n' | grep -qxE "audio|realtime"; then
  echo ""
  echo "TIP: For lowest-latency SCHED_FIFO audio, consider adding your user to the 'audio' group"
  echo "     (sudo usermod -aG audio \"\$USER\") and logging out/in."
fi

echo ""
echo "==> Installed successfully!"
echo "    Run: anti-logic   (ensure $BIN_DIR is in your PATH)"
echo "    Or launch 'Anti-Logic' from your application menu."

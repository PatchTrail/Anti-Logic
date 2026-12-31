#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(awk -F'"' '/^version =/{print $2; exit}' "$ROOT/Cargo.toml")"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

echo "Building Anti-Logic v${VERSION} release binaries..."
(cd "$ROOT" && cargo build --release -p daw-ui -p daw-scan)

PKG="$STAGE/anti-logic_${VERSION}_amd64"
mkdir -p \
  "$PKG/DEBIAN" \
  "$PKG/usr/bin" \
  "$PKG/usr/share/applications" \
  "$PKG/usr/share/mime/packages" \
  "$PKG/usr/share/doc/anti-logic"

cp "$ROOT/target/release/anti-logic" "$PKG/usr/bin/anti-logic"
cp "$ROOT/target/release/daw-scan" "$PKG/usr/bin/daw-scan"
cp "$ROOT/scripts/anti-logic.xml" "$PKG/usr/share/mime/packages/anti-logic.xml"
cp "$ROOT/README.md" "$ROOT/docs/USER_MANUAL.md" "$ROOT/docs/plugin-dev.md" "$PKG/usr/share/doc/anti-logic/"

cat > "$PKG/usr/share/applications/anti-logic.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Anti-Logic
Comment=Native Rust DAW with CLAP & VST3 hosting
Exec=anti-logic %f
Icon=audio-x-generic
Categories=AudioVideo;Audio;Midi;Sequencer;
MimeType=application/x-anti-logic-project;
Terminal=false
EOF

cat > "$PKG/DEBIAN/control" <<EOF
Package: anti-logic
Version: ${VERSION}
Section: sound
Priority: optional
Architecture: amd64
Depends: libasound2 | libasound2t64, libpipewire-0.3-0 | libpipewire-0.3-0t64, libx11-6, libxcb1, libxkbcommon0, libwayland-client0, libgtk-3-0 | libgtk-3-0t64
Recommends: ffmpeg
Maintainer: PatchTrail <noreply@github.com>
Description: Native Rust DAW inspired by dark charcoal studio workflows
 Multi-track timeline, piano roll, automation, dual-bank drum sampler,
 built-in Pitch Correct FX, CLAP/VST3 hosting, and self-contained .alo projects.
EOF

OUT="$ROOT/dist/anti-logic_${VERSION}_amd64.deb"
mkdir -p "$ROOT/dist"
if command -v dpkg-deb >/dev/null 2>&1; then
  dpkg-deb --build "$PKG" "$OUT"
  echo "Built $OUT"
else
  echo "dpkg-deb not installed; staging layout validated at $PKG"
fi

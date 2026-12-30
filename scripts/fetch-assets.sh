#!/usr/bin/env bash
set -euo pipefail

DEST="${XDG_DATA_HOME:-$HOME/.local/share}/takt/bundled"
mkdir -p "$DEST"

if [[ ! -f "$DEST/GeneralUser-GS.sf2" ]]; then
  echo "Downloading GeneralUser GS v2.0.3 SoundFont..."
  curl -fsSL \
    "https://raw.githubusercontent.com/mrbumpy409/GeneralUser-GS/main/GeneralUser-GS.sf2" \
    -o "$DEST/GeneralUser-GS.sf2.tmp"
  mv "$DEST/GeneralUser-GS.sf2.tmp" "$DEST/GeneralUser-GS.sf2"
fi

if [[ ! -f "$DEST/GeneralUser-GS-LICENSE.txt" ]]; then
  curl -fsSL \
    "https://raw.githubusercontent.com/mrbumpy409/GeneralUser-GS/main/documentation/LICENSE.txt" \
    -o "$DEST/GeneralUser-GS-LICENSE.txt"
fi

echo "Bundled assets ready in $DEST:"
ls -lh "$DEST"

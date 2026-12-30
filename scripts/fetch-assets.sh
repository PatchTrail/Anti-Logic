#!/usr/bin/env bash
set -euo pipefail

DEST="${XDG_DATA_HOME:-$HOME/.local/share}/anti-logic/bundled"
LEGACY="${XDG_DATA_HOME:-$HOME/.local/share}/takt/bundled"
mkdir -p "$DEST"

if [[ ! -f "$DEST/GeneralUser-GS.sf2" && -f "$LEGACY/GeneralUser-GS.sf2" ]]; then
  echo "Reusing existing GeneralUser-GS.sf2 from $LEGACY..."
  cp -n "$LEGACY/GeneralUser-GS.sf2" "$DEST/GeneralUser-GS.sf2"
  [[ -f "$LEGACY/GeneralUser-GS-LICENSE.txt" ]] && cp -n "$LEGACY/GeneralUser-GS-LICENSE.txt" "$DEST/GeneralUser-GS-LICENSE.txt"
fi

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

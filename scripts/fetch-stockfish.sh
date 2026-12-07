#!/usr/bin/env bash
# Downloads Stockfish 19 (universal x86-64 build) into src-tauri/binaries/ for Tauri's sidecar.
set -euo pipefail
cd "$(dirname "$0")/.."
TRIPLE=$(rustc --print host-tuple)
case "$TRIPLE" in
  x86_64-unknown-linux-gnu) ASSET=stockfish-linux-x86-64-universal.tar.gz ;;
  *) echo "Unsupported platform $TRIPLE (Windows: use scripts/fetch-stockfish.ps1)" >&2; exit 1 ;;
esac
URL="https://github.com/official-stockfish/Stockfish/releases/download/sf_19/$ASSET"
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
curl -fL "$URL" -o "$TMP/sf.tar.gz"
tar -xzf "$TMP/sf.tar.gz" -C "$TMP"
mkdir -p src-tauri/binaries
cp "$TMP"/stockfish/stockfish-linux-x86-64-universal "src-tauri/binaries/stockfish-$TRIPLE"
cp "$TMP"/stockfish/Copying.txt src-tauri/binaries/Copying.txt
chmod +x "src-tauri/binaries/stockfish-$TRIPLE"
echo "Installed src-tauri/binaries/stockfish-$TRIPLE"

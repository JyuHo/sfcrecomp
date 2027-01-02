#!/usr/bin/env bash
# Construit un paquet de release Linux : binaire + README/LICENSE/docs.
# Usage : scripts/package-release.sh [dossier_sortie]
# Variables : TARGET (défaut linux-x86_64), OUT_DIR (défaut dist), SKIP_BUILD=1.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TARGET="${TARGET:-linux-x86_64}"
OUT_DIR="${OUT_DIR:-dist}"
if [ "$#" -ge 1 ] && [ -n "$1" ]; then
  OUT_DIR="$1"
fi

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  cargo build --release -p sfcrecomp-cli --locked
fi

BIN="target/release/sfcrecomp"
if [ ! -x "$BIN" ]; then
  echo "package-release: binaire introuvable : $BIN" >&2
  exit 1
fi

VERSION="$("$BIN" --version | awk '{print $2}')"
NAME="sfcrecomp-$VERSION-$TARGET"
STAGE="$OUT_DIR/$NAME"
ARCHIVE="$OUT_DIR/$NAME.tar.gz"

rm -rf "$STAGE" "$ARCHIVE" "$ARCHIVE.sha256"
mkdir -p "$STAGE"
cp "$BIN" "$STAGE/sfcrecomp"
cp README.md LICENSE "$STAGE/"
mkdir -p "$STAGE/licences"
cp crates/sfcrecomp-frontend/assets/fonts/*-OFL.txt "$STAGE/licences/"
cp -R docs "$STAGE/docs"
chmod 755 "$STAGE/sfcrecomp"

tar -C "$OUT_DIR" -czf "$ARCHIVE" "$NAME"
rm -rf "$STAGE"
(
  cd "$OUT_DIR"
  sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256"
)
echo "Paquet Linux : $ARCHIVE"
echo "Empreinte    : $OUT_DIR/$NAME.tar.gz.sha256"

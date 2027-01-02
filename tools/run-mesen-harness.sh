#!/usr/bin/env bash
# Lance Mesen2 en mode headless (--testrunner) sur une ROM et imprime les
# hashes de frames au format du harnais sfcrecomp.
#
# Usage : tools/run-mesen-harness.sh <rom> [frames] [timeout_secondes]
# Variables :
#   MESEN_BIN   chemin du binaire Mesen (défaut : ~/Applications/Mesen2/Mesen)
set -euo pipefail

if [ "$#" -lt 1 ]; then
  echo "Usage : $0 <rom> [frames=60] [timeout_secondes=60]" >&2
  exit 2
fi

ROM="$1"
FRAMES="${2:-60}"
TIMEOUT="${3:-60}"
MESEN_BIN="${MESEN_BIN:-$HOME/Applications/Mesen2/Mesen}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [ ! -x "$MESEN_BIN" ]; then
  echo "Mesen introuvable ou non exécutable : $MESEN_BIN" >&2
  echo "Installer Mesen2 (MesenCE 2.2.1) ou définir MESEN_BIN." >&2
  exit 1
fi

if ! [[ "$FRAMES" =~ ^[0-9]+$ ]] || [ "$FRAMES" -lt 1 ]; then
  echo "frames doit être un entier >= 1" >&2
  exit 2
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

sed "s/^local MAX_FRAMES = 60$/local MAX_FRAMES = ${FRAMES}/" \
  "$SCRIPT_DIR/mesen/hash_frames.lua" > "$TMP_DIR/hash_frames.lua"

# Configuration jetable : sans elle, MesenCE recharge la SRAM laissée par une
# exécution précédente (ou parallèle) d'une ROM de même nom.
MESEN_HOME="${XDG_CONFIG_HOME:-$HOME/.config}/MesenCE"
mkdir "$TMP_DIR/MesenCE"
[ -f "$MESEN_HOME/settings.json" ] && cp "$MESEN_HOME/settings.json" "$TMP_DIR/MesenCE/"
[ -d "$MESEN_HOME/Firmware" ] && ln -s "$MESEN_HOME/Firmware" "$TMP_DIR/MesenCE/Firmware"
export XDG_CONFIG_HOME="$TMP_DIR"

# --snes.DisableFrameSkipping=true est indispensable : sans lui, le mode
# testrunner saute des rendus de frames en avance rapide et les hashes ne
# correspondent plus aux frames émulées. RamPowerOnState=AllZeros fige l'état
# initial de la RAM (comme sfcrecomp).
"$MESEN_BIN" --testrunner --novideo --noaudio --noinput --enablestdout \
  --timeout="$TIMEOUT" --snes.DisableFrameSkipping=true \
  --snes.RamPowerOnState=AllZeros "$ROM" "$TMP_DIR/hash_frames.lua" 2>&1 \
  | grep -E '^(HASH|DONE) ' || {
    status=${PIPESTATUS[0]}
    echo "Mesen a échoué (code $status) ou aucun hash produit." >&2
    exit 1
  }

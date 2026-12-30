#!/usr/bin/env bash
# Télécharge les ROMs de test libres et la suite 65816 dans tests/roms/
# (répertoire ignoré par git). Aucune ROM commerciale n'est téléchargée ici.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="${SFCRECOMP_TEST_ROMS:-$ROOT/tests/roms}"

SNES_TEST_ROMS_URL="https://github.com/undisbeliever/snes-test-roms/releases/download/v20210217/snes-test-roms-20210217.zip"
SNES_TEST_ROMS_SHA256="00945927bee494317663accaeb21d854b6cdfef674813e6c119877a8eeacb1c4"

# SingleStepTests/65816 : suite JSON instruction par instruction (licence MIT),
# épinglée sur un commit précis.
CPU_TESTS_COMMIT="307c63f5673c8c6b861c52f71ddb89212a227480"
CPU_TESTS_BASE_URL="https://raw.githubusercontent.com/SingleStepTests/65816/${CPU_TESTS_COMMIT}/v1"

# Échantillon par défaut : 6 fichiers (~28 Mo) couvrant BRK, LDA #imm et NOP
# en modes émulation (e) et natif (n).
CPU_TESTS_SAMPLE_FILES=(
  "00.e.json:8b142c5ba506d1c0b6390495b8963932dc2b88800dc96ef574e7fdff09d8265a"
  "00.n.json:27e32b58f97d530f0d0e7fa8ea8d16702609daa268704d205b17296ba7f9180d"
  "a9.e.json:9566d8f79608b76552fe51d845c63764f6cb2100f808a3a0edc0b688b6422c76"
  "a9.n.json:fdd8717c43a32879c49212b21c4b4fd3c6735ed49abd3386337f03276061235b"
  "ea.e.json:072f38c03fb9589f99678761c64b28c7653d2badcefe43640ca66997d16e809c"
  "ea.n.json:2998ec6bb37e672dc4ce2d5eaf9b63e26d24ff32f753f6ee99363c7786e8c1f2"
)

CPU_TESTS_MODE="sample"

usage() {
  cat <<'EOF'
Usage : scripts/fetch-test-roms.sh [options]

Options :
  --cpu-tests=sample|none|full   Suite SingleStepTests 65816 à télécharger
                                 (défaut : sample, ~28 Mo ; full : ~2,5 Go)
  -h, --help                     Affiche cette aide

Variables :
  SFCRECOMP_TEST_ROMS   Répertoire de destination (défaut : <repo>/tests/roms)

Contenu :
  - snes-test-roms v20210217 (licence zlib, 30 ROMs de test) : tests/roms/snes-test-roms/
  - SingleStepTests/65816 v1 (licence MIT) : tests/roms/65816-json/
EOF
}

for arg in "$@"; do
  case "$arg" in
    --cpu-tests=*) CPU_TESTS_MODE="${arg#*=}" ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Option inconnue : $arg" >&2; usage >&2; exit 2 ;;
  esac
done

case "$CPU_TESTS_MODE" in
  sample|none|full) ;;
  *) echo "--cpu-tests doit valoir sample, none ou full" >&2; exit 2 ;;
esac

for tool in curl sha256sum unzip; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Outil requis introuvable : $tool" >&2
    exit 1
  fi
done

mkdir -p "$DEST"

fetch_snes_test_roms() {
  local dir="$DEST/snes-test-roms"
  if [ -d "$dir" ] && [ -f "$dir/LICENSE" ]; then
    echo "[ok] snes-test-roms déjà présent : $dir"
    return
  fi
  local zip="$DEST/snes-test-roms-20210217.zip"
  echo "[..] Téléchargement de snes-test-roms v20210217"
  curl -fsSL "$SNES_TEST_ROMS_URL" -o "$zip"
  echo "${SNES_TEST_ROMS_SHA256}  ${zip}" | sha256sum -c --status - || {
    echo "SHA-256 invalide pour $zip" >&2
    rm -f "$zip"
    exit 1
  }
  unzip -q -o "$zip" -d "$DEST"
  rm -f "$zip"
  echo "[ok] snes-test-roms : $dir"
}

fetch_cpu_sample() {
  local dir="$DEST/65816-json"
  mkdir -p "$dir"
  local entry name expected dest
  for entry in "${CPU_TESTS_SAMPLE_FILES[@]}"; do
    name="${entry%%:*}"
    expected="${entry#*:}"
    dest="$dir/$name"
    if [ -f "$dest" ] && echo "${expected}  ${dest}" | sha256sum -c --status -; then
      echo "[ok] 65816-json/$name"
      continue
    fi
    echo "[..] Téléchargement de 65816-json/$name"
    curl -fsSL "${CPU_TESTS_BASE_URL}/${name}" -o "$dest"
    echo "${expected}  ${dest}" | sha256sum -c --status - || {
      echo "SHA-256 invalide pour $dest" >&2
      rm -f "$dest"
      exit 1
    }
  done
}

fetch_cpu_full() {
  local dir="$DEST/65816-json"
  mkdir -p "$dir"
  echo "[..] Téléchargement de la suite 65816 complète (512 fichiers, ~2,5 Go)…"
  local hi lo mode op name dest
  for hi in 0 1 2 3 4 5 6 7 8 9 a b c d e f; do
    for lo in 0 1 2 3 4 5 6 7 8 9 a b c d e f; do
      op="${hi}${lo}"
      for mode in e n; do
        name="${op}.${mode}.json"
        dest="$dir/$name"
        [ -f "$dest" ] && continue
        curl -fsSL "${CPU_TESTS_BASE_URL}/${name}" -o "$dest"
      done
    done
  done
  echo "[ok] 65816-json (suite complète, commit ${CPU_TESTS_COMMIT}) : $dir"
}

fetch_snes_test_roms
case "$CPU_TESTS_MODE" in
  sample) fetch_cpu_sample ;;
  full) fetch_cpu_full ;;
  none) ;;
esac

echo "Terminé. Répertoire : $DEST"

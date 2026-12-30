# Tests et validation

## Pyramide de tests

| Niveau | Contenu | Où ça tourne | ROMs |
|---|---|---|---|
| 1. Unitaire | `cargo test` : parsing, bus, 65816, PPU (tests ciblés) | Partout, CI | Aucune |
| 2. ROMs libres | suites JSON 65816, ROMs de test `snes-test-roms`, homebrew | CI + local | Libres, téléchargées par script |
| 3. ROMs locales | jeux du dossier `SFCRECOMP_ROM_DIR` (défaut : `/home/gamer/ROMs/snes`) | Machine de dev uniquement | Fournies par l'utilisateur, jamais commitées |
| 4. Différentiel | comparaison hashes frames/audio/traces avec **Mesen2** | Local (et CI sur ROMs libres) | Libres ou locales selon le test |

Règles (voir ADR 0005) : aucune ROM commerciale, traduite ou firmware dans le
dépôt ni dans la CI. Les tests de niveau 3 sont ignorés si `SFCRECOMP_ROM_DIR`
est absent ou vide. Les tests qui exigent une ROM précise affichent un message
explicite quand elle manque.

## ROMs de test libres

```sh
./scripts/fetch-test-roms.sh                 # snes-test-roms + échantillon 65816 (~28 Mo)
./scripts/fetch-test-roms.sh --cpu-tests=none
./scripts/fetch-test-roms.sh --cpu-tests=full  # suite 65816 complète (~2,5 Go)
```

Destination : `tests/roms/` (ignoré par git ; surchargeable avec
`SFCRECOMP_TEST_ROMS`).

- **`snes-test-roms` v20210217** (licence zlib, auteur undisbeliever) :
  30 ROMs LoROM 128 Ko de tests matériels (HDMA, brightness, latch, etc.),
  publiées sur
  `https://github.com/undisbeliever/snes-test-roms/releases/tag/v20210217`.
  Archive épinglée :
  `snes-test-roms-20210217.zip`,
  SHA-256 `00945927bee494317663accaeb21d854b6cdfef674813e6c119877a8eeacb1c4`.
- **SingleStepTests/65816 v1** (licence MIT) : tests JSON instruction par
  instruction (état initial/final + cycles bus), commit épinglé
  `307c63f5673c8c6b861c52f71ddb89212a227480`. Format décrit dans le README du
  dépôt ; 20 000 cas par opcode (10 000 natif + 10 000 émulation). Utile dès M1
  pour valider l'interpréteur.
- **240p Test Suite (SNES)** : pas de binaire publié dans les releases ; à
  compiler depuis `ArtemioUrbina/240pTestSuite` (dossier `240psuite/SNES`)
  quand on en aura besoin (M2). Non intégré au script pour l'instant.

### Valider le CPU 65816 (M1)

```sh
./scripts/fetch-test-roms.sh --cpu-tests=full   # 512 fichiers JSON (~2,6 Go)
SFCRECOMP_RUN_CPU_TESTS=1 cargo test -p sfcrecomp-core --release \
  --test single_step_65816 -- --nocapture
# Filtre sur un opcode/mode :
SFCRECOMP_RUN_CPU_TESTS=1 SFCRECOMP_CPU_TESTS_FILTER=69.e \
  cargo test -p sfcrecomp-core --release --test single_step_65816 -- --nocapture
```

Le test compare exactement l'état final (PC, S, P, A, X, Y, DBR, D, PBR, E),
la mémoire modifiée, et la trace complète des cycles (adresse, donnée, signaux
`dpvremxl` : VDA/VPA/VPB/RWB/E/M/X/MLB). Résultat au 2026-12-30 : **512
fichiers, 5 080 400 cas, 0 échec** (16–17 s en release). Sans la variable
`SFCRECOMP_RUN_CPU_TESTS=1` (ou sans les JSON), le test est ignoré : la CI
standard reste rapide et sans ROM.

### Exécuter une ROM en headless (M1)

```sh
cargo run --release -p sfcrecomp-cli -- run --headless --frames 2 \
  tests/roms/snes-test-roms/inidisp_brightness_delay.sfc
```

Affiche les métadonnées de cartouche (titre, mapping, région, SRAM, checksum)
puis exécute la ROM pendant N frames simulées (timing VBlank/NMI stub, aucun
rendu) et affiche cycles CPU/master, PC et état du CPU. Le frontend SDL3 et le
vrai PPU arrivent en M2 ; `run` sans `--headless` renvoie une erreur explicite.

## ROMs locales et No-Intro

- Dossier par défaut : `/home/gamer/ROMs/snes/` (16 ROMs, majoritairement des
  traductions FR) ; surchargeable via `SFCRECOMP_ROM_DIR`.
- **Aucune ROM No-Intro n'est nécessaire pour M0–M4.** Les traductions sont
  des romhacks (ROMs patchées/étendues, checksums parfois invalides) : c'est un
  bon corpus de robustesse. Pour la comparaison différentielle, la même ROM
  (octets identiques) est donnée à Mesen2 et à sfcrecomp, donc les hashes
  doivent coïncider indépendamment du checksum interne.
- Les ROMs No-Intro (dumps propres, identifiés par DAT) serviront en **M5**
  (base de cartouches, identification SHA-256/CRC32, matrice de compatibilité)
  et en **M6** pour cibler les jeux à coprocesseur (SuperFX, SA-1, CX4, DSP-1,
  S-DD1, SPC7110…). Une liste précise de titres/checksums sera fournie à ce
  moment-là.

## Harnais Mesen2 (oracle de référence)

Version de référence : **MesenCE 2.2.1** (dépôt `nesdev-org/MesenCE`, release
`2.2.1`, build `Mesen_2.2.1_Linux_x64.zip`, SHA-256
`c88ff4d251b407515c43d3332d641927655cd69fb538996b6a21da4509dbb58f`).

Installation locale utilisée sur cette machine (hors dépôt) :
`~/Applications/Mesen2/Mesen`. Surchargeable par `MESEN_BIN`.

**Prérequis important** : le mode testrunner exige un fichier de configuration
existant, sinon Mesen ouvre l'assistant graphique et bloque en headless.

```sh
mkdir -p ~/.config/MesenCE
printf '{}\n' > ~/.config/MesenCE/settings.json
```

Lancement headless (mode console, sans vidéo/audio/input, sortie sur stdout) :

```sh
~/Applications/Mesen2/Mesen --testrunner --novideo --noaudio --noinput \
  --enablestdout --timeout=60 <rom.sfc> <script.lua>
```

Notes issues de l'essai M0 :

- `--timeout` est le temps maximal d'exécution en secondes ; en cas de
  dépassement ou d'erreur de script, le code de sortie est `-1` (255).
- Les scripts Lua n'ont **pas** accès à `os` ni `io` (sandbox) ; la sortie se
  fait par `print()` avec `--enablestdout`.
- API utile : `emu.addEventCallback(fn, emu.eventType.endFrame)`,
  `emu.getScreenSize()` (0 argument), `emu.getScreenBuffer()` (tableau de
  pixels `0xRRGGBB`, allocation), `emu.getCpuCycleCount()`,
  `emu.getMasterClock()`, `emu.stop()`.
- `emu.stop()` n'arrête pas instantanément le callback : le script ignore les
  frames au-delà de la limite.

### Harnais fourni

```sh
tools/run-mesen-harness.sh <rom> [frames=60] [timeout=60]
```

Il injecte `frames` dans `tools/mesen/hash_frames.lua`, lance Mesen2 et
imprime :

```
HASH <frame> <16 chiffres hexadécimaux>
...
DONE frames=<n> cycles=<c> master=<m>
```

**Définition canonique du hash de frame** (à reproduire à l'identique côté
sfcrecomp) : FNV-1a 64 bits (offset `0xcbf29ce484222325`, prime
`0x100000001b3`) sur la séquence d'octets :

1. ASCII `SFCF` ;
2. `width` en u32 little-endian ;
3. `height` en u32 little-endian ;
4. pour chaque pixel en ordre ligne par ligne : octet R, octet G, octet B
   (les 3 octets de poids fort de la valeur `0x00RRGGBB`).

Le hash inclut les dimensions : une différence de résolution/overscan est donc
détectée explicitement. Mesen2 avec ses réglages par défaut produit ici des
frames `256×239` (overscan actif) ; les réglages d'overscan et de filtre vidéo
devront être figés dans `settings.json` du harnais (M2) pour correspondre
exactement au framebuffer de sfcrecomp.

Limites connues à M0 : le hash audio n'est pas encore couvert (prévu M3, PCM
32 kHz natif), ni les traces CPU (M1). Le harnais M0 est un banc d'essai pour
la sortie vidéo.

## Critères de validation par jalon

- **M1** ✅ : les 512 fichiers SingleStepTests 65816 passent (5 080 400 cas,
  état + mémoire + cycles exacts) ; chargeur LoROM/HiROM + header 512 octets,
  bus/WRAM/SRAM/mul-div/WMDATA, stub VBlank/NMI, CLI `run --headless`.
- **M2** : hashes de frames identiques à Mesen2 sur 240p Test Suite et ROMs
  snes-test-roms (aux réglages vidéo figés près), puis sur les jeux locaux.
- **M3** : hashes audio + vidéo identiques sur le corpus local ; checklist
  boot/titre/en jeu/son/sauvegarde.
- **M4** : pour chaque ROM testée, chemin interpréteur = chemin recompilé
  (hashes frames/audio identiques) ; tests UBSan sur ROMs libres.

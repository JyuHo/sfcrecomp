# sfcrecomp

Recompilateur expérimental SNES (65816 → C11 portable) avec cœur matériel en Rust
(PPU, bus, APU) et frontend SDL3. Cible : Linux et Windows.

## Principes

- **Exactitude d'abord, performance ensuite** : chaque étape est validée face à un
  émulateur de référence (Mesen2).
- **Interpréteur d'abord** : l'interpréteur 65816/SPC700 sert d'oracle, de filet de
  sécurité pour la recompilation (code en RAM, sauts indirects) et de chemin de repli.
- **Une seule source de vérité pour l'état** : CPU, PPU, APU et mémoires vivent dans
  des structs sérialisables (save states, déterminisme, tests).
- **Frontière C/Rust aux accès bus** : le C généré ne contient que le CPU et appelle
  le runtime Rust via une API C stable ; aucun appel FFI par dot.
- **Aucune ROM ni code généré dans le dépôt** : la CI n'utilise que des ROMs
  homebrew/tests libres.

## Statut

**M0, M1 et M2 essentiellement livrés (2026-12-31)** — jalon actif : **M3**
(audio S-DSP, entrées complètes, sauvegardes). M2 apporte le PPU Rust
dot-level (modes 0–7, sprites, fenêtres, color math, mosaic, brightness),
DMA/HDMA, timers/IRQ H/V, NMI/VBlank, SPC700 + protocole IPL sans ROM
propriétaire, et le frontend SDL3. Validé au pixel près contre Mesen2 sur
F-Zero (160 frames) et 8 jeux locaux (120 frames). Limites M2 documentées :
hi-res 512 px, entrelacement et timing sub-dot HDMAEN/IRQ H/V.

M3 en cours : S-DSP complet (BRR, ADSR/GAIN, interpolation gaussienne,
modulation de pitch, bruit, écho/FIR, mixage stéréo 32 040 Hz) **identique
échantillon par échantillon à MesenCE sur les 16 ROMs locales** (300 frames)
et 17 ROMs synthétiques ; vidéo 300/300 sur 15/16 ROMs locales (FF4 : frame 1
transitoire connue) ; SRAM `.srm` persistante (`SFCRECOMP_NO_SRAM=1` pour
désactiver) ; horloge master NTSC 21 477 270 Hz / SPC 1 025 280 Hz, timers,
ports et auto-joypad/lecture série alignés ; ExHiROM/ExLoROM supportés ;
interpréteur SPC700 validé sur SingleStepTests/spc700 (**256 000 cas,
0 échec**) ; sortie audio SDL3 en 32 040 Hz rééchantillonnée vers 48 kHz ;
ludothèque GoodSNES vérifiée (1 859/1 861 archives OK en smoke test, 2
fichiers non-jeux <32 Ko rejetés proprement). Voir
[docs/ROADMAP.md](docs/ROADMAP.md) et [docs/TESTING.md](docs/TESTING.md).

## Structure

```
crates/sfcrecomp-core/   Cœur matériel Rust (cartouche, bus, 65816, PPU, APU/SPC700+S-DSP, DMA/HDMA)
crates/sfcrecomp-frontend/ Frontend SDL3 chargé dynamiquement (vidéo, audio, clavier/manettes, frame pacing)
crates/sfcrecomp-cli/    Binaire `sfcrecomp` (clap) : run / recompile / test
docs/ROADMAP.md          Jalons M0–M6, critères de sortie, risques
docs/TESTING.md          Stratégie de tests, ROMs libres, harnais Mesen2
docs/adr/                Décisions d'architecture (ADR 0001–0005)
scripts/fetch-test-roms.sh   Télécharge les ROMs de test libres (tests/roms/, ignoré)
tools/run-mesen-harness.sh   Harnais de hashes de frames via Mesen2 headless
```

## Démarrage

```sh
cargo test --workspace          # tests unitaires (aucune ROM requise)

# Interpréteur 65816 validé sur SingleStepTests (512 fichiers, ~2,6 Go)
./scripts/fetch-test-roms.sh --cpu-tests=full
SFCRECOMP_RUN_CPU_TESTS=1 cargo test -p sfcrecomp-core --release \
  --test single_step_65816 -- --nocapture

# ROMs de test libres (snes-test-roms) + harnais Mesen2
./scripts/fetch-test-roms.sh
./tools/run-mesen-harness.sh tests/roms/snes-test-roms/hdma-2100-glitch.sfc 120

# Exécution fenêtrée SDL3 (libSDL3.so.0 / SDL3.dll requis à l'exécution)
cargo run --release -p sfcrecomp-cli -- run rom.sfc

# Exécution headless + hashes de frames / dump RGB24 / dump audio WAV 32 040 Hz
cargo run --release -p sfcrecomp-cli -- run --headless --frames 120 \
  --hash-frames --dump-frame frame.rgb --dump-audio audio.wav rom.sfc
```

L'audio est actif par défaut en mode fenêtré (flux SDL3 S16 stéréo, S-DSP
fourni à 32 040 Hz puis rééchantillonné par SDL vers le périphérique de sortie).
`SFCRECOMP_NO_AUDIO=1` désactive la sortie audio. Les sauvegardes batterie
sont écrites en `.srm` à côté de la ROM (désactivables avec
`SFCRECOMP_NO_SRAM=1`).

Contrôles clavier (AZERTY et QWERTY, les deux positions physiques de Z et A
sont prises en charge) : flèches (D-pad), Z/X (B/A), A/S (Y/X), C/Espace
(L/R), Entrée (Start), Retour arrière (Select), Échap (quitter).

Manette SDL Gamepad (DualShock 4, etc.) : Croix = B, Rond = A, Carré = Y,
Triangle = X, croix directionnelle = D-pad, L1/R1 ou L2/R2 = L/R, Share/Back =
Select, Options/Start = Start. Branchement à chaud géré ; pour diagnostiquer
les entrées : `SFCRECOMP_INPUT_DEBUG=1 ./target/release/sfcrecomp run rom.sfc`.

Le harnais Mesen2 passe automatiquement `--snes.DisableFrameSkipping=true` et
`--snes.RamPowerOnState=AllZeros` : sans ces options, Mesen2 saute des rendus
en avance rapide et les hashes ne sont plus fiables (détails dans
[docs/TESTING.md](docs/TESTING.md)).

Le harnais Mesen2 exige MesenCE 2.2.1 (binaire local `~/Applications/Mesen2/Mesen`,
surchargeable par `MESEN_BIN`) et un fichier `~/.config/MesenCE/settings.json`
existant — détails dans [docs/TESTING.md](docs/TESTING.md).

## Documentation

- [Roadmap](docs/ROADMAP.md)
- [Tests et validation](docs/TESTING.md)
- ADR : [frontière Rust/C](docs/adr/0001-frontiere-rust-c-et-abi.md),
  [temps et synchro](docs/adr/0002-modele-temporel-et-synchronisation.md),
  [état et save states](docs/adr/0003-etat-et-save-states.md),
  [génération de C](docs/adr/0004-generation-de-c.md),
  [licence et zéro ROM](docs/adr/0005-licence-et-regle-zero-rom.md)

## Licence

MIT — voir [LICENSE](LICENSE).

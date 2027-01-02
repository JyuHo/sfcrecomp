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

**M0–M5 livrés (2027-01-01)** (M4 = recompilateur hybride 65816 → C11 avec
repli interpréteur ; M5 = widescreen/BSO, pipeline BPS/IPS + DAT, overrides,
save states v4, UI bibliothèque, replays, cheats, viewers debug, désassembleur,
packaging Linux/Windows) — **M6 ouvert** avec la famille DSP (DSP-1 sans firmware).
M2
apporte le PPU Rust dot-level (modes 0–7,
sprites, fenêtres, color math, mosaic, brightness), DMA/HDMA, timers/IRQ H/V,
NMI/VBlank, SPC700 + protocole IPL sans ROM propriétaire, et le frontend
SDL3. M3 complète l'APU, l'audio, les entrées et les sauvegardes :

- S-DSP complet (BRR, ADSR/GAIN, interpolation gaussienne, modulation de
  pitch, bruit, écho/FIR, mixage stéréo 32 040 Hz) **identique échantillon
  par échantillon à MesenCE sur les 16 ROMs locales (1 200 frames)** et
  17/17 ROMs synthétiques ; vidéo **1 200/1 200 frames identiques sur 15/16
  ROMs locales** (*Final Fantasy IV* : seule la frame 1 transitoire d'init
  PPU diffère) ;
- SRAM `.srm` persistante (`SFCRECOMP_NO_SRAM=1` pour désactiver), `.srm`
  réels identiques à MesenCE (*F-Zero*, *Final Fantasy IV*, *Tales of
  Phantasia*, *Ys III*, *Ys IV*) ; horloge master NTSC 21 477 270 Hz / PAL
  21 281 370 Hz, SPC 1 025 280 Hz, timers et ports alignés au cycle (y compris
  le comportement `IdleOrRead` Mesen sur NMI/IRQ en attente) ;
- entrées complètes : auto-joypad, lecture série, souris SNES, multitap et
  SuperScope côté cœur et frontend SDL (`--port1/--port2
  standard|mouse|multitap|superscope|none`, jusqu'à 8 manettes) ; sortie audio
  SDL3 32 040 Hz rééchantillonnée vers 48 kHz avec file sans perte et
  régulation douce du ratio ;
- ExHiROM/ExLoROM et mappings SRAM alignés Mesen ; interpréteur SPC700
  validé sur SingleStepTests/spc700 (**256 000 cas, 0 échec**) et 65816
  (**512 fichiers, 5 080 400 cas, 0 échec**) ; *snes-test-roms* **29/29** ;
  ludothèque GoodSNES vérifiée (1 859/1 861 archives OK en smoke test,
  2 fichiers non-jeux <32 Ko rejetés proprement) ;
- DSP-1 complet sans firmware (*Super Mario Kart*, *Pilotwings*…) — voir
  [docs/DSP1.md](docs/DSP1.md) ; émulation du µPD77C25 pour DSP-1/2/3/4 avec un
  firmware fourni par l'utilisateur — voir
  [docs/DSP-FIRMWARE.md](docs/DSP-FIRMWARE.md) ;
- SA-1 (*Super Mario RPG*, *Kirby Super Star*…), sans firmware — voir
  [docs/SA1.md](docs/SA1.md) ;
- outil `tools/compare-audio.py` pour comparer deux WAV PCM16 échantillon par
  échantillon. Voir [docs/ROADMAP.md](docs/ROADMAP.md) et
  [docs/TESTING.md](docs/TESTING.md).

Interface graphique (option A, UI maison SDL3 en Rust) :
- fenêtre **Bibliothèque & inspecteur C11** : recherche, filtres
  région/favoris, tri, grille virtualisée avec illustrations cartouche
  procédurales, badges `C11`/`BSO 16:9`, fiche détaillée (mapping, checksum,
  taille, CRC32, DAT local optionnel via `SFCRECOMP_DAT`, BSO widescreen,
  patch, statut AOT), boutons `Jouer (Entrée)` et `Recompiler (C11)` ;
  `Jouer` utilise automatiquement le backend C11 si un projet compilé existe
  pour la ROM (repli interpréteur sinon), sélection manuelle du projet C11
  (`P`) ; codes de triche Game Genie / Pro Action Replay (`--cheat`,
  `--cheat-file`, `<rom>.cheats`, voir [docs/CHEATS.md](docs/CHEATS.md)) ; éditeur `.bso` par jeu (`E` ou clic sur `BSO Widescreen`), clés
  `o`/`p`/ratio appliquées à l'affichage (recadrage 216/224 lignes, PAR 8:7,
  bandes centrées hors 16:9) ; replays déterministes (`F10`/`F12` en GUI,
  `--replay-save`/`--replay-load` en headless, voir
  [docs/REPLAY.md](docs/REPLAY.md)) ;
- **overlay F1 en jeu** translucide à 5 onglets (Vidéo, Entrées, Audio,
  Recompilateur, Raccourcis) : résolution/filtre/aspect, mode sprites BSO,
  ports manette/souris/multitap/SuperScope, audio, télémétrie IPS ;
- **viewers debug en jeu (F6)** : VRAM (tuiles 2/4/8bpp et Mode 7), OAM
  (128 sprites + aperçu), CGRAM (256 couleurs), en lecture seule ;
- **replays déterministes** : enregistrement/lecture en jeu (`F10`/`F12`,
  état initial inclus) et en headless (`--replay-save`/`--replay-load`) ;
- **pipeline de recompilation AOT** : modale de suivi avec progression réelle
  par étape/fichier, télémétrie, logs, annulation coopérative, exécution en
  arrière-plan avec file d'attente (`R` sur une autre ROM, badge `AOT` dans
  l'en-tête) et journal `recompile.log` consultable (`J`/Statut AOT) ;
- **backend graphique OpenGL 3.3 core** chargé dynamiquement via `SDL_GL_*`
  (repli automatique `SDL_Renderer` si indisponible, forcé par
  `SFCRECOMP_BACKEND=sdl`) et **shaders multi-passes RetroArch `.glslp`**
  (LUT PNG via `libSDL3_image`, alias, `PassPrevN`, `#pragma parameter`,
  FBO sRGB, ex. crt-royal externe) via `run --shader`, `SFCRECOMP_SHADER`,
  `shader=` dans `settings.conf` ou l'overlay F1 (Vidéo → `Shader GLSL`,
  presets sous `<config>/shaders/`) ;
- contrôles clavier, souris et manette ; captures de contrôle
  `SFCRECOMP_UI_SCREENSHOT` ; voir [docs/UI.md](docs/UI.md).

M4 (recompilation hybride) :
- `sfcrecomp recompile rom.sfc -o build/` analyse le CFG 65816 (reset/NMI/IRQ,
  appels directs, tables de saut encadrées, pile PHP/PLP), génère des blocs C11
  par banque + manifeste (FNV-1a de la ROM, ABI v3) et compile une bibliothèque
  dynamique (`libsfc_game.so`/`.dylib`/`sfc_game.dll`) via `cc`/`clang`/MSVC
  (`SFCRECOMP_CC`, `SFCRECOMP_JOBS` max 4 par défaut) ;
- `sfcrecomp run --recompiled build/ rom.sfc` exécute les blocs compilés et
  délègue à l'interpréteur tout PC/mode non couvert (code WRAM, sauts indirects
  inconnus, opcodes non compilés) ; manifeste/ROM incompatibles rejetés ;
- dispatch C par table de hachage, callbacks runtime allégés (drapeaux NMI/IRQ
  lus par pointeur, flag I écrit aux changements), blocs regroupés par 512 ;
- validation interpréteur = recompilé sur **16/16 ROMs locales** : *Chrono
  Trigger* 1200/1200 frames, *F-Zero* 600/600, 14 autres titres 300/300
  (hashes strictement identiques) ; audio WAV 32 040 Hz identique (MD5) ;
  passe UBSan du C généré (ROM synthétique + *F-Zero* 120 frames : 0 UB) ;
  test CI Linux/Windows (MSVC) sur ROM LoROM synthétique (recompile → run,
  hashes identiques, mauvaise ROM/manifeste absent rejetés) ; smoke GUI SDL
  `dummy` avec `--recompiled` OK ; gain mesuré selon ROM/fallback : ~12 %
  (*Aladdin*), ~8 % (*Bahamut Lagoon*), ~3,5–5,7 % (*F-Zero*), ~0–3 % sur
  les RPG (bus/PPU/APU partagés ; repli WRAM ~8 % des instructions sur
  *Chrono Trigger*).

## Structure

```
crates/sfcrecomp-core/   Cœur matériel Rust (cartouche, bus, 65816, PPU, APU/SPC700+S-DSP, DMA/HDMA)
crates/sfcrecomp-frontend/ Frontend SDL3 chargé dynamiquement (vidéo, audio, clavier/manettes, frame pacing)
crates/sfcrecomp-cli/    Binaire `sfcrecomp` (clap) : run / recompile / test
crates/sfcrecomp-recomp/ Recompilateur AOT 65816 → C11 (analyse CFG, génération, compilation, runtime ABI)
docs/ROADMAP.md          Jalons M0–M7, critères de sortie, risques
docs/TESTING.md          Stratégie de tests, ROMs libres, harnais Mesen2
docs/UI.md               Interface graphique option A (bibliothèque SDL3, UI-1)
docs/RECOMPILATION-OPTIONS.md  Conception : 16:9 actif, mods, variantes, export assembleur
docs/OVERRIDES.md        Framework d'overrides/hooks par profil sur le C généré (M5-C2)
docs/OUTILS-AUTEUR.md    Symboles WLA-DX, trace PPU par frame, captures/diffs (M5-C1)
docs/SAVE-STATES.md      Save states déterministes (format, CLI, frontend, rewind)
docs/DISASM.md           Désassembleur 65816 et breakpoints headless
docs/REPLAY.md           Replays déterministes (.replay, CLI, GUI F10/F12)
docs/CHEATS.md           Codes de triche Game Genie / Pro Action Replay
docs/PACKAGING.md        Paquets Linux/Windows et workflow de release
docs/PERFORMANCE.md      Banc d'essai headless (sfcrecomp bench) et métriques
docs/adr/                Décisions d'architecture (ADR 0001–0005)
scripts/fetch-test-roms.sh   Télécharge les ROMs de test libres (tests/roms/, ignoré)
scripts/package-release.sh   Paquet release Linux (binaire + docs + sha256)
scripts/package-release.ps1  Paquet release Windows (zip + sha256)
tools/run-mesen-harness.sh   Harnais de hashes de frames via Mesen2 headless
tools/compare-audio.py       Comparaison PCM16 échantillon par échantillon
tools/frame-diff.py          Diff RGB24 de captures frame par frame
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

# Interface graphique : bibliothèque, réglages et lancement de jeux (UI-1)
cargo run --release -p sfcrecomp-cli -- library /home/gamer/ROMs/snes_goodsnes

# Exécution fenêtrée SDL3 directe (libSDL3.so.0 / SDL3.dll requis à l'exécution)
cargo run --release -p sfcrecomp-cli -- run rom.sfc

# Rendu avec un preset de shader RetroArch multi-passes (ex. crt-royal externe)
cargo run --release -p sfcrecomp-cli -- run --shader /chemin/crt-royale.glslp rom.sfc
# Codes de triche Game Genie / Pro Action Replay (voir docs/CHEATS.md)
./target/release/sfcrecomp run --headless --frames 120 --hash-frames \
  --cheat par:7E001063 rom.sfc

# Banc d'essai headless (fps, ms/frame, ratio temps réel)
./target/release/sfcrecomp bench --frames 300 rom.sfc
./target/release/sfcrecomp bench --recompiled build --frames 600 --json rom.sfc

# Paquet de release local (Linux ; Windows : scripts/package-release.ps1)
./scripts/package-release.sh    # dist/sfcrecomp-0.1.0-linux-x86_64.tar.gz + .sha256

# Repli SDL_Renderer (sans OpenGL) : SFCRECOMP_BACKEND=sdl

# Exécution headless + hashes de frames / dump RGB24 / dump audio WAV 32 040 Hz
cargo run --release -p sfcrecomp-cli -- run --headless --frames 120 \
  --hash-frames --dump-frame frame.rgb --dump-audio audio.wav rom.sfc

# Script d'entrées headless (même format que scan-camera)
cargo run --release -p sfcrecomp-cli -- run --headless --frames 120 \
  --input "none:60 right:60" --hash-frames rom.sfc

# Périphériques de port (standard | mouse | multitap | superscope | none)
cargo run --release -p sfcrecomp-cli -- run --port1 mouse --port2 superscope rom.sfc

# Recompilation hybride M4 puis exécution via le backend recompilé
cargo run --release -p sfcrecomp-cli -- recompile rom.sfc -o build/game
cargo run --release -p sfcrecomp-cli -- run --recompiled build/game rom.sfc

# Outils d'auteur : symboles WLA-DX, trace PPU JSONL, captures RGB24 par frame
cargo run --release -p sfcrecomp-cli -- recompile --sym jeu.sym rom.sfc -o build/game
cargo run --release -p sfcrecomp-cli -- run --headless --frames 120 \
  --trace-ppu trace.jsonl --dump-frames captures/a rom.sfc
# Recherche de variables caméra (scroll BG1, script d'entrées, symboles WRAM)
cargo run --release -p sfcrecomp-cli -- scan-camera --frames 300 \
  --input "none:60 right:120" --sym jeu.sym --top 10 rom.sfc

# Overrides/hooks par profil JSON (ou découvert : <rom>.overrides.json)
cargo run --release -p sfcrecomp-cli -- recompile --overrides profil.json rom.sfc -o build/game
# Coupure runtime d'une fonctionnalité / marge (0 = 4:3 strict bit-identique)
SFCRECOMP_WS_SPAWN=0 SFCRECOMP_WS_MARGIN=48 \
  cargo run --release -p sfcrecomp-cli -- run --recompiled build/game rom.sfc

# Save states déterministes (headless) : sauvegarde puis reprise
cargo run --release -p sfcrecomp-cli -- run --headless --frames 120 \
  --save-state avant_boss.state rom.sfc
cargo run --release -p sfcrecomp-cli -- run --headless --frames 60 \
  --load-state avant_boss.state --hash-frames rom.sfc
# En jeu (fenêtré) : F5/F9 sauver/charger (slots 1-5), F4 rembobiner, F7 frame, F8 pause

# Patch IPS/BPS appliqué en mémoire (ou découvert : <rom>.bps / <rom>.ips)
cargo run --release -p sfcrecomp-cli -- run --patch game.bps rom.sfc
cargo run --release -p sfcrecomp-cli -- recompile --patch game.bps rom.sfc -o build/game
# Empreintes CRC32/SHA-1/SHA-256 et correspondance DAT No-Intro/Redump local
cargo run --release -p sfcrecomp-cli -- identify --dat db.dat rom.sfc
```

Le pipeline patch/hash M5-B applique IPS/BPS avant `run`/`recompile` (header
copier retiré, CRC32 source/cible/patch vérifiés, tailles bornées), découvre
automatiquement `<rom>.bps`/`<rom>.ips` (`--no-patch` pour ignorer) et identifie
les ROMs via un DAT local sans embarquer de hashs commerciaux.

L'audio est actif par défaut en mode fenêtré (flux SDL3 S16 stéréo, S-DSP
fourni à 32 040 Hz puis rééchantillonné par SDL vers le périphérique de sortie)
avec file d'attente sans perte et régulation douce du ratio de fréquence pour
absorber les dérives A/V. `SFCRECOMP_NO_AUDIO=1` désactive la sortie audio. Les
sauvegardes batterie sont écrites en `.srm` à côté de la ROM (désactivables
avec `SFCRECOMP_NO_SRAM=1`).

Périphériques (`--port1`/`--port2`) : `standard` = clavier + manette 1 (port 1)
ou manette 2 (port 2) ; `mouse` = souris SDL (mouvement relatif, clic
gauche/droit) ; `superscope` = position souris mappée sur le framebuffer, clic
gauche = Fire, droit = Cursor, milieu = Turbo, touche P = Pause ; `multitap` =
4 manettes SDL par port (manettes 1–4 sur le port 1, 5–8 sur le port 2, clavier
fusionné dans le sous-port 0 du port 1) ; `none` = port vide.

Réglages vidéo (overlay intégré, sans dépendance externe) :

- `F1` : ouvrir/fermer le menu **RÉGLAGES** (flèches haut/bas pour choisir,
  gauche/droite pour régler) :
  - **résolution interne 16:9** : `720P` (1280×720), `1080P` (1920×1080),
    `1440P` (2560×1440) ou `4K UHD` (3840×2160) — **4K UHD par défaut** ;
  - **filtre** : `NEAREST`, `LINEAIRE`, `SCANLINES` ;
  - **aspect** : `16:9 ACTIF` (défaut), `4:3` ou `NATIF` ;
    en `16:9 ACTIF`, le PPU étend le rendu selon la marge dynamique du profil
    (`W`, 0..=128 colonnes par côté) : **352×224** par défaut (48 colonnes,
    704×448 en hi-res), jusqu'à **512×224** (1024×448 hi-res, 1024×478 avec
    overscan). Par défaut (réglage bsnes-hd « Mode 7 »), seules les **scènes
    Mode 7** sont étendues ; les autres modes BG gardent le PPU natif et les
    marges affichent le fond/backdrop. Les **sprites** suivent le mode `s` du
    `.bso` (M5-A3) : `safe` (défaut) laisse un sprite à cheval sur la zone
    native déborder dans les marges, `unsafe` rend aussi les sprites
    entièrement en marge, `clip` les coupe aux bords natifs 256 px ; en mode
    « Mode 7 », une scène non-Mode 7 clippe toujours les sprites ; OAM X
    9 bits étendu (0–383 positifs, 384–511 → −128…−1), limite 32
    sprites/scanline inchangée. Les **fenêtres** (BG, OBJ, couleur) suivent
    `i`/`I`/`S` sur les pixels des marges (M5-A5) : le centre garde ses
    fenêtres natives, les marges évaluent les fenêtres ignorées au
    `fallback_x` ou au pixel natif le plus proche, et `S2` étire les bornes
    `f(x)=2x−128`. Le marqueur `m` (M5-A2) dessine lignes pointillées ou
    assombrit les marges ;
  - **taille de fenêtre 16:9** : 1280×720, 1920×1080, 2560×1440 ou
    3840×2160 ;
  - **plein écran** et **affichage des IPS** ;
- **fichier `.bso` par ROM** (format bsnes-hd, M5-A1/A2/A3/A4/A5) : un
  fichier `<rom>.bso` placé à côté de la ROM est découvert automatiquement
  (ou imposé par `--bso <fichier>`, y compris en headless) et chargé dans
  `WidescreenConfig` ; guide illustré clé par clé :
  [REGLAGES-BSO.md](docs/REGLAGES-BSO.md). Toutes les clés sont consommées par le PPU :
  - `w` : `0` aucune (4:3 forcé), `2` Mode 7 (défaut), `1` toutes scènes —
    en `w1`, les couches BG 0–6 sont étendues selon `bg[]` et les sprites
    selon `s` ;
  - `W` : `≤ 200` colonnes par côté (multiple de 8, ex. 48/64/96/128, borné
    à 128), `> 200` ratio décimal (`1609` = 16:9, `201` = 2:1, `2109` =
    21:9) converti en marge par la formule bsnes-hd (hauteur 216 ou 224
    selon `o`, PAR 8:7 selon `p`) ; `W = 0` ou marge nulle → rendu natif ;
  - `s` : `0` safe, `1` unsafe, `2` clip (sprites, cf. ci-dessus) ;
  - `b/B/c/C` (BG1–4, modes 0–6 uniquement, `bg[]` ignoré en Mode 7 qui
    reste toujours étendu) : `0` off, `1` on, `2` auto H+V, `3` auto H,
    `10` crop, `11` cropAuto, `20` disable (couche masquée), `1000+N` =
    étendu pour y ≥ N, `2000+N` = étendu pour y < N ; règles bsnes-hd
    (`auto` : tuiles 8×8 et scroll nul ; `crop` : 8 px extrêmes masqués ;
    `cropAuto` : idem + pixels noirs des zones de crop et suite amorcée à
    gauche) ;
  - `i`/`I`/`S` (fenêtres, pixels des marges uniquement) : `i` =
    `0` aucune, `1` outside (défaut), `2` outside&always, `3` toutes ;
    `I` = x de repli 0–255 (`> 255` → 128) ; `S2` = coordonnées étirées
    `f(x)=2x−128` ;
  - `m` : marqueur de marges `0` off, `1..10` lignes pointillées, `11..20`
    assombrissement (alpha 1..10), jamais en 4:3 ni en Mode 7 hors scène
    Mode 7 ;
  - `p`/`o` : PAR et overscan — valeurs **exposées** dans
    `WidescreenConfig` (et utilisées pour résoudre `W > 200`) ; leur effet
    d'affichage sera branché avec l'overlay (UI-2), le PPU ne change pas le
    rendu 4:3.
  Codes exacts vérifiés sur le source bsnes-hd : voir
  `crates/sfcrecomp-core/src/widescreen.rs` et
  `docs/RECHERCHE-WIDESCREEN-16-9.md` (§3.1) ;
- **validation widescreen (M5-A6)** : 11 hashes de référence synthétiques
  couche par couche (BG, OBJ safe/unsafe, fenêtres/color math/S2, marqueurs,
  Mode 7) figés dans les tests unitaires (`ppu.rs`), 4:3 bit-identique même
  sous configuration hostile, budget de perf informatif (wide 48 ≈ 1,4×,
  wide 128 ≈ 1,9× le natif en debug, garde-fou lâche sans seuil CI serré) ;
  la comparaison avec bsnes-hd et les hashes sur ROMs locales restent hors
  dépôt (voir `docs/TESTING.md`) ;
- le bord d'écran est un canvas **16:9 progressif** ; si la fenêtre ou le
  moniteur n'est pas 16:9 (16:10, 4:3, plein écran), le canvas est centré avec
  des bandes noires en haut et en bas (ou sur les côtés en ultra-large) ;
- `F11` : basculer fenêtré / plein écran ;
- `F2` : afficher/masquer le compteur IPS ; `F3` : filtre suivant ;
- **shaders** : le backend OpenGL 3.3 core (par défaut) accepte les presets
  RetroArch `.glslp` multi-passes (LUT PNG, alias, `PassPrevN`, paramètres
  `#pragma`), chargés par `run --shader <fichier>`, la variable
  `SFCRECOMP_SHADER`, la clé `shader=` de `settings.conf` ou l'overlay F1
  (Vidéo → `Shader GLSL`, presets `.glslp` découverts sous
  `<config>/shaders/`). Les shaders tiers (ex. crt-royal GPL) ne sont pas
  embarqués ; en cas d'OpenGL indisponible ou avec `SFCRECOMP_BACKEND=sdl`, le
  rendu retombe sur `SDL_Renderer` sans shader. Limites et format détaillés
  dans [docs/UI.md](docs/UI.md) ;
- les réglages sont conservés dans `~/.config/sfcrecomp/settings.conf`
  (ou `$XDG_CONFIG_HOME/sfcrecomp/settings.conf`, surchargeable via
  `SFCRECOMP_CONFIG`). La fenêtre est redimensionnable avec conservation du
  ratio 16:9 et letterboxing automatique.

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
- [Recherche 16:9 / patchs ASM](docs/RECHERCHE-WIDESCREEN-16-9.md)
- [Patterns widescreen P1–P16 et profil pilote F-Zero](docs/PATTERNS-WIDESCREEN.md)
- [Réglages BSO illustrés (chaque clé, exemples désactivé/activé)](docs/REGLAGES-BSO.md)
- ADR : [frontière Rust/C](docs/adr/0001-frontiere-rust-c-et-abi.md),
  [temps et synchro](docs/adr/0002-modele-temporel-et-synchronisation.md),
  [état et save states](docs/adr/0003-etat-et-save-states.md),
  [génération de C](docs/adr/0004-generation-de-c.md),
  [licence et zéro ROM](docs/adr/0005-licence-et-regle-zero-rom.md)

## Licence

MIT — voir [LICENSE](LICENSE).

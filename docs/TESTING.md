# Tests et validation

## Pyramide de tests

| Niveau | Contenu | Où ça tourne | ROMs |
|---|---|---|---|
| 1. Unitaire | `cargo test` : parsing, bus, 65816, PPU (mode 7, mosaic, priorité OAM), DMA/HDMA, APU/IPL/timers, S-DSP, SRAM, CLI | Partout, CI | Aucune |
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
`dpvremxl` : VDA/VPA/VPB/RWB/E/M/X/MLB). Résultat au 2026-12-31 : **512 fichiers, 5 080 400 cas, 0 échec** (~57 s en
release). Le harnais enchaîne les itérations pour `MVN`/`MVP` (un « pas »
SingleStepTests = transfert complet du bloc, chaque itération rejouant
l'opcode) et, pour `WAI`/`STP`, compare l'état final et les cycles émis par
l'instruction : le cœur suit le modèle d'exécution Mesen (l'attente est
consommée cycle par cycle par le système), alors que SingleStepTests ajoute
dans la trace les cycles internes/suspendus de halte. Sans la variable
`SFCRECOMP_RUN_CPU_TESTS=1` (ou sans les JSON), le test est ignoré : la CI
standard reste rapide et sans ROM.

### Valider le SPC700 (M3)

```sh
# Suite officielle MIT SingleStepTests/spc700 (commit 67d15f492b2740964abd4efd1229e0ec9c342228)
git clone --depth 1 https://github.com/SingleStepTests/spc700.git tests/roms/spc700-json
SFCRECOMP_RUN_SPC_TESTS=1 SFCRECOMP_SPC_TESTS_DIR=tests/roms/spc700-json \
  cargo test -p sfcrecomp-core --test single_step_spc700 --release -- --nocapture
# Filtre sur un opcode :
SFCRECOMP_RUN_SPC_TESTS=1 SFCRECOMP_SPC_TESTS_DIR=tests/roms/spc700-json \
  SFCRECOMP_SPC_TESTS_FILTER=9e cargo test -p sfcrecomp-core \
  --test single_step_spc700 --release -- --nocapture
```

Résultat au 2026-12-31 : **256 fichiers, 256 000 cas, 0 échec** (état final des
registres PSW/PC/A/X/Y/SP et RAM comparé après exécution d'une instruction).
Sans `SFCRECOMP_RUN_SPC_TESTS=1` (ou sans les JSON), le test est ignoré et la
CI reste sans ROMs.

### Exécuter une ROM (M2)

```sh
# Fenêtre SDL3 (nécessite libSDL3.so.0 / SDL3.dll à l'exécution)
cargo run --release -p sfcrecomp-cli -- run rom.sfc

# Headless : PPU dot-level réel, APU/SPC700, DMA/HDMA, timers/IRQ
cargo run --release -p sfcrecomp-cli -- run --headless --frames 120 \
  [--hash-frames] [--dump-frame frame.rgb] rom.sfc
```

`--frames` est obligatoire pour borner le mode headless (défaut 60) et optionnel
en mode fenêtre. `--hash-frames` émet les hashes de frames au format du harnais
Mesen2 ; `--dump-frame` écrit la dernière frame en RGB24 brut (256×239×3 octets,
ou 512×478×3 en hi-res/entrelacé ; les dimensions sont aussi imprimées au
format `DONE ... width=... height=...`).
`--dump-audio` écrit la sortie du S-DSP en WAV PCM16 stéréo **32 040 Hz**
(cadence réelle du S-DSP : 32 micro-étapes par cycle SPC à 1 025 280 Hz ; utile
pour écouter ou analyser une piste sans périphérique audio).

Le mode headless n'a aucune dépendance SDL ; le frontend charge SDL3
dynamiquement (`libloading`) et n'est donc pas requis pour compiler la CI.
En mode fenêtré, le flux audio SDL3 est optionnel : si le sous-système audio
échoue, la vidéo et les entrées restent fonctionnelles ; `SFCRECOMP_NO_AUDIO=1`
désactive explicitement l'audio.

### Harnais Mesen2 : réglages indispensables

Le mode `--testrunner` de Mesen2 passe en avance rapide et **saute des rendus
de frames** par défaut : les hashes de frames deviennent alors obsolètes ou
dépendants du temps réel. Le harnais ajoute donc systématiquement :

```sh
--snes.DisableFrameSkipping=true --snes.RamPowerOnState=AllZeros
```

Si Mesen2 est lancé à la main, ces options sont obligatoires pour comparer des
hashes de frames. Les sauvegardes SRAM de Mesen2 vivent dans
`~/.config/MesenCE/Saves/<nom-rom>.srm` : pour un état de départ identique à
sfcrecomp (SRAM vierge), utiliser une copie temporaire de la ROM ou supprimer
la sauvegarde correspondante avant la mesure.

### Résultats de validation M2 (2026-12-31)

Hashes de frames comparés à MesenCE 2.2.1 avec les réglages ci-dessus :

- **F-Zero (Europe)** : 160/160 frames identiques au pixel près (PAL, Mode 7,
  HDMA/IRQ raster, transfert APU IPL, fonte INIDISP).
- **Jeux locaux** (ROMs non commitées) : *The Legend of Zelda: A Link to the
  Past (France)*, *Ys III*, *Final Fantasy VI FR v3.1*, *Secret of Mana FR*,
  *Breath of Fire FR*, *Breath of Fire II FR* et *Aladdin FR* : 120/120 frames
  identiques ; *Final Fantasy IV FR* : 119/120 (frame 1 transitoire lors de
  l'init PPU). *Chrono Trigger FR*, *Final Fantasy VI FR* et *Aladdin FR* :
  300/300 frames identiques.
- **snes-test-roms (120 frames)** : 29/29 ROMs identiques sur toute la plage
  (`hdma-*`, `hdmaen_latch_test*`, `inidisp_brightness_delay`,
  `inidisp_enable_display_mid_frame`, `inidisp_forgot_to_force_blank`,
  `inidisp_d7_glitch_test`, `inidisp_hammer_*`, `scpu-a-dma-bug-*`).
- **SingleStepTests 65816** : toujours 512 fichiers / 5 080 400 cas, 0 échec
  (état, mémoire, cycles et signaux de bus ; validation en release).
- **SingleStepTests SPC700** : 256 fichiers / 256 000 cas, 0 échec (état,
  mémoire et cycles exacts ; validation en release).
- **APU/IPL** : moniteur IPL logiciel cadencé au cycle SPC près (sans ROM IPL
  embarquée), horloge SPC 1 025 280 Hz alignée sur MesenCE, timers à deux
  étages, visibilité des ports CPU et écritures de ports SPC au cycle d'accès
  réel ; handshakes de boot identiques à MesenCE sur F-Zero et Chrono Trigger.
- **Finitions PPU M2 (scènes synthétiques libres, 1–5 frames)** : sorties
  dynamiques 256×239 / 512×478 identiques à MesenCE sur :
  - hi-res modes 5/6, pseudo-hi-res `SETINI.8` en modes 1–4, entrelacement
    NTSC/PAL avec et sans overscan (2 trames entrelacées conservées, lignes
    263/313), sprites (dont bit OBJ interlace), bascule hi-res/interlace en
    cours de trame (`ConvertToHiRes`) et changement de mode mi-trame ;
  - échantillonnage des modes 5/6 via le cache de prélecture (h-scroll fin,
    tuiles larges, flips, palettes, trous transparents), mosaïque horizontale
    et verticale en modes 0/1/5/6 ;
  - color math hi-res et standard : addition/soustraction, halve, couleur fixe,
    subscreen absent, clip/prevent Outside/Inside/Always, fenêtres couleur,
    brightness, color math sur sprites/backdrop, mode direct color 3/4 ;
  - offset-per-tile modes 2/4/6 (BG1/BG2, offsets horizontaux/verticaux,
    priorité d'écriture BG3/BG2, combinaisons avec color math et entrelacement) ;
  - priorités OBJ/BG du mode 6 et double tampon Mesen (`SendFrame` après le hash
    de fin de trame, y compris les frames transitoires de changement de
    résolution).

Limites M2 restantes : aucune sur le périmètre prévu.

### Résultats de validation M3 (2026-12-31)

- **S-DSP fidèle à MesenCE** : pipeline à 32 micro-étapes par échantillon
  (32 040 Hz), BRR et boucles, banques de registres internes/externes, files
  KON/KOFF/ENDX/ENVX/OUTX, interpolation gaussienne, enveloppes ADSR/GAIN,
  modulation de pitch, bruit, écho/FIR/feedback, mixage et volumes. Sortie PCM
  stéréo i16 brute (32 040 Hz) comparée échantillon par échantillon au PCM
  natif de MesenCore (`MesenCore.so`, `--snes.DisableFrameSkipping=true`,
  `--snes.RamPowerOnState=AllZeros`, SRAM Mesen vierge ou
  `SFCRECOMP_NO_SRAM=1` côté sfcrecomp) :
  - *Chrono Trigger FR* (300 frames NTSC) : **159 861 / 159 861** échantillons
    identiques (max 0) ;
  - *The Legend of Zelda: A Link to the Past FR* (300 frames PAL) :
    **192 033 / 192 033** identiques ;
  - *F-Zero (Europe)* (300 frames PAL) : **192 033 / 192 033** identiques ;
  - *Aladdin* (300 frames NTSC) : **159 861 / 159 861** identiques ;
  - jeux locaux (180 frames) : *Ys III* **95 917 / 95 917**, *Final Fantasy VI
    FR*, *Secret of Mana FR*, *Breath of Fire FR*, *Breath of Fire II FR*
    **95 886 / 95 886** chacun, identiques ;
  - 17 ROMs synthétiques audio libres (60 frames, 31 912 échantillons chacune :
    tonalités/volumes, pitch modulation, bruit, écho propre/retard, ADSR/KOFF,
    modes GAIN, timers) : **17/17** identiques ;
  - les 16 ROMs locales à 300 frames : **16/16** audio identiques (détail dans
    la section corpus local ci-dessous).
- **Horloge et synchronisation** : fréquence master NTSC corrigée à
  **21 477 270 Hz** (PAL 21 281 370 Hz), horloge SPC 1 025 280 Hz
  (`SpcClockSpeedAdjustment` Mesen 40 inclus) et port SPC alignés au cycle ;
  visibilité des écritures CPU→SPC (première/second demi-cycle SPC) et valeur
  d'allumage `TnOUT=$0F` alignées. Les instructions SPC à cycles résiduels
  après l'accès données (`CBNE`, `BBS`/`BBC`, `DBNZ dp`) lisent ports CPU et
  timers à leur cycle d'accès réel (et non en fin d'instruction) : correction
  qui a rendu *The Lion King* audio bit-exact. C'est la correction d'horloge
  qui a supprimé les dérives audio résiduelles sur les longs morceaux (Chrono).
- **Entrées fidèles** : auto-joypad avec planning master-clock Mesen
  (démarrage dot 32,5, 34 étapes de 128 clocks, strobe, bit busy `$4212.0`,
  `$4218-$421F`), lecture série manuelle `$4016/$4017` avec strobe et bits
  forcés `$4017`, `$4213` (RDIO) et latch H/V PPU sur retombée `$4201.7` ;
  le frontend efface les combinaisons haut+bas et gauche+droite
  (`AllowInvalidInput=false`). Côté cœur, protocoles **souris SNES**
  (sensibilité 0–2, DELTA/FLAGS, boutons), **multitap** (4 manettes,
  sélection par `WRIO` bit6/7) et **SuperScope** (signature, boutons,
  turbo/pause, coordonnées) exposés par l'API `Snes`/`Bus` et couverts par
  des tests unitaires. Le frontend SDL les intègre : `--port1/--port2
  standard|mouse|multitap|superscope|none`, jusqu'à 8 manettes SDL, souris
  relative pour la souris SNES, position souris mappée au framebuffer et
  boutons pour le SuperScope, multitap 4 manettes par port ; smoke test
  fenêtré avec pilotes SDL `dummy` (vidéo + audio factices).
- **Cartouches étendues** : support **ExHiROM** (métadonnées de mapping,
  banques `$C0-$FF`/`$80-$BF` pour la première moitié et
  `$40-$7D`/`$00-$3F:$8000-$FFFF` pour la seconde à partir de `0x400000`) et
  **ExLoROM**, plus mapping SRAM aligné Mesen (HiROM/ExHiROM
  `$20-$3F`/`$A0-$BF` ou `$80-$BF`:$6000-$7FFF, LoROM < 2 Mo sur banque
  entière). *Tales of Phantasia FR* (48 Mbit ExHiROM) devient identique à
  Mesen en vidéo et audio.
- **SRAM réelle** : sur les 16 ROMs locales lancées sans
  `SFCRECOMP_NO_SRAM`, les `.srm` produits sont **identiques octet pour octet**
  à ceux de MesenCE après la même exécution ; les sauvegardes non nulles
  observées à 1 200 frames sont *F-Zero* (511 octets), *Final Fantasy IV*
  (1 octet), *Tales of Phantasia* (12 octets), *Ys III* (71 octets) et
  *Ys IV* (64 octets), les autres cartouches n'ayant pas de SRAM batterie
  (ou une SRAM restée à zéro).
- **Validation finale 1 200 frames (16 ROMs locales, ROMs non commitées)** :
  **16/16 audio PCM identiques échantillon par échantillon** (639 671
  échantillons NTSC, 768 670 pour *F-Zero* et *Zelda: A Link to the Past*
  PAL, 639 701 pour *Ys III* et *Ys IV*) et **vidéo 1 200/1 200 sur 15/16
  ROMs** (*Final Fantasy IV* : 1 199/1 200, seule la frame 1 transitoire
  d'init PPU diffère, déjà connue) ; **SRAM identique** sur tous les titres
  concernés. Checklist par titre (vidéo = boot/titre/jeu sur 1 200 frames) :

  | # | Titre (header interne) | Vidéo 1 200 frames | Audio PCM 1 200 frames | SRAM `.srm` vs Mesen |
  |---|---|---|---|---|
  | c00 | ALADDIN | 1200/1200 | 639 671/639 671 | aucune batterie |
  | c01 | BadCompany 2025 V2.7 | 1200/1200 | 639 671/639 671 | 0 octet (pas de fichier) |
  | c02 | Breath of Fire Fr | 1200/1200 | 639 671/639 671 | 0 octet |
  | c03 | BREATH OF FIRE 2 | 1200/1200 | 639 671/639 671 | 0 octet |
  | c04 | CHRONO TRIGGER | 1200/1200 | 639 671/639 671 | 0 octet |
  | c05 | F-ZERO | 1200/1200 | 768 670/768 670 | 511 octets, identique |
  | c06 | FINAL FANTASY II | 1200/1200 | 639 671/639 671 | 0 octet |
  | c07 | Final Fantasy IV | 1199/1200 (frame 1) | 639 671/639 671 | 1 octet, identique |
  | c08 | FINAL FANTASY 5 | 1200/1200 | 639 671/639 671 | 0 octet |
  | c09 | FF6 FRv3 | 1200/1200 | 639 671/639 671 | 0 octet |
  | c10 | LA LEGENDE DE ZELDA | 1200/1200 | 768 670/768 670 | 0 octet |
  | c11 | LE ROI LION VF | 1200/1200 | 639 671/639 671 | aucune batterie |
  | c12 | Secret of Mana RETRAD | 1200/1200 | 639 671/639 671 | 0 octet |
  | c13 | ToP French (C)DeJap | 1200/1200 | 639 671/639 671 | 12 octets, identique |
  | c14 | WANDERERS FROM YS (Ys III) | 1200/1200 | 639 701/639 701 | 71 octets, identique |
  | c15 | YS-4 MASK OF THE SUN (Ys IV) | 1200/1200 | 639 701/639 701 | 64 octets, identique |

- **Ludothèque GoodSNES 2.04 (`[GoodMerged]`, 1 861 archives `.7z`)** : un
  représentant non-hack par archive extrait et lancé 60 frames en headless
  sans SRAM (`SFCRECOMP_NO_SRAM=1`) : **1 859 OK** (aucun panic, aucun
  timeout ; 1 420 LoROM, 433 HiROM, 5 ExLoROM, 1 ExHiROM ; 1 681 NTSC,
  178 PAL) ; les 2 seuls rejets sont des fichiers non-jeux de moins de 32 Ko
  (*Super Air Diver DSP Loader*, *Super Wild Card BIOS*) proprement refusés
  par le chargeur.
- **SRAM persistante** : sauvegarde `.srm` à côté de la ROM
  (`<rom>.srm`), uniquement pour les cartouches à batterie avec SRAM > 0,
  relecture au démarrage, écriture seulement si la SRAM a été modifiée,
  `SFCRECOMP_NO_SRAM=1` pour désactiver lecture/écriture. Test d'intégration
  CLI (`crates/sfcrecomp-cli/tests/sram_cli.rs`) sur ROM LoROM synthétique :
  incrément persistant 1 → 2 → 3 à travers trois exécutions, aucun `.srm` sans
  batterie, aucun `.srm` avec `SFCRECOMP_NO_SRAM=1`.
- **Audio SDL3** : flux source 32 040 Hz S16 stéréo vers périphérique
  48 kHz (rééchantillonnage SDL), file d'attente `VecDeque` sans perte entre
  trames (le buffer cœur est toujours vidé, même sans audio), seuil de
  préremplissage ~64 ms et régulation douce `SDL_SetAudioStreamFrequencyRatio`
  (0,985–1,015) selon l'occupation totale pour absorber les dérives A/V.
- **Tests unitaires ajoutés** : SRAM (dirty/load/miroirs), DSP (BRR, echo,
  enveloppes), timers SPC (valeur d'allumage, remise à zéro à la lecture,
  génération sur cible), entrées (auto-joypad/busy, série, souris, multitap,
  SuperScope, préservation de configuration au reset), en-tête WAV 32 040 Hz,
  CLI `--port1/--port2`, mapping pointeur→framebuffer hi-res/standard et
  letterboxé, sérialisation des réglages vidéo.
- **Widescreen PPU générique (16:9 actif, M5-A1..A6)** : le mode
  d'aspect `16:9 ACTIF` active `Ppu::set_widescreen(true)` (CLI headless :
  `--widescreen`) et un fichier `<rom>.bso` (ou `--bso`) charge une
  `WidescreenConfig` par ROM. Géométrie **dynamique** issue de `W` (marge
  0..=128, multiple de 8 ; `W ≤ 200` colonnes, `W > 200` ratio décimal
  converti comme bsnes-hd `determineWsExt` avec `p`/`o`) : 352×224 par défaut
  (48 colonnes), jusqu'à 512×224 en basse résolution, 1024×448 en hi-res et
  1024×478 avec overscan ; framebuffers dimensionnés 1024×478×3. Les BG des
  marges sont échantillonnés hors pipeline de fetch (helpers directs testés
  en parité avec le pipeline natif pour modes 0–4/5–6, tuiles 8×8/16×16,
  tilemaps 32/64 tuiles et bornes de carte). Politique par défaut (bsnes-hd
  « Widescreen: Mode 7 ») : seules les scènes **Mode 7** sont étendues,
  `bg[]` y est ignoré ; en mode `w1` (toutes scènes), chaque couche BG 0–6
  suit sa politique `bg[layer]` : `off`, `on`, `autoHor`/`autoHorVer` (coupé
  si tuiles 8×8 et scroll nul), `crop`/`cropAuto` (8 px extrêmes masqués,
  noirs retirés + suite amorcée à gauche ; en hi-res, état par demi-pixel
  testé sur le filtre), `disable` (couche masquée), `beforeLine`/`afterLine`
  (seuils de ligne), avec rebouclage 32 tuiles seulement si l'extension est
  demandée et fallback backdrop sinon ; les politiques ne s'appliquent qu'en
  trame élargie (4:3 natif strictement inchangé).
  **Sprites dans les marges (M5-A3)** : buffers étendus à la zone visible
  max `[-128, 384)` ; OAM X 9 bits décodé en anneau widescreen (0–383
  positifs, 384–511 → −128…−1) en trame élargie, décodage signé historique
  (dont cas −256) conservé en 4:3 natif ; `s=0` safe (sprite intersectant la
  zone native, x=256 exclu par choix, pixels débordant dans les marges),
  `s=1` unsafe (tout sprite de la zone visible étendue), `s=2` clip (bords
  natifs 256) ; priorité OAM, palette, color math OBJ, hi-res modes 5/6 et
  limite 32 sprites/scanline respectées (pas d'extension du budget).
  **Fenêtres / color math (M5-A5)** : sur les pixels des marges, `i=0`
  évalue les fenêtres au pixel natif le plus proche, `i=1` (outside) /
  `i=2` (+always) / `i=3` (toutes) ignorent les masques CGWSEL concernés et
  évaluent la fenêtre au `fallback_x` (`I`) ; les fenêtres BG/OBJ (aboveMask
  bits 6–7, belowMask bits 4–5) et la fenêtre couleur suivent cette règle,
  `S2` transforme les bornes en `f(x)=2x−128` sur toute la largeur ; le
  centre n'est jamais ignoré et le 4:3 natif reste strictement inchangé.
  **Marqueurs `m` (M5-A2)** : lignes pointillées aux colonnes adjacentes à
  la zone native (dots marge−1 et marge+256, motif 4 lignes) ou
  assombrissement des marges, alpha 1..10 `(c·alpha+b)/(alpha+1)`, appliqués
  après composition en basse résolution et hi-res, supprimés en 4:3 et en
  Mode 7 hors scène Mode 7. `p`/`o` sont exposés dans `WidescreenConfig`,
  utilisés dans le calcul de marge et appliqués à l'affichage par le frontend
  (recadrage 216/224 lignes, PAR 8:7 / pixels carrés, bandes centrées pour les
  ratios ≠ 16:9) sans modifier le framebuffer headless ni le rendu 4:3.
  Le mode natif reste inchangé (256×239 / 512×478, hashes 4:3 identiques
  avant/après sur *F-Zero*, *Zelda ALTTP*, *Aladdin*, 120 frames) et les
  hashes wide par défaut (F-Zero/Zelda/Aladdin, 120–900 frames, `w1+b1`
  Zelda 300 frames) sont identiques avant/après A5 ; tests unitaires :
  dimensions variables W=48/64/96/128 et ratios 1609/201/2109 (+ p/o),
  bornes 512×224/1024×448/1024×478, retour natif, mapping OAM X 9 bits,
  sprites safe/unsafe/clip aux marges variables, priorité/palette/color
  math/hi-res/limite 32, politiques BG par mode/couche/ligne/crop/disable,
  filtre CropAuto hi-res, fenêtres i=0..3 + fallback + S2 + HDMA par ligne
  (basse et haute résolution), marqueurs lines/darken + hi-res + suppression,
  non-application en 4:3 ; validation manuelle : *F-Zero* (Mode 7, marges
  actives, sprites unsafe en marge), *Zelda ALTTP*, *Aladdin*, smoke
  géométrie `.bso` W=96/128/1609/1609p1o1 (448/512/384/352 px), smoke GUI SDL
  `dummy` OK.
- **Widescreen frame 1** : test CLI `widescreen_is_active_from_first_frame`
  (ROM synthétique, `--frames 1 --widescreen --dump-frame` → 352×224×3 dès la
  frame 1 ; natif 256×239×3) après correction de l'ordre
  `set_widescreen`/`reset` en CLI et frontend ; contrôle local F-Zero : hashes
  4:3 vs wide 600/600 différents (2 frames : 352×224, hash distinct dès la
  frame 1).
- **Widescreen A6 — validation de référence synthétique** : driver
  `render_frame_reference` (calqué sur `Bus::process_dot`, sans CPU) et 11
  hashes `Ppu::frame_hash()` figés dans `ppu.rs` (protocole `SFCF` +
  dimensions + RGB24) pour des scènes déterministes couche par couche :
  `bg` (BG1+BG2 64 tuiles, scrolls non nuls), `obj` (5 sprites, safe vs
  unsafe, marges), `win` (fenêtres BG/OBJ/couleur + color math + S2 +
  ignore Outside), `marker` (ducking/assombrissement, marge 128) et `mode7`
  (matrice identité + fenêtre couleur). Hashes de référence :

  | scène | natif 4:3 | wide |
  |---|---|---|
  | bg (wide 64) | `7798e9af9ceb64d3` | `8a97d17a05d4b125` |
  | obj (wide 64 safe / unsafe) | `0696e340b29f6c89` | `2e797432772e0616` / `3285fb0350185632` |
  | win (wide 64, S2+ignore) | `009eff359226fe99` | `ea57dd770b6dc5b6` |
  | marker (wide 128, darken α2) | `faadb5285d20a519` | `71c18ba43571920b` |
  | mode7 (wide 64) | `3d788746fadf4641` | `d2e8e0951795f60e` |

  Chaque scène wide diffère de sa référence native (marges rendues) ;
  `widescreen_native_43_is_bit_identical_under_hostile_config` vérifie
  qu'une configuration hostile (mode All, `disable`, S2, ignore All, marqueur,
  sprites unsafe, ratio 1609) ne change **aucun** hash natif 4:3, et que
  `W=0`/ratio trop étroit (marge 0) redonne exactement le hash natif. Les
  hashes 4:3 et wide par défaut sur ROMs locales (*F-Zero*, *Zelda ALTTP*,
  *Aladdin*) restent hors dépôt (validation locale). Budget de performance
  informatif (`widescreen_perf_budget_synthetic`, scène BG2 couches, 4
  trames, debug) : wide 48 ≈ **1,4×** et wide 128 ≈ **1,9×** le temps natif
  (proportionnel aux pixels rendus ; garde-fou lâche `< 15×`, aucun seuil
  serré en CI). Non-régression audio/IPS : suites existantes `apu` et
  `rom_patch` ré-exécutées par `cargo test --workspace --locked`.
  Reste **local** (non embarqué en CI) : comparaison pixel à pixel avec
  bsnes-hd (binaire externe, patchs/BSO non versionnés) et les hashes sur
  ROMs commerciales ; le dépôt ne contient que les scènes synthétiques.
- **Overlay vidéo SDL3** : canvas **16:9 progressif**, cible interne ARGB8888
  `720P`/`1080P`/`1440P`/`4K UHD` (3840×2160, défaut), modes d'aspect
  `16:9 ACTIF` (défaut)/`4:3`/`NATIF`, filtres `NEAREST`/`LINEAIRE`/`SCANLINES`,
  fenêtres 16:9 (1280×720 à 3840×2160), plein écran (`F11`), compteur IPS
  (`F2`), filtre suivant (`F3`) et menu `F1` ; bandes noires automatiques
  haut/bas si la fenêtre/le moniteur est plus haut que 16:9, fenêtre
  redimensionnable, police bitmap 5×7 intégrée, persistance
  `~/.config/sfcrecomp/settings.conf` ; smoke test `dummy` avec cible 4K UHD,
  scanlines et IPS OK.
- **Fidélité CPU/APU longue durée** : `IdleOrRead` de Mesen implémenté sur le
  bus (lecture factice au PC au coût de la page si NMI/IRQ en attente, pour
  `Imp`/`Acc`, `XBA`, `STP`, et Idle ordinaires pour les opérations de pile) ;
  ces corrections ont aligné la phase CPU↔SPC et les écritures PPU
  mid-scanline sur les longues sessions (*Aladdin*, *Ys III*, *Ys IV*).
- **Non-régression M3** : *snes-test-roms* 120 frames **29/29** identiques ;
  SingleStepTests SPC700 **256 fichiers / 256 000 cas, 0 échec** et 65816
  **512 fichiers / 5 080 400 cas, 0 échec** ; smoke GUI SDL `dummy`
  (2/5/30 frames, `--port1/--port2` standard/mouse/superscope/multitap/none)
  OK ; `cargo test --workspace --locked` et `clippy -D warnings` OK.

Limites M3 restantes (non bloquantes) : frame 1 transitoire de *Final Fantasy
IV* (init PPU) ; la capture PCM de référence reste un harnais local lié à
`MesenCore.so` (non versionné, `tools/compare-audio.py` compare les WAV) ; le
smoke GoodSNES porte sur 60 frames headless sans comparaison différentielle.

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
  --enablestdout --timeout=60 --snes.DisableFrameSkipping=true \
  --snes.RamPowerOnState=AllZeros <rom.sfc> <script.lua>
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
frames `256×239`, ou `512×478` en hi-res/entrelacé (zone active 224 lignes
centrée avec 7+8 lignes noires si
overscan off, plein cadre 239 lignes si `SETINI.2` actif), comme le framebuffer
de sfcrecomp.

Limites connues : le harnais `tools/run-mesen-harness.sh` ne compare que les
frames vidéo. La comparaison audio M3 se fait avec le PCM natif 32 040 Hz de
MesenCore (DSP identique échantillon par échantillon, voir résultats M3
ci-dessus) ; `tools/compare-audio.py` (stdlib) compare deux WAV PCM16
échantillon par échantillon, la capture de référence restant un petit harnais
local lié à `MesenCore.so`.

### Backend graphique OpenGL et shaders GLSL

Le backend OpenGL 3.3 core est chargé dynamiquement (`SDL_GL_*`) et retombe
automatiquement sur `SDL_Renderer` si le contexte est indisponible (CI, driver
`dummy`) ; `SFCRECOMP_BACKEND=sdl` force ce repli. Aucun asset de shader tiers
n'est dans le dépôt : les essais crt-royal utilisent une copie locale.

```sh
# Tests unitaires parseur .glslp, paramètres #pragma et tailles de passes
cargo test -p sfcrecomp-frontend --lib shader

# Smoke GL sans fenêtre (offscreen + audio dummy), preset 1 passe ou crt-royal externe
SDL_VIDEODRIVER=offscreen SDL_AUDIODRIVER=dummy SFCRECOMP_NO_SRAM=1 \
  SFCRECOMP_UI_SCREENSHOT=/tmp/capture.bmp SFCRECOMP_UI_SCREENSHOT_FRAME=3 \
  ./target/debug/sfcrecomp run --frames 5 --port1 none --port2 none --no-patch \
  --shader /chemin/externe/crt-royale.glslp rom.sfc

# Repli SDL_Renderer (capture identique au rendu dummy)
SDL_VIDEODRIVER=offscreen SFCRECOMP_BACKEND=sdl ./target/debug/sfcrecomp run \
  --frames 5 --port1 none --port2 none rom.sfc
```

Validation locale (2026-12-31) sur `radeonsi` (AMD BC-250) :
- preset 1 passe (copie directe) : capture 1280×720 conforme, couleurs et
  orientation identiques au backend SDL ;
- **crt-royal** (12 passes, 6 LUT PNG, alias, `PassPrev6/5/3`,
  `#pragma parameter`, FBO sRGB) : compilation en ~1 s, rendu correct du
  motif de test et de l'écran titre *F-Zero* (frame 606, capture 1280×720
  avec masque phosphore, scanlines et bloom) ; orientation, canaux et
  géométrie vérifiés visuellement ;
- LUT PNG : nécessite `libSDL3_image` chargée dynamiquement (`IMG_Load` +
  `SDL_ConvertSurface`) ; absente → erreur explicite ;
- preset introuvable ou invalide avec `--shader` → code de sortie non nul ;
  `SFCRECOMP_SHADER` invalide → avertissement sans quitter ;
- driver `SDL_VIDEODRIVER=dummy` → repli `SDL_Renderer` sans erreur ; smoke
  `--shader` sur backend forcé `SDL` → erreur explicite.

## Critères de validation par jalon

- **M1** ✅ : les 512 fichiers SingleStepTests 65816 passent (5 080 400 cas,
  état + mémoire + cycles exacts) ; chargeur LoROM/HiROM + header 512 octets,
  bus/WRAM/SRAM/mul-div/WMDATA, stub VBlank/NMI, CLI `run --headless`.
- **M2** ✅ (sortie atteinte le 2026-12-31) : PPU dot-level, DMA/HDMA,
  timers/IRQ, SPC700+IPL, frontend SDL3 ; framebuffer identique à Mesen2 sur
  F-Zero, 8 jeux locaux et 29/29 ROMs snes-test-roms ; finitions
  hi-res/interlace/modes 5-6/offset-per-tile listées ci-dessus.
- **M3** ✅ (livré le 2026-12-31) : S-DSP bit-exact avec MesenCE sur les 16
  ROMs locales (1 200 frames) et 17 ROMs synthétiques, SRAM persistante
  identique à MesenCE, entrées complètes (dont souris/multitap/SuperScope
  cœur + frontend SDL), horloge/timers/ports alignés, ExHiROM/ExLoROM,
  checklist des 16 ROMs (vidéo/audio/sauvegarde) et GoodSNES 1 859/1 861.
- **Backend graphique OpenGL + shaders (2026-12-31)** : contexte OpenGL 3.3
  core dynamique (`SDL_GL_*`), repli `SDL_Renderer`, UI/jeu/captures rendus en
  GL ; chargeur de presets RetroArch `.glslp` multi-passes (FBO, sRGB, LUT PNG
  via `libSDL3_image`, alias, `PassPrevN`, `#pragma parameter`, tailles
  source/original/viewport/absolute) ; CLI `--shader`, env
  `SFCRECOMP_SHADER`, clé `shader=` de `settings.conf` ou sélecteur de
  l'overlay F1 (presets sous `<config>/shaders/`, découverte testée) ; 7 tests
  unitaires parseur/tailles/découverte ; validation locale crt-royal externe
  (12 passes) et smoke offscreen/dummy/SDL. Détails dans `docs/UI.md` et
  `docs/TESTING.md`.
- **Suivi M5-C4 CLI/frontend (2027-01-01)** : `run --headless --input`
  (même parseur `camera::parse_input_script` que `scan-camera`, application
  `bus.joypad1` par frame, script trop long/invalide et `--input` fenêtré
  refusés) ; réapplication du `.bso` + `--widescreen` après `--load-state`
  en headless et dans `Frontend::run_with_state` ; alias de porte `bgmode` →
  canonique `bg_mode` (sérialisation `bg_mode`, doc OVERRIDES/PATTERNS
  corrigée). Tests CLI d'intégration `run_options_cli::headless_input_script_drives_joypad`
  et `load_state_reapplies_widescreen_and_bso` (ROM synthétique pilotée par B,
  état 4:3 repris en wide W64 → 384×224), test unitaire alias de porte.
  Validation réelle locale hors dépôt sur *Aladdin* : 2585 frames wide +
  recompilé + profil local via `--input` (commentaires `#`), reprise d'un
  état 4:3 frame 2480 avec `--widescreen --bso` → 100/100 hashes identiques
  au run continu (aucun hash/asset commercial versionné).
- **Correctif PPU — trames Mode 7 mixtes en `w2` (2027-01-01)** :
  détection d'une trame Mode 7 mixte (changement de mode BG par HDMA, ex.
  *F-Zero* : bande HUD/ciel Mode 1 + piste Mode 7) ; en `w2`, les lignes
  non-Mode 7 de cette trame suivent les politiques `b/B/c/C` tandis que les
  trames non-Mode 7 (menus) restent natives (marges backdrop, sprites
  clipés) ; rebouclage matériel autorisé pour les cartes 64 tuiles statiques
  des trames Mode 7 mixtes (les scènes 2D streamées `w1` restent
  fail-closed). Test cœur
  `mode7_mixed_frame_extends_hud_band_and_static_map_wraps` ; validation
  locale *F-Zero (E) [b1]* : `w2s0W1609S0i0I0o1p1b1B1c2C3m0`, centre
  256×224 = 4:3 natif (0 diff course/menu), aucune ligne de marge noire en
  course/virage (`right`/`left`), menus 100 % natifs (marges noires).
  Limite connue : une trame de transition après une scène Mode 7 peut être
  classée Mode 7 (1 frame de latence).
- **M5-C5 option B — fournisseur tuiles monde PPU + pont runtime
  (2027-01-01, commit `22a3fa6`)** : trait `WorldTileProvider` par couche
  BG installé sur le PPU, interrogé uniquement en marge (`frame_margin > 0`,
  modes 0/1/3 tuiles 8×8, jamais au centre/4:3), coordonnées monde depuis
  scroll/HDMA sans modulo carte, mot SNES palette/priorité/flips réutilisant
  le pipeline CHR existant, repli `None`/absent → anneau VRAM ou backdrop
  (fail-closed sans rebouclage) ; 9 tests PPU synthétiques (marge 0 zéro
  appel et bit-identique, marges seules, word/flips, raccord 64, repli,
  scroll/HDMA, modes ignorés, reset transitoire, coût borné/déterministe) ;
  pont runtime local (`c5_shadow`, symboles `sfc_c5_world_tile`/
  `sfc_c5_reset_state`, `SFCRECOMP_WS_C5_SHADOW=0`) ; validation locale
  *Aladdin* hors dépôt (aucun hash versionné) : scène `[48,207]` 100/100
  frames identiques octet pour octet, hors fenêtre frame 2740 (scroll 352)
  3456 px de marge droite remplis par les colonnes valides, trous backdrop,
  4:3 260/260 et boot complet 2580/2580 identiques, deux runs déterministes,
  coût dans le bruit (43 008 requêtes/frame scène). Détails et limites dans
  `docs/C5-SHADOW-TILEMAP.md`.
- **UI — éditeur BSO par jeu (2027-01-01)** : modale `Éditeur BSO`
  (`E`/clic sur la ligne BSO), édition des clés `w/W/s/b/B/c/C/i/I/S/o/p/m`,
  aperçu `.bso` canonique, écriture atomique près de la ROM (`<rom>.bso` ou
  fichier découvert), relecture/round-trip `parse_bso`, test unitaire
  `bso_editor_cycles_and_saves_canonical_file` et capture de contrôle
  `SFCRECOMP_UI_START=bso` ; docs UI/OUTILS/README mises à jour.
- **UI — journal de recompilation persistant (2027-01-01)** : `recompile.log`
  écrit dans `<config>/recompiled/<stem>-<hash>/` en fin de pipeline
  (succès/échec/annulation), test unitaire
  `recompile_log_is_persisted_in_project_dir`.
- **Matrice de démarrage de la ludothèque (2027-01-02)** : un dump par titre, 600
  frames sans entrées, soit 3 031 titres : 2 761 animés, 256 à l'image fixe, 14
  BIOS de copieurs refusés. Parmi les 256, 55 exigent un matériel non émulé
  (SuperFX, S-DD1, SPC7110, S-RTC… et le SA-1, émulé depuis). Les autres, comparés à MesenCE, sont
  identiques (écran fixe aussi sur la référence) sauf :
  - *Popeye*, *Derby Stallion 96* et *Sound Novel Tsukuru*, corrigés (mapping) ;
  - quatre titres Satellaview, matériel que MesenCE émule et pas sfcrecomp ;
  - quatre programmes amateurs non élucidés : *Golf (A&S NES Hack)*, *Maze*,
    *Qwertie's Mode 7 Test* et *Mickey Madness Demo*.
- **Outil de campagne `tools/campagne.py` (2027-01-02)** : un rapport par jeu,
  sur des copies des ROMs, en parallèle (`--jobs`) :

  ```sh
  cargo build --release --locked
  tools/campagne.py recomp ~/ROMs/snes      # interpréteur = recompilé, avec entrées
  tools/campagne.py mesen ~/ROMs/snes       # interpréteur = MesenCE, sans entrées
  tools/campagne.py boot DOSSIER --one-per-title --report /tmp/boot.tsv
  ```

  `recomp` compare vidéo, audio et état final sur 700 frames ; les projets C
  sont mis en cache (`~/.cache/sfcrecomp/campagne`) et régénérés quand la ROM ou
  le générateur change. `boot` signale `FIGÉ` au plus deux images distinctes :
  c'est un indice à vérifier, pas un verdict. Les rapports restent hors dépôt.
- **SA-1 (2027-01-02)** : 39 ROMs comparées à MesenCE, puis cinq projets
  recompilés comparés à l'interpréteur avec entrées — voir `docs/SA1.md`.
- **SRAM isolée dans le harnais MesenCE (2027-01-02)** : `run-mesen-harness.sh`
  utilise une configuration jetable. Auparavant, MesenCE rechargeait la SRAM
  laissée par une ROM de même nom, et deux exécutions parallèles se gênaient.
- **Cartouches à pile et coprocesseur (2027-01-02)** : les types `$x5`, `$x9` et
  `$xA` sont reconnus comme sauvegardés. *Super Mario Kart* n'écrivait pas son
  `.srm`. Test `battery_follows_the_chipset_code`.
- **Retour au moniteur IPL (2027-01-02)** : un programme SPC700 peut revenir à
  `$FFC0` ou `$FFC9`, ou lire le vecteur `$FFFE`, pour recharger du code. Sans
  cela, *Suzuka 8 Hours* et *Super Bases Loaded 2* restaient sur un écran noir.
  Test `program_can_return_to_ipl_monitor`.
- **Détection LoROM/HiROM par le code de démarrage (2027-01-02)** : le vecteur de
  reset et la première instruction départagent avant le score du header. Sur
  11 353 fichiers locaux, 50 changent de mapping (betas, hacks, démos et
  *Batman - Revenge of the Joker*) : 39 sont identiques à MesenCE sur 240 frames,
  contre 15 avant.
- **Parité recompilé avec entrées manette (2027-01-01)** : un bloc recompilé
  rend la main en fin de frame comme l'interpréteur. Test CI
  `recompiled_inputs_match_interpreter_at_frame_boundaries` (ROM synthétique
  sans NMI, bloc de plus de 200 instructions, direction différente à chaque
  frame ; hashes et état final identiques ; échoue sans le correctif).
  Validation locale : 16/16 ROMs, 700 frames avec entrées, et 29/29
  `snes-test-roms`, 120 frames, vidéo + audio identiques. Les campagnes
  antérieures sans entrées ne pouvaient pas détecter ce défaut : toute campagne
  interpréteur/recompilé doit désormais utiliser `--input`.
- **DSP-1 sans firmware (2027-01-02)** : `dsp1::tests` compare chaque commande à
  des réponses relevées sur un DSP-1B. Validation locale contre la puce émulée
  avec firmware (calculs et protocole), contre MesenCE et entre interpréteur et
  recompilé — voir `docs/DSP1.md`. Pour tester ce moteur malgré un firmware
  installé, pointer `SFCRECOMP_FIRMWARE_DIR` vers un dossier vide.
- **M6-A1 DSP-1 HLE et save states v2 (2027-01-01, commit `0f2d755`)** :
  détection cartouche header `$03..=$05` + surcharge explicite, mappings
  LoROM/HiROM DR/SR, protocole hôte et commandes mathématiques entières sans
  firmware/table propriétaire, fail-closed ; save states v2 (discriminant
  coprocesseur + état DSP-1, rejet v1). Tests synthétiques cœur
  `dsp1::tests` (valeurs exactes multiplication/inverse/cardinales CORDIC/
  radius/range/distance/rotations, protocole DR/SR, synchronisation `$80`,
  erreurs, déterminisme, sérialisation), `cartridge::tests` (détection,
  rejets, matrices de mappings/miroirs), `bus::tests` (accès CPU DR/SR, reset,
  fail-closed, absence de ports sur cartouche sans DSP) et `state::tests`
  (`state_version_2_rejects_v1_and_roundtrips_dsp1_protocol`) ; non-régression
  horloges/hashes des ROMs sans DSP-1. Docs : `docs/DSP1.md`,
  `docs/SAVE-STATES.md`.
- **Désassembleur 65816 et breakpoints (2027-01-01, commit `a8584a2`)** :
  module cœur pur `disasm` (256 opcodes, modes M/X/E, symboles WLA-DX,
  `.byte` fail-closed), CLI `disasm` (`--pc/--count/--native/--m16/--x16/
  --sym/--patch/--no-patch`), `run --headless --break ADDR24` (répétable ou
  virgules, arrêt avant instruction, résumé CPU/PPU/frame, `--disasm-break N`)
  et tests d'intégration `disasm_cli` sur ROMs synthétiques LoROM (programme
  connu, breakpoint atteint/jamais atteint, adresses invalides, modes M/X/E) —
  voir `docs/DISASM.md`.
- **Replays déterministes (2027-01-01)** : format binaire `.replay`
  (`crates/sfcrecomp-core/src/replay.rs`, magie `SFCRPLY1`, FNV-1a 64/taille
  ROM, état initial optionnel, entrées `(joypad1, joypad2)` par frame,
  parsing strict/plafonds/écriture atomique). CLI headless `--replay-save` /
  `--replay-load` (frames déduites si `--frames` absent, état initial via
  `--load-state` à l'enregistrement, réapplication `.bso`/widescreen à la
  lecture, conflits refusés). GUI : `F10` enregistrer/arrêter dans
  `<config>/replays/<stem>-<hash>/replay_<frame>.replay`, `F12` lire/arrêter
  le dernier replay (état initial restauré, entrées ignorées, toast de fin),
  raccourcis ajoutés à l'overlay F1 ; F9/rewind stoppent replay et
  enregistrement. Tests : cœur `replay_roundtrip_with_and_without_state`,
  `replay_rejects_incompatible_roms_and_corruptions`,
  `replay_file_roundtrip_atomic` ; CLI `replay_cli` (hashes identiques
  enregistrement/lecture, troncature `--frames`, replay avec état initial
  repris d'un run `--load-state`, ROM incompatible, fichier corrompu,
  conflits d'options). Docs : `docs/REPLAY.md`, UI/ROADMAP/README.
- **Viewers debug VRAM/OAM/CGRAM (2027-01-01)** : panneau F6 (onglets
  VRAM/OAM/CGRAM, snapshot PPU recopié seulement panneau ouvert, entrées jeu
  suspendues), décodeur VRAM 2bpp/4bpp/8bpp planaire + 8bpp linéaire Mode 7,
  vue OAM 128 entrées avec coordonnée X9/table 2/tailles `OBSEL` et aperçu
  sprite 4bpp (palette OBJ, miroirs), grille CGRAM 256 couleurs BGR555 →
  RGB888. Test unitaire `debug_viewers_decode_cgram_tiles_and_oam` (couleurs
  CGRAM, pixels 2/4/8bpp/Mode 7, décodage OAM X msb/taille/flip/table 2,
  adresse tuile sprite) ; captures SDL `offscreen` + `SDL_Renderer` sur ROM
  locale hors dépôt (`SFCRECOMP_UI_DEBUG_PAGE=vram|oam|cgram`,
  `SFCRECOMP_UI_DEBUG_FORMAT=mode7`) : page VRAM 4bpp et Mode 7, tableau OAM
  avec aperçu sprite, grille CGRAM et détail couleur. Aucun changement du
  cœur/PPU ; aucun asset versionné.
- **Triches Game Genie / Pro Action Replay (2027-01-01)** : module cœur
  `cheats` (`Cheat::parse`, `CheatSet`, `from_text`, `discover_cheat_file`,
  `load_cheat_file`, plafond 256, doublons ignorés), hooks bus (Game Genie :
  substitution exacte des lectures CPU 24 bits sans modifier la ROM ; PAR :
  écritures au début de chaque trame, après reset et après `load_state`,
  chiches conservées au reset/chargement car non sérialisées). Tests
  unitaires : vecteurs de décodage GG (`135C-7B85` → `$6E @ $ED7CA6`,
  `DF47-E76D`, `00CE-6D69`), PAR, rejets de codes invalides, fichiers et
  découverte `<rom>.cheats` ; tests bus `game_genie_overrides_cpu_read...` et
  `par_cheat_writes_at_frame_boundary...` (reset, save/load, miroirs non
  interceptés) ; tests CLI `cheats_cli` (`--cheat`, `--cheat-file`,
  auto-découverte, hashes modifiés par PAR, listing GG, code invalide refusé).
  Détails et limites dans `docs/CHEATS.md`.
- **UI — sélection manuelle de projet C11 (2027-01-01)** : modale `PROJETS
  RECOMPILES` (`P`) listant `Automatique`, `Interpréteur` et les projets de
  `<config>/recompiled/` (manifeste lu sans dlopen : titre, hash court, blocs,
  compatibilité ROM patchée via `rom_fnv1a64`/`rom_len`) ; application
  persistée dans `library.conf` (`proj=<rom>\t<dossier>` ou valeur vide pour
  l'interpréteur), `Jouer` attache le projet effectif avec repli interpréteur,
  fiche `Statut AOT` (`Compilé`/`Manuel`/`Interpréteur forcé`), badge `C11`
  effectif et journal du projet effectif. Tests unitaires
  `project_manifest_summary_and_aot_status` et `prefs_roundtrip` (aller-retour
  `proj=`, y compris valeur vide) ; capture de contrôle
  `SFCRECOMP_UI_START=projects` sur ROM locale hors dépôt avec projet
  compatible (badges `Actuel`/`Compatible`, pied de page compact avec
  `P Projet`).
- **UI — recompilation en arrière-plan et file d'attente (2027-01-01)** :
  fermer la modale pipeline (`X`/`Échap`) masque le job sans l'annuler
  (badge d'en-tête cliquable `AOT xx%` / `AOT xx% (+N)`, `R` sur la ROM en
  cours pour rouvrir) ; `R` sur une autre ROM pendant un job l'ajoute à la
  file (dédoublonnage, toast), enchaînement automatique à la fin du job
  courant avec écriture du journal par job ; `Annuler` reste coopératif et
  vide la file, `Fermer` sur job terminé enchaîne la file ; sous-titre de
  modale avec nom de ROM + file/prochain. Tests unitaires
  `recompile_queue_dedupes_and_formats_badge` et capture de contrôle
  `SFCRECOMP_UI_START=pipeline` sur ROMs synthétiques LoROM (2 ROMs, job
  terminé en 0,1 s, sous-titre et badge visibles).
- **UI — journal consultable (2027-01-01)** : modale `JOURNAL DE
  RECOMPILATION` ouverte par `J` ou clic sur `Statut AOT` quand le projet
  compilé de la ROM possède un `recompile.log` (titre/chemin, lignes
  colorées succès/erreur/annulation, défilement clavier + barre, fermeture
  `Échap`/`Entrée`/`J`/croix, plafond 2000 lignes) ; entrée `J Journal`
  ajoutée au pied de page seulement si un journal existe ; test unitaire
  `log_viewer_reads_and_bounds_recompile_log` (lecture, journal vide,
  troncature 2500→2000 lignes) et capture de contrôle
  `SFCRECOMP_UI_START=log`.
- **UI — shader GLSL et lancement C11 (2027-01-01)** : sélecteur `Shader
  GLSL` dans l'overlay F1 (onglet Vidéo, découverte récursive triée des
  `.glslp` sous `<config>/shaders/`, plafond 64, chargement à chaud,
  désactivation, persistance `shader=`, toast d'erreur sans perdre le shader
  précédent) ; test unitaire de découverte et captures de contrôle overlay
  `SFCRECOMP_UI_MENU_TAB=0 SFCRECOMP_UI_MENU_ROW=5` et page Réglages
  bibliothèque (`SFCRECOMP_UI_START=settings`) ; `Jouer` dans la
  bibliothèque attache le backend C11 compilé existant (repli interpréteur
  sinon) ; F9/rewind réappliquent la config widescreen/sprites de la session.
- **UI — refonte maquettes (2026-12-31)** : bibliothèque + inspecteur C11
  (badges C11/BSO/région, lignes Mapping/Checksum/Taille/Région/BSO/Patch/
  Statut AOT), overlay F1 en jeu à 5 onglets (Vidéo/Entrées/Audio/
  Recompilateur/Raccourcis, ports appliqués à chaud, mode sprites BSO,
  interrupteur audio, sauvegarde `settings.conf` avec `ws_sprites`/
  `audio_enabled`), modale Pipeline AOT (progression réelle par étape/fichier
  via `RecompileProgress`, télémétrie blocs/instructions/temps, logs,
  annulation coopérative, sortie `<config>/recompiled/<stem>-<hash>/`).
  Validation locale par captures SDL `dummy` (`SFCRECOMP_UI_SCREENSHOT`,
  `SFCRECOMP_UI_MENU_OPEN`, `SFCRECOMP_UI_START=settings|pipeline`) :
  bibliothèque 11 337 ROMs, ROM synthétique recompilée depuis l'UI
  (badges C11/Statut AOT mis à jour), overlay F1 onglets Vidéo/Entrées/
  Raccourcis ; test unitaire aller-retour `ws_sprites`/`audio_enabled` ;
  inspecteur à 9 lignes (CRC32, `DAT` local via `SFCRECOMP_DAT`, test
  unitaire `dat_label_matches_local_database`, capture locale avec un TSV
  synthétique) ; nouveau `.bso` créé en `o1 p1` et résumé des ratios
  décimaux (`W1609` → `16:9`, `bso_width_label` testé) ; aucune image tierce
  embarquée. Détails dans `docs/UI.md`.
- **Affichage `.bso` `o`/`p` (UI-2, 2027-01-01)** : le frontend applique
  `o` (recadrage 4+4 lignes → 216 lignes visibles, ou 231 si `SETINI.2` ;
  `o1` conserve 224/239 lignes) et `p` (PAR 8:7 ou pixels carrés) au ratio
  affiché quand un `.bso` est chargé ; canvas 16:9 rempli si le ratio est à
  ≤ 2,5 % (arrondi multiple de 8), sinon bandes centrées (ex. 21:9), cadre
  4:3 ajusté, mode `NATIF` en pixels carrés sans PAR ; sans `.bso`, cadrage
  historique inchangé. Tests unitaires :
  `bso_display_source_crops_active_area_and_overscan` (4:3/wide/hi-res,
  overscan matériel, `o0`/`o1`) et
  `bso_display_aspect_par_and_overscan` (16:9 rempli/`pillarbox`/letterbox,
  4:3 `p1`/`p0`, `NATIF`, tolérance 2,5 %). Validation locale par captures
  SDL `offscreen` + `SDL_Renderer` (ROMs/états locaux hors dépôt, aucun hash
  publié) : *Aladdin* (U) état local frame 2480 : wide `W48 o0 p0` →
  352×216 pillarboxé, `W48 o1 p1` → 352×224 plein 16:9 ; 4:3 `p1` → cadre
  4:3 rempli, `p0` → bandes dans le cadre ; *F-Zero* (E) : `W1609 o1 p1`
  plein 16:9 sans bandes (identique à l'affichage historique), `W1609 o0 p0`
  → 384×216 carré rempli en 16:9. Headless (`--dump-frame`, hashes) :
  framebuffer non recadré, dimensions/hex inchangés.
- **M5-D save states — intégration CLI/frontend (2026-12-31)** : `--load-state`
  / `--save-state` en headless et fenêtré (`run`), reprise comptée depuis
  l'état chargé (`--frames`), hashes repartant du run courant ; test CLI
  synthétique `state_cli::save_load_state_resumes_exact_frame_hashes` (save à
  la frame 4 → load → 2 frames = hashes exacts des frames 5–6 de la référence
  continue, état corrompu et mauvaise ROM refusés sans exécuter de frame) ;
  smoke fenêtré SDL `dummy` (save/load d'un état F-Zero 3,2 Mo, sortie état
  après reprise). Frontend : slots `1-5` + `F5`/`F9`
  (`<config>/states/<stem>-<hash>/slotN.state`, écriture atomique), rewind
  `F4` maintenu (tampon 16 snapshots × 6 frames par défaut, réglable
  `SFCRECOMP_REWIND_SLOTS`/`SFCRECOMP_REWIND_INTERVAL`), pause/avance frame
  `F8`/`F7`, toasts et pastille PAUSE, overlay F1 Raccourcis mis à jour ;
  `docs/SAVE-STATES.md` et `docs/UI.md` complétés.
- **M5-C1 (outils d'auteur, 2026-12-31)** : import WLA-DX `.sym`
  (`recompile --sym`, `symbols.json` : blocs exacts par mode + bloc englobant
  heuristique, erreurs de format explicites) ; trace PPU JSON Lines par frame
  (`run --headless --trace-ppu` : BGMODE/BGSC/HOFS/VOFS/OAM 9 bits/hash OAM/
  HDMAEN/dimensions) ; captures RGB24 par frame (`--dump-frames`) et
  `tools/frame-diff.py` (stdlib) ; `scan-camera` (recherche de variables
  caméra corrélées au scroll BG1 H/V avec script d'entrées et annotation
  `.sym`, y compris au format interne `--recompiled`) ; gates de scène dans les
  profils d'overrides (`gates` : `wram8`/`wram16`/`bgmode`, opérateurs
  eq/ne/lt/le/gt/ge, évaluation par frame côté runtime Rust, fail-closed,
  manifeste `overrides.gates`, priorité des kill-switches env).
  Tests : unitaires symboles, parse/validation des portes, évaluation des
  conditions ; CLI synthétique `scan-camera` (NMI incrémente WRAM $0010 et
  BG1 HOFS, candidat 16 bits `$7E:0010` avec symbole `CameraX`), trace PPU
  3 frames + 3 captures 256×239×3, mapping Reset/Mid, `.sym` malformé rejeté ;
  gates CLI synthétiques : porte vraie avec marge 48 → rendu modifié, porte
  fausse ou kill-switch env → hashes identiques à l'interpréteur
  (`docs/OUTILS-AUTEUR.md`, `docs/OVERRIDES.md`).
- **M5-C2 (overrides/hooks, 2026-12-31)** : profil JSON déclaratif lié à la
  ROM (FNV-1a 64, taille/SHA-256 optionnels), au format, au codegen et à
  l'ABI ; règles `insert_before`/`insert_after`/`replace` ancrées sur le C
  généré, marqueurs `SFC_OVERRIDE_*` (réapplication idempotente), écritures
  atomiques après validation complète (fail-loud : ancre absente/ambiguë,
  hash/version, profil étranger), helpers C injectés dans `sfc_overrides.h` ;
  kill-switches runtime `SFCRECOMP_WS=0` / `SFCRECOMP_WS_<FEATURE>=0` et marge
  `SFCRECOMP_WS_MARGIN` (défaut 0 = 4:3 strict) ; CLI `recompile --overrides`
  / `--no-overrides` + découverte `<rom>.overrides.json` ; tests unitaires
  (validation, idempotence, échecs sans écriture partielle, branche `else`
  native) et test CLI synthétique (marge 0 et kill-switches = hashes
  interpréteur, marge 48 avec hook = rendu modifié, mauvais hash/ancre
  rejetés) ; détails dans `docs/OVERRIDES.md`.
- **UI-1 (bibliothèque SDL3, 2026-12-31)** : sous-commande `library`,
  scan récursif virtualisé `.sfc`/`.smc` (dossiers persistés `library.conf`),
  recherche texte SDL3, filtres région/favoris, tri, panneau détails
  (`Cartridge`), page Réglages globaux, souris/clavier/manette, lancement
  jeu avec patch IPS/BPS + BSO + SRAM et retour bibliothèque sur Échap ;
  tests unitaires scan/filtres/préférences + smoke SDL `dummy`
  (`SFCRECOMP_UI_FRAMES=5`) sur les 11 337 ROMs GoodSNES sans crash ; détails
  et limites dans `docs/UI.md`.
- **M5-B (patchs/hashs, 2026-12-31)** : applicateurs IPS/BPS dans
  `sfcrecomp-core` (`rom_patch.rs`) avec contrôles CRC32 source/cible/patch,
  tailles/offsets bornés et retrait du header copier ; CRC32/SHA-1/SHA-256 et
  DAT No-Intro/Redump XML local (`hash_db.rs`), commandes CLI `--patch`,
  `--no-patch`, découverte `.bps`/`.ips` et `identify --dat` ; tests unitaires
  vecteurs connus + BPS 4 actions/RLE/erreurs CRC + IPS overwrite/RLE/extension
  + tests CLI synthétiques (patch explicite/auto/`--no-patch`, recompile patché
  et mismatch de manifeste, identify/DAT) ; validation locale sur ROMs
  GoodSNES extraites : empreintes et patchs IPS/BPS comparés à Python sur
  *ActRaiser* (USA/EUR/JAP), 200 ROMs GoodSNES en smoke headless 3 frames
  (200 OK, 0 échec).
- **M4** ✅ (2026-12-31) : `recompile` génère `bank_XX_N.c` + `dispatch.c`
  (table de hachage) + manifeste FNV-1a, compilation GCC/Clang/MSVC en
  bibliothèque dynamique (ABI v3), repli interpréteur pour WRAM/sauts
  indirects/opcodes non compilés ; test d'intégration CI Linux/Windows
  (MSVC) sur ROM LoROM synthétique (recompile → run, hashes identiques,
  mauvaise ROM rejetée, manifeste absent rejeté) ; **campagne 16/16 ROMs
  locales** : interpréteur = recompilé sur toutes les ROMs (Chrono 1200/1200,
  F-Zero 600/600, 14 autres 300/300 hashes identiques, 0 divergence) ; audio
  WAV interpréteur vs recompilé identique (MD5 *F-Zero* 300f) ; **passe
  UBSan** (`-fsanitize=undefined -fno-sanitize-recover=all`) sur ROM
  synthétique et *F-Zero* 120 frames (hashes identiques, zéro UB) ; smoke GUI
  SDL `dummy` avec backend recompilé OK ; gain mesuré *Aladdin* ~12 %,
  *Bahamut Lagoon* ~8 %, *F-Zero* ~3,5–5,7 %, RPG ~0–3 % (callbacks
  bus/PPU/APU partagés et repli WRAM).

# Roadmap — sfcrecomp

> Ordres de grandeur indicatifs pour un développement solo ; à ajuster selon le
> temps disponible. Chaque jalon a un **critère de sortie vérifiable** : on ne
> passe au suivant que lorsqu'il est atteint.

## Principes directeurs

1. **Exactitude d'abord, performance ensuite.** On mesure tout contre un émulateur
   de référence (Mesen2) : hash de framebuffer par frame, hash audio,
   traces CPU.
2. **Interpréteur d'abord, recompilation ensuite.** L'interpréteur 65816 est
   l'oracle de validation et restera le **chemin de repli obligatoire** de la
   recompilation (code copié en WRAM, code auto-modifiant, sauts indirects non
   résolus statiquement, données mêlées au code).
3. **État centralisé et sérialisable.** CPU, PPU, APU, mémoires, timers dans des
   structs sérialisables dès le départ → save states, rewind, déterminisme, tests
   différentiels sans dette technique.
4. **Frontière C/Rust = accès bus + points de synchro**, jamais par instruction ou
   par dot. Le C généré ne contient que le CPU ; tout le reste (bus, PPU, APU,
   timers, frontend) est en Rust.
5. **Rien de copyrighté dans le dépôt.** Pas de ROMs commerciales, pas de code C
   généré à partir de celles-ci, pas de firmware de coprocesseur. La CI tourne sur
   des ROMs homebrew et des tests libres.

## Vue d'ensemble

| Jalon | Thème | Durée indicative | Critère de sortie |
|-------|-------|------------------|-------------------|
| **M0** | Fondations, décisions, CI | 1–2 sem. | Squelette Cargo + CI Linux/Windows verte + ADR rédigés |
| **M1** | 65816 + bus + cartouche + CLI headless | 3–5 sem. | CPU validé instruction par instruction contre la référence |
| **M2** | PPU Rust + synchro + frontend SDL3 | 6–10 sem. | Premiers jeux du corpus jouables (image exacte, sans son) |
| **M3** | APU (SPC700 + S-DSP), audio, entrées, sauvegardes | 4–8 sem. | Les 16 ROMs du corpus jouables de bout en bout ; oracle maison fiable — ✅ 2026-12-31 |
| **M4** | Recompilateur 65816 → C11 v1 (hybride) | 6–10 sem. | Corpus identique interpréteur vs recompilé ; gain mesuré ; build MSVC — ✅ 2026-12-31 |
| **M5** | Outils, robustesse, confort | 8–12 sem. (continu) | Widescreen bsnes-hd/BSO, pipeline BPS/IPS + hashs, overrides par jeu, save states, debug, packaging |
| **M6** | Extension ludothèque (mappings, coprocesseurs) | long terme | Matrice de compatibilité mesurée sur DAT |
| **M7** | Recompilation à options (16:9 actif, mods, variantes) et export assembleur | long terme | Choix des options avant recompilation ; 16:9 actif vérifié scène par scène |

Total indicatif M0→M4 : ~6–9 mois. M5 et M6 s'étalent ensuite, en parallèle du
support au cas par cas.

**Statut (2027-01-01) :** M0–M4 livrés ; **M5 livré** (widescreen/BSO,
pipeline patches/DAT, overrides, profils 2D/C5, save states v5, UI-2/UI-3,
replays, cheats, viewers debug, désassembleur/breakpoints, packaging
Linux/Windows, quirks de précision) — restent la performance et les
finitions UI-4/macOS ; **M6 ouvert** avec **M6-A1 DSP-1 HLE livré**
(`0f2d755`), prochains coprocesseurs à planifier.
M3 apporte un S-DSP **audio PCM identique échantillon par échantillon à
MesenCE sur les 16 ROMs locales (1 200 frames) et 17 ROMs synthétiques**,
SRAM `.srm` persistante, horloge master/SPC, timers, ports et auto-joypad
alignés, ExHiROM/ExLoROM, souris/multitap/SuperScope cœur + frontend SDL,
checklist des 16 ROMs locales et ludothèque GoodSNES vérifiée (1 859/1 861
archives OK, 2 fichiers non-jeux <32 Ko rejetés proprement). M4 ajoute la
recompilation hybride 65816 → C11 (ABI v3, dispatch par table de hachage,
repli interpréteur), validée sur **16/16 ROMs locales** et par test CI
synthétique Linux/Windows (MSVC), avec passe UBSan du C généré (voir M4).

### Plan directeur (2027-01-02)

| Étape | Contenu | Terminé quand | État |
|---|---|---|---|
| 1. Filet de sécurité | Campagnes de parité et matrice de compatibilité (`tools/campagne.py`) | une commande donne un rapport par jeu | livré |
| 2. Famille DSP | µPD77C25 avec firmware utilisateur, puis HLE DSP-1 complet sans firmware | *Super Mario Kart* et *Pilotwings* jouables | livré |
| 3. Performance | LTO, PPU par portions de ligne, horloge par blocs, réveil différé de l'APU | recompilé au moins 25 % plus rapide | livré (×2,0 à ×2,7) |
| 4. SA-1 | second 65816 interprété, code SNES recompilé | *Super Mario RPG*, *Kirby Super Star* jouables | livré |
| 5. Version 0.2 | nouvelle interface (maquette validée le 2027-01-02) : police vectorielle, thèmes, bibliothèque, réglages, menu en jeu, premier lancement ; AppImage Linux avec SDL3 embarqué, migration des save states | installation, réglages et jeu sans terminal, Linux et Windows | en cours |
| 6. Version 0.3 | aperçus en direct, vérification automatique après compilation, variantes d'un projet C (M7-R1), export « Désassembler » (M7-D1) | deux variantes d'un jeu coexistent ; export réassemblé en ROM identique | à faire |
| 7. SuperFX | GSU interprété puis recompilé | *Star Fox*, *Yoshi's Island* jouables | à faire |
| 8. Petites puces | CX4, S-DD1, OBC-1, ST010, SPC7110 | un jeu validé par puce | à faire |
| 9. Mods | paquets, ordre, conflits (M7-R2) | mods compatibles activés, incompatibles refusés clairement | à faire |
| 10. 16:9 actif | analyse automatique, règles vérifiées une par une (M7-R3 à R6) | décor et objets réels dans les marges sur trois jeux locaux | à faire |
| 11. Version 1.0 | options de recompilation complètes, macOS | l'utilisateur choisit 16:9, mods et améliorations avant de recompiler | à faire |
| 12. Plus tard | Vulkan/`.slangp`, Satellaview | selon la demande | à faire |

Ce plan fixe les priorités ; les jalons M0 à M7 ci-dessous gardent le détail.

### Points d'arrêt récents (à relire rapidement)

- **2027-01-02 — version 0.2, étape 4** : page Recompilation (file d'attente,
  projet remplacé seulement s'il est complet) et fiche par jeu en cinq onglets
  (moteur, patch, ports, image et son, écran large, triches, sauvegardes,
  projet C) ; les anciennes fenêtres sont retirées. Suite : menu en jeu.
- **2027-01-02 — version 0.2, étape 3** : réglages complets en six catégories
  (touches et manettes, volume et délai, firmwares DSP, compilateur avec essai,
  taille de l'interface, rembobinage) — voir `docs/UI.md`. Suite : écran de
  recompilation, fiche par jeu, menu en jeu, premier lancement.
- **2027-01-02 — version 0.2, étape 2** : thèmes sombre et clair, nouvel écran
  Bibliothèque (filtres, récents, tri, ajout de dossier, fiche du jeu, choix du
  moteur, manette) — voir `docs/UI.md`.
- **2027-01-02 — version 0.2, étape 1** : texte vectoriel (Inter et Rubik
  embarquées, accents complets) et formes lissées dans toute l'interface — voir
  `docs/UI.md`.
- **2027-01-02 — SA-1** : puce complète, accès mémoire calés au cycle sur MesenCE
  (37 ROMs locales sur 39 identiques sur 600 images), jeux recompilables, save
  states v6. Les cartouches à pile et coprocesseur (*Super Mario Kart*, SA-1)
  sauvegardent enfin leur SRAM — voir `docs/SA1.md`.
- **2027-01-02 — performance** : interpréteur et recompilé 2,0 à 2,7 fois plus
  rapides, sortie et save states identiques bit à bit — voir
  `docs/PERFORMANCE.md`.
- **2027-01-02 — matrice de démarrage** : 3 031 titres passés, mapping corrigé
  pour trois jeux commerciaux (cartouches à port Satellaview, header `$32` sous
  4 Mio) — voir `docs/TESTING.md`.
- **2027-01-02 — DSP-1 sans firmware** : les 32 commandes réécrites, réponses
  identiques à celles d'un DSP-1B ; *Super Mario Kart* et *Pilotwings* jouables
  sans firmware, save states v5 — voir `docs/DSP1.md`.

- **2027-01-02 — DSP-1/2/3/4 avec firmware utilisateur** : interpréteur
  µPD77C25, 11 jeux sur 11 identiques à MesenCE (600 frames), save states v4,
  retour au moniteur IPL corrigé, `tools/campagne.py` — voir
  `docs/DSP-FIRMWARE.md`.

- **2027-01-01 — M5 fonctionnellement complet** :
  - affichage `.bso` `o`/`p`/ratio (`c87118f`), éditeur BSO + seuils par ligne
    (`a91cb91`, `4e5e2bc`), guide illustré `REGLAGES-BSO.md` (16 schémas) ;
  - UI-2/UI-3 : sélecteur shaders, journal de recompilation consultable
    (`55a70e9`), arrière-plan + file d'attente (`1188e4a`), CRC32 + DAT local
    (`ebbb981`), sélection manuelle de projet C11 (`39767f6`) ;
  - replays déterministes CLI + GUI F10/F12 (`9d1ea72`, `docs/REPLAY.md`) ;
  - cheats Game Genie / Pro Action Replay CLI + `<rom>.cheats` (`14da0e2`,
    `docs/CHEATS.md`) ;
  - viewers debug VRAM/OAM/CGRAM F6 (`ec04f13`, `docs/UI.md`) ;
  - désassembleur 65816 + breakpoints headless (`a8584a2`, `docs/DISASM.md`) ;
  - packaging Linux/Windows : `scripts/package-release.sh|.ps1`,
    `.github/workflows/release.yml`, `docs/PACKAGING.md`.
- **Qualité** : CI Linux + Windows/MSVC verte sur tous les commits jusqu'à
  `521a07a` ; `cargo fmt --check`, clippy `-D warnings` et tests workspace OK.
- **2027-01-01 nuit — M6-A1 DSP-1 HLE livré (`0f2d755`)** : détection
  cartouche header `$03..=$05` + surcharge `Coprocessor::Dsp1`, mappings
  LoROM petit/grand et HiROM des ports DR/SR, HLE déterministe des commandes
  mathématiques entières (multiply, inverse, triangle, radius/range/distance,
  rotations, polar) sans firmware/table propriétaire, fail-closed sur commande
  non couverte ; **save states v2** (discriminant coprocesseur + état DSP-1,
  v1 refusée explicitement) ; tests cœur/CLI CI (CI verte) — voir
  `docs/DSP1.md`.
- **Performance/profiling livré (2027-01-01)** : sous-commande
  `sfcrecomp bench` (`--frames/--warmup/--recompiled/--widescreen/--bso/
  --patch/--json`) : fps, ratio temps réel NTSC/PAL, moyenne/p50/p95/min/max
  par frame, sortie JSON ; tests CLI `bench_cli` ; docs `PERFORMANCE.md`.
- **Quirks de précision livrés (2027-01-01, `c821fef`)** : open bus CPU/PPU1/
  PPU2, latches H/V, prélecture VRAM, CGRAM/OAM, DMA/HDMA ; **save states v3**
  (v1/v2 refusées) — voir `docs/QUIRKS.md`.
- **Correctif de parité recompilé (2027-01-01)** : un bloc recompilé rend
  désormais la main en fin de frame, à la même instruction que l'interpréteur.
  Auparavant, hors NMI/IRQ, il débordait et les entrées de la frame suivante
  pouvaient rater l'auto-lecture des joypads (*Tales of Phantasia* : 42 frames
  divergentes sur 700 avec entrées). ABI v3 et C généré inchangés ; 16/16 ROMs
  locales identiques **avec entrées manette**.
- **En cours / prochain** : finitions UI-4 (HiDPI/icônes/dialogues natifs/macOS) et optimisations
  avancées ; prochains coprocesseurs selon le plan directeur (SuperFX, puis petites puces).
- **Reste M5** : finitions UI-4 et paquet macOS/SDL3 embarqué.

---

## M0 — Fondations (1–2 semaines) — ✅ terminé le 2026-12-30

**Objectif :** poser un cadre sain avant d'écrire du code d'émulation.

- Workspace Cargo :
  - `crates/sfcrecomp-core` : cœur matériel (cartouche, bus, CPU, PPU, APU, état).
  - `crates/sfcrecomp-cli` : binaire `sfcrecomp` (commandes `run`, `recompile`, `test`).
  - `crates/sfcrecomp-recomp` (créé en M4) : analyse + génération C.
  - `crates/sfcrecomp-frontend` (créé en M2) : SDL3 (vidéo, audio, input).
- **ADR** (docs/adr/) à rédiger maintenant :
  1. Découpage des responsabilités Rust/C et ABI C (en-tête généré via `cbindgen`, pas d'unwind à travers FFI, `panic = "abort"`).
  2. Modèle de synchro : unité de temps (master cycles), rattrapage PPU/APU, polling des interruptions aux frontières de blocs.
  3. Layout de l'état et format de sérialisation (save states).
  4. Génération C : C11 portable, GCC/Clang/MSVC, pas de `computed goto` obligatoire ; découpage par banque ; règles anti-UB.
  5. Licence MIT et règle « zéro ROM dans le dépôt ».
- Outillage de validation : installer Mesen2 et écrire le harnais de comparaison
  (mode headless : dump hash frame par frame + hash audio + trace CPU).
  - **Mesen2 = oracle de référence** (exactitude, debugger, scripting pour
    automatiser les captures).
  - **Snes9x / ares restent optionnels** (smoke tests rapides, second avis ponctuel,
    comparaison de performances) et ne font pas partie de la chaîne de validation.
    Snes9x est plus léger mais moins précis sur la synchro CPU/PPU/APU, les quirks
    PPU, l'open bus et les coprocesseurs : jamais utilisé comme référence
    d'exactitude. La vitesse du harnais se règle par le mode headless et l'avance
    déterministe (sans rendu, sans vsync), pas en dégradant l'oracle.
- ROMs de test libres : tests 65816 (SingleStepTests / blargg), 240p Test Suite,
  homebrew LibSFX, quelques démos.
- CI GitHub Actions : `fmt`, `clippy`, `test`, build Linux + Windows (MSVC),
  cache cargo.

**Sortie :** `cargo test` et CI verts sur un squelette vide, ADR relues, harnais de
comparaison documenté.

## M1 — Cœur 65816, bus, cartouche (3–5 semaines)

**Objectif :** un CPU 65816 juste, exécutable en headless.

- Chargeur de cartouche : détection header copier 512 octets, LoROM/HiROM,
  tailles/miroirs, SRAM, extraction des vecteurs (reset, NMI, IRQ, BRK).
- Bus mémoire : WRAM 128 Ko + miroirs, ROM LoROM/HiROM, registres I/O (stubs),
  open bus, `$4202/$4203` mul/div, timers (basiques), mémoire `$7E/$7F`.
- Interpréteur 65816 complet : mode natif et mode émulation, M/X 8/16 bits,
  adressages, BCD (ADC/SBC), `WAI`/`STP`, `BRK`/`COP`, NMI/IRQ/RTI, cycles exacts,
  pénalités de page/direct page.
- Tests : suite 65816 libre + comparaison de traces avec Mesen2 sur homebrew.

**Sortie :** trace CPU identique à la référence sur les suites de tests ; une ROM
de test s'exécute jusqu'à son point d'arrêt attendu en headless.

## M2 — PPU en Rust, synchro, SDL3 (6–10 semaines) — ✅ sortie atteinte le 2026-12-31

**Livré :** PPU Rust dot-level (BG modes 0–7 dont Mode 7, sprites avec limite
32/34 slivers et rotation de priorité OAM, fenêtres, color math, mosaic avec
compteur vertical, brightness, overscan) ; synchro master clock, DRAM refresh,
ligne 240 raccourcie, alignement power-on CPU/PPU ; DMA/HDMA 8 canaux avec
coûts/alignements Mesen ; NMI/VBlank/RDNMI et timers IRQ H/V ; SPC700 + ARAM +
moniteur IPL sans ROM propriétaire cadencé au cycle SPC, ports/latences et
timers alignés sur MesenCE ; frontend SDL3 dynamique (clavier, frame pacing
NTSC/PAL, vsync). Validation : F-Zero 160/160 frames identiques à Mesen2,
8 jeux locaux 120/120 (dont Chrono Trigger, FF6 et Aladdin 300/300), 29/29 ROMs
snes-test-roms à 120 frames ; SingleStepTests 65816 (5 080 400 cas) et SPC700
(256 000 cas) 0 échec.

**Finitions M2 livrées (2026-12-31) :** sortie **512×478** en hi-res
(`SETINI.8`), modes 5/6 et entrelacement (sinon 256×239), échantillonnage des
deux demi-pixels des modes 5/6 via le cache de prélecture (mosaïque, h-scroll,
tuiles 16 px), pseudo-hi-res en mode 1–4, color math hi-res fidèle à Mesen
(écran principal/secondaire, couleur fixe si subscreen absent, halve, clip et
prevent par fenêtre, brillance), double tampon et `SendFrame` de Mesen
(préservation du champ entrelacé, bandes noires effacées après le hash de fin
de trame), bascules hi-res/interlace en cours de trame (`ConvertToHiRes`),
priorités OBJ du mode 6, lignes 263/313 en entrelacement NTSC/PAL, overscan
entrelacé, et validation d'offset-per-tile (modes 2/4/6, y compris hi-res et
entrelacé). Validation différentielle MesenCE sur scènes synthétiques couvrant
modes 0–7, sprites, fenêtres, color math, mosaïque, brightness, PAL/NTSC,
bascules mi-trame et intermédiaires de double tampon : toutes les frames
identiques. Côté M3, la comparaison PCM audio et les sauvegardes SRAM ont été
livrées le 2026-12-31 (voir section M3).

**Objectif :** image exacte, premier jeu jouable.

- PPU dans `sfcrecomp-core` :
  - étapes : rendu scanline puis dot-level ; le CPU/HDMA rattrape le PPU avant
    chaque écriture de registre PPU (effets mid-scanline).
  - BG modes 0–7 (dont Mode 7 et offset-per-tile), sprites (limites, priorités,
    évaluation), CGRAM/VRAM/OAM + latches et buffer de lecture, fenêtres, color
    math, mosaic, brightness, pseudo-hi-res, interlace, overscan.
  - VBlank/forced blank, NMI, IRQ H/V, open bus PPU.
- DMA/HDMA 8 canaux avec vol de cycles et timing correct.
- Frontend SDL3 : fenêtre + texture, rendu 256×224 (et extensions hi-res),
  clavier, frame pacing (NTSC 60,0988 Hz / PAL 50 Hz), vsync, mode headless
  réutilisant le même code.
- Validation : 240p Test Suite ; comparaison frame par frame à Mesen2 sur homebrew ;
  puis les jeux du corpus : boot → titre → première scène jouable.

**Sortie :** au moins un jeu commercial du corpus est jouable au clavier (sans son)
avec un framebuffer conforme à la référence sur les scènes testées.

## M3 — APU, audio, entrées, sauvegardes (4–8 semaines) — ✅ terminé le 2026-12-31

**Objectif :** compléter le matériel pour que le corpus tourne de bout en bout ;
c'est l'oracle maison qui servira de vérité en M4.

- SPC700 : interpréteur complet, 64 Ko ARAM, timers, DSP registers, ports
  `$2140–$217F` avec handshake fidèle (source classique de blocage au boot).
- S-DSP : BRR, ADSR, écho/FIR, bruit, pitch modulation, interpolation gaussienne.
- Audio SDL3 : 32 040 Hz → 48 kHz, ring buffer, synchro A/V sans dérive (rate control).
- Entrées : auto-joypad read, manettes/clavier via SDL3, souris, multitap, SuperScope.
- SRAM persistante, FastROM/SlowROM, PAL/NTSC, réinitialisation propre.
- Validation : les 16 ROMs du corpus jouables de bout en bout (vidéo + audio +
  sauvegarde) ; comparaison audio et vidéo avec Mesen2.

**Livré au 2026-12-31 :**
- S-DSP réécrit selon le pipeline Mesen (32 micro-étapes/échantillon à
  32 040 Hz, BRR, ADSR/GAIN, Gauss, pitch modulation, bruit, écho/FIR) ;
  **PCM bit-exact** vs MesenCE sur les 16 ROMs locales (300 frames chacune),
  et 17/17 ROMs synthétiques audio ; vidéo 15/16 à 300/300 (*Final Fantasy
  IV* 299/300, frame 1 transitoire connue).
- Horloge master NTSC 21 477 270 Hz (PAL 21 281 370 Hz), SPC 1 025 280 Hz,
  timers SPC (allumage `$0F`, remise à zéro à la lecture, cibles), visibilité
  des ports CPU→SPC et écritures SPC alignées au cycle ; lectures
  ports/timers de `CBNE`/`BBS`/`BBC`/`DBNZ` au cycle d'accès réel (corrige
  *The Lion King*) ; correction de l'horloge qui a éliminé les dérives audio
  résiduelles.
- SRAM persistante `.srm` (lecture au démarrage, écriture sur modification,
  uniquement cartouches batterie, `SFCRECOMP_NO_SRAM=1`) + tests unitaires
  et test d'intégration CLI sur ROM synthétique (1 → 2 → 3).
- WAV `--dump-audio` à 32 040 Hz (en-tête et libellé), flux SDL3 réglé sur
  32 040 Hz ; SingleStepTests SPC700 256 000 cas, 0 échec.
- Entrées : auto-joypad Mesen (planning, strobe, bit busy `$4212.0`,
  `$4218-$421F`), lecture série `$4016/$4017`, `$4213`, latch `$4201.7`,
  effacement des directions opposées au clavier/manette ; protocoles souris
  SNES, multitap (4 manettes, sélection WRIO) et SuperScope côté cœur/API avec
  tests unitaires.
- Cartouches : **ExHiROM** et **ExLoROM** (détection + mapping), mapping SRAM
  HiROM/ExHiROM/LoROM aligné Mesen ; *Tales of Phantasia* 48 Mbit corrigé.
- SRAM réelle : `.srm` de *Tales of Phantasia* et *Ys IV* identiques octet
  pour octet à MesenCE après 300 frames.
- Ludothèque GoodSNES 2.04 : 1 861 archives testées (60 frames headless),
  1 859 OK sans panic/timeout, 2 fichiers non-jeux <32 Ko rejetés proprement.
- Non-régression : snes-test-roms 29/29 (120 frames), Chrono 300/300, F-Zero
  160/160, les 16 ROMs locales 300 frames (audio 16/16, vidéo 15/16 + FF4
  frame 1 transitoire).

- **Intégration SDL des périphériques** : `--port1/--port2
  standard|mouse|multitap|superscope|none`, jusqu'à 8 manettes SDL, souris
  relative pour la souris SNES, position souris mappée au framebuffer et
  boutons pour le SuperScope, multitap 4 manettes par port ; smoke tests
  fenêtrés avec pilotes SDL `dummy` (2/5/30 frames, toutes combinaisons).
- **Audio SDL3** : file `VecDeque` sans perte, seuil ~64 ms, régulation douce
  `SDL_SetAudioStreamFrequencyRatio` (0,985–1,015), buffer cœur toujours vidé
  même sans périphérique audio.
- **Fidélité CPU/APU longue durée** : cycles internes `IdleOrRead` de Mesen
  (lecture factice au PC si NMI/IRQ en attente ; XBA, STP, opcodes Imp/Acc) et
  ordre exact des Idle sur les opérations de pile ; ces corrections ont
  supprimé les décalages de phase CPU↔SPC et les écritures PPU mid-scanline
  décalées de 2 clocks (*Aladdin*, *Ys III*, *Ys IV*).
- **Validation finale M3 (1 200 frames par ROM locale, MesenCE 2.2.1)** :
  **16/16 audio PCM identiques** (639 671 échantillons NTSC ou 768 670 PAL) ;
  **vidéo 15/16 à 1 200/1 200** (*Final Fantasy IV* : 1 199/1 200, seule la
  frame 1 transitoire d'init PPU diffère) ; **SRAM identique** pour tous les
  titres concernés (*F-Zero* 511 octets, *Final Fantasy IV* 1 octet, *Tales of
  Phantasia* 12 octets, *Ys III* 71 octets, *Ys IV* 64 octets non nuls) ;
  **snes-test-roms 29/29** (120 frames) ; **SingleStepTests SPC700 256 000
  cas** et **65816 512 fichiers / 5 080 400 cas, 0 échec** ; smoke GoodSNES
  1 859/1 861 archives OK.
- **Harnais audio** : `tools/compare-audio.py` (stdlib) compare deux WAV PCM16
  échantillon par échantillon ; la capture PCM de référence reste un harnais
  local lié à `MesenCore.so` (non versionné, aucune ROM dans le dépôt).

**Sortie M3 :** ✅ atteinte — checklist des 16 ROMs locales remplie
(démarrage/titre/début de jeu sur 1 200 frames différentielles, audio PCM
bit-exact, sauvegardes `.srm` identiques à MesenCE), aucun crash, oracle
maison fiable pour M4. Seule limite connue non bloquante : frame 1 transitoire
de *Final Fantasy IV* et harnais de capture PCM audio non versionné.

## M4 — Recompilateur 65816 → C11 v1 (6–10 semaines) — ✅ terminé le 2026-12-31

**Objectif :** le cœur du projet — générer du C natif pour le code 65816, avec
repli interpréteur transparent.

- Analyse statique :
  - points d'entrée : reset, vecteurs NMI/IRQ/BRK/COP, cibles directes
    `JSR`/`JMP`/`JML`, retours de `RTS`/`RTL` (pile simulée), tables de saut
    (`JMP (abs)`, `JMP (abs,X)`, `JSR (abs,X)`).
  - CFG par banque, propagation des modes M/X par dataflow, détection
    code/données, zones non résolues.
- Génération C11 :
  - une fonction par bloc de base (ou par point d'entrée), état CPU en struct,
    registres 16 bits explicites, zéro UB (non signé, masques, pas d'aliasing).
  - chaque instruction comptabilise ses cycles ; interruption/NMI/IRQ vérifiées
    aux frontières de blocs ; appels runtime : `sfc_read8/16`, `sfc_write8/16`,
    `sfc_sync(cycles)`, `sfc_take_interrupt()`.
  - un fichier `.c`/`.h` par banque + manifeste (adresse ROM → fonction, cycles),
    compilable GCC/Clang/MSVC.
- Repli interpréteur : tout PC non couvert (WRAM, code auto-modifiant, cible
  indirecte inconnue) est exécuté par l'interpréteur jusqu'à retomber sur une
  entrée recompilée. Choix explicite, pas un échec.
- Intégration : `sfcrecomp recompile rom.sfc -o build/` ; compilation des objets C
  via `cc`, liaison au binaire Rust ; build Linux + Windows CI.
- Validation : pour chaque ROM du corpus, le chemin recompilé produit **les mêmes
  hashes frame/audio** que l'interpréteur ; comparaison de vitesse ; tests MSVC.

**Livré au 2026-12-31 :**
- crate `sfcrecomp-recomp` : analyse CFG par racines reset/NMI/IRQ/BRK/COP,
  propagation des modes M/X/E, suivi de pile PHP/PLP pour les modes restaurés,
  scan borné des tables `JMP/JSR (abs,X)` avec plafond de nœuds ; génération
  `bank_XX_N.c` (512 blocs/fichier), `dispatch.c` à table de hachage et
  manifeste JSON (FNV-1a ROM, ABI v3) ;
- helpers C11 65816 (opcodes/cycles/BCD/interruptions), ABI `SfcRuntimeApi`
  v3 avec pointeurs NMI/IRQ et flag I, callbacks bus `read8`/`write8`/
  `idle_cycle`/`boundary` sans synchronisation par accès ; compilation
  `cc`/`clang`/MSVC (`SFCRECOMP_CC`, `SFCRECOMP_JOBS` max 4), chargement
  `libloading` ;
- CLI `sfcrecomp recompile rom -o DIR` et `run --recompiled DIR` (headless +
  GUI), repli interpréteur transparent pour WRAM/sauts indirects/opcodes non
  compilés, rejet clair des ROM/manifestes incompatibles ;
- validation : test d'intégration CI Linux/Windows (MSVC) sur ROM LoROM
  synthétique (recompile → exécution → hashes identiques → mauvaise ROM et
  manifeste absent rejetés) ; **campagne 16/16 ROMs locales** : interpréteur =
  recompilé sur toutes les ROMs (*Chrono Trigger* 1200/1200, *F-Zero* 600/600,
  14 autres 300/300, 0 divergence) ; audio WAV interpréteur vs recompilé
  identique (MD5 *F-Zero* 300 frames) ;
- performance : *Aladdin* ~12 %, *Bahamut Lagoon* ~8 %, *F-Zero* ~3,5–5,7 %
  (600 frames), RPG ~0–3 % (callbacks bus/PPU/APU partagés ~89 % du temps C,
  repli WRAM ~8 % des instructions sur Chrono) ; compilation C ~6 s à ~2 min
  selon la ROM (4 jobs, `SFCRECOMP_JOBS`) ;
- passe UBSan du C généré : ROM synthétique + *F-Zero* 120 frames, 0 UB,
  hashes identiques ; smoke GUI SDL `dummy` avec `--recompiled` OK ;
- limites : couverture statique partielle (repli interpréteur obligatoire pour
  WRAM/sauts indirects inconnus/opcodes non compilés) ; gain limité par le
  cœur bus/PPU/APU partagé ; optimisation des blocs C et extension des
  overrides laissées à M5.

**Sortie M4 :** ✅ atteinte — les 16 ROMs locales tournent via le chemin
recompilé avec des résultats identiques à l'interpréteur ; gain mesuré et
documenté ; build Linux/GCC + Windows/MSVC validé en CI ; passe UBSan OK.

## M5 — Outils, robustesse, confort (8–12 semaines, puis continu)

> Découpage issu de `docs/RECHERCHE-WIDESCREEN-16-9.md` : pas de patch ASM
> universel ; le 16:9 complet combine (1) PPU/BSO à parité bsnes-hd,
> (2) pipeline ROM BPS/IPS + identité/hashs, (3) overrides/hooks par jeu sur
> le C généré, avec repli 4:3 fail-closed. La priorité est donnée à ces trois
> blocs ; les autres outils M5 s'y greffent.

### M5-A — Parité PPU widescreen / bsnes-hd (P0–P1, ~11–17 j)

| ID | Tâche | Prio | Effort | Critère de sortie |
|----|-------|------|--------|-------------------|
| A1 | `WidescreenConfig` par ROM/profil + parseur/sérialiseur `.bso` (découverte `<rom>.bso`, réglages F1, CLI, valeurs `w`, `s`, `W`, `b/B/c/C`, `m`, `i`, `I`, `S`, `p`, `o`) | P0 | 1–2 j | clés documentées, défauts Mode 7 + 4:3 sans config, tests parse/round-trip/fixtures |
| A2 | Géométrie variable : largeur/ratio (`W` 48/64/96/112/128 ou 16:9/2:1/21:9/24:9), PAR/overscan, framebuffer max 512×224 (hi-res 1024×448), marqueurs de debug des marges | P0 | 2–3 j | 4:3 bit-identique à marge 0 ; tests dimensions/bornes/overscan |
| A3 | Sprites dans les marges : modes `safe` (débord partiel), `unsafe` (entièrement en marge), `clip`, `none` ; OAM X 9 bits ; option budget scanline étendu ; priorité OAM/color math | P0 | 2–3 j | tests synthétiques safe/unsafe/clip/none + non-régression 4:3 |
| A4 | Configuration par couche BG : `on`/`off`/`autoHor`/`autoHor&Ver`/`crop`/`cropAuto`/`disable`, seuils par ligne (`<N`/`>N`), modes 0–6 + Mode 7, mode `all` expérimental | P1 | 3–4 j | tests par mode/couche/ligne/crop ; plus de rebouclage non demandé ; fallback backdrop |
| A5 | Fenêtres/color math : `ignore window` (`none`/`outside`/`outside&always`/`all`), x de repli `I` réglable, stretch windowing `S2` (`f(x)=2x−128`) | P1 | 2–3 j | tests fenêtres/HDMA/color math ; F-Zero/FF VI scenarios synthétiques |
| A6 | Validation widescreen : captures/diffs par frame, comparaison locale bsnes-hd (pas MesenCE), tests synthétiques couche par couche, budget de performance | P1 | 2 j | suite unitaire + captures de référence ; 4:3 bit-identique ; pas de régression audio/IPS |

**M5-A livré au 2026-12-31 (A1–A6)** :
- **A1** `WidescreenConfig`, parseur/sérialiseur `.bso`, découverte `<rom>.bso`, CLI `--bso` ;
- **A3** sprites dans les marges (`safe`/`unsafe`/`clip`), OAM X 9 bits, buffers
  512 dots (marge max 128), `safe` exclut x=256 (micro-divergence assumée) ;
- **A4** politiques BG par couche (`w1/All`, `autoHor`, `autoHor&Ver`, `crop`,
  `cropAuto`, `disable`, seuils `<N`/`>N`, repli backdrop), Mode 7 par défaut
  inchangé ;
- **A5** fenêtres/color math dans les marges à sémantique bsnes-hd
  (`ignore_window` `none`/`outside`/`outside&always`/`all`, repli `fallback_x`
  `I`, stretch `S2` `f(x)=2x−128`, above/below séparés, basse et haute
  résolution, fenêtres HDMA par ligne) ; le centre garde ses fenêtres natives,
  seul le smoke custom `w1s1W48b0B0c0C0` diffère (évaluation au pixel natif le
  plus proche au lieu de 128 en marge : sémantique bsnes-hd voulue) ;
- **A2** géométrie variable `WidescreenConfig::margin()` (colonnes multiples de
  8 ou ratios `WWWH` avec `p`/`o`), framebuffers jusqu'à 1024×478, largeur
  `256+2m`/`512+4m`, marqueurs `m` (lignes pointillées / assombrissement dans
  les marges), clés `p`/`o` exposées et documentées ; marge 0 = géométrie native
  256×239/512×478 exacte ;
- **A6** (commit `66305b7`) : driver synthétique `render_frame_reference`
  (11 hashes de référence : bg, obj safe/unsafe, win + color math + S2/Outside,
  marker W=128, mode7), test 4:3 hostile bit-identique, budget perf synthétique
  informatif (large 48 ~1,39×, large 128 ~1,91× vs natif), 4:3 bit-identique
  et non-régression audio/IPS ; la comparaison pixel à pixel avec bsnes-hd
  reste locale (binaire externe non embarqué). Frame 1 : corrigée depuis pour
  être étendue dès le lancement (voir `run_headless`/frontend : `set_widescreen`
  avant `reset`, test CI `widescreen_is_active_from_first_frame`). Affichage
  des clés `.bso` `o`/`p`/ratio livré depuis (commit `c87118f`) : recadrage
  216/224 lignes, PAR 8:7 ou pixels carrés, bandes centrées hors 16:9 ;
  l'overlay F1 garde trois modes d'aspect génériques et l'édition fine passe
  par l'éditeur BSO de la bibliothèque (guide illustré `REGLAGES-BSO.md`).

### M5-B — Pipeline ROM BPS/IPS + base de hashs (P0–P1, ~5–7 j)

| ID | Tâche | Prio | Effort | Critère de sortie |
|----|-------|------|--------|-------------------|
| B1 | Applicateurs IPS/BPS (en mémoire et CLI `--patch`/auto-découverte `.ips`/`.bps`), vérification tailles/CRC32/SHA-256 BPS, écriture atomique, refus propres | P0 | 2 j | fixtures libres IPS/BPS valides, corrompues, mauvaises sources rejetées |
| B2 | Base d'identité/hashs ROM : CRC32/SHA-1/SHA-256/taille, lookup DAT local fourni par l'utilisateur (No-Intro/Redump, jamais embarqué sans licence), titre/région/révision/profil, heuristiques de secours | P1 | 2 j | lookup + fallback testés sans ROM commerciale dans le dépôt |
| B3 | Intégration `recompile`/runtime/BSO : manifeste sur ROM patchée, erreur explicite de hash si `--recompiled` ne correspond plus, profil + BSO associés au ROM patché | P1 | 1–2 j | patch → recompile → run OK ; mismatch de hash clair |
| B4 | Tests CLI/CI et règle zéro ROM/patch tiers dans le dépôt | P1 | 1 j | CI verte sur fixtures synthétiques/libres |

**M5-B livré (2026-12-31)** : `rom_patch.rs` (IPS/BPS + CRC32 + découverte),
`hash_db.rs` (CRC32/SHA-1/SHA-256, DAT XML/TSV local), CLI `--patch`,
`--no-patch` et `identify --dat` ; intégration `run`/`recompile` (manifeste sur
ROM patchée, mismatch refusé) ; tests unitaires/CLI CI et validation locale
GoodSNES (*ActRaiser* IPS/BPS vs Python, 200 ROMs smoke OK).

### M5-C — Outils d'auteur + overrides/hooks par jeu (P1–P2, ~12–20 j + profils)

> **M5-C1 livré (2026-12-31)** : import de symboles WLA-DX `.sym` et
> cartographie vers les blocs C (`symbols.json`), trace PPU JSONL par frame
> (`--trace-ppu`), captures RGB24 par frame (`--dump-frames`) et
> `tools/frame-diff.py`, recherche de variables caméra (`scan-camera`, BG1
> H/V, WRAM 8/16 bits, script d'entrées, annotation `.sym`) et gates de scène
> déclaratives (`gates` dans les profils d'overrides : WRAM 8/16 bits + mode BG,
> évaluées par frame côté runtime, fail-closed, compatibles kill-switches) —
> voir `docs/OUTILS-AUTEUR.md` et `docs/OVERRIDES.md`.
>
> **M5-C3 livré (2026-12-31, commit `3d71f9c`)** : `docs/PATTERNS-WIDESCREEN.md`
> (checklist P1–P16 adaptée sfcrecomp, tableau clés BSO ↔ patterns, workflow,
> checklist par profil) et profil pilote Mode 7 F-Zero (recette `.bso`
> `w2s0W48`, aucun override requis, validé localement : centre 256×224
> identique sur 119/119 frames comparables, hashes 4:3/wide déterministes,
> aucun hash/ROM/profil commercial dans le dépôt). C4 (profil 2D BG 64 tuiles)
> et C5 (shadow tilemap) restent à faire.
>
> **M5-C4 livré (2026-12-31, commit `c9a76e1`)** : premier profil 2D
> BG 64 tuiles sur *Aladdin* local hors dépôt (centre 256×224 wide vs 4:3 :
> 0 diff sur 100/100 frames, wide recompilé+profil = interpréteur 100/100,
> portes fail-closed, test PPU bornes 64 tuiles) — voir
> `docs/PROFIL-2D-PILOTE.md`. Suivi CLI/frontend (2027-01-01) :
> `run --headless --input`, réapplication `.bso`/`--widescreen` après
> `--load-state`, clé de porte canonique `bg_mode` (alias `bgmode` accepté).
>
> **M5-C5 livré — option B (2027-01-01, commits `634d8be`/`22a3fa6`)** :
> fournisseur optionnel de tuiles monde côté PPU (`WorldTileProvider`,
> interrogé uniquement dans les marges élargies, modes 0/1/3 tuiles 8×8,
> repli fail-closed sinon anneau VRAM/backdrop, marge 0 bit-identique et
> zéro appel) + pont runtime recompilé local (`c5_shadow`, symboles
> `sfc_c5_world_tile`/`sfc_c5_reset_state`, kill-switch
> `SFCRECOMP_WS_C5_SHADOW=0`) ; 9 tests PPU synthétiques ; validation locale
> *Aladdin* : scène `[48,207]` 100/100 frames identiques, hors fenêtre
> frame 2740 (scroll 352) colonnes valides remplies sans rebouclage et trous
> en backdrop, 4:3 et boot 2580 frames bit-identiques, déterminisme et coût
> borné. Limites : contrat local (`c5_shadow` hors dépôt), grille statique,
> pas de persistance shadow en save state — voir
> `docs/C5-SHADOW-TILEMAP.md`.
>
> **M5-C2 livré (2026-12-31)** : framework d'overrides/hooks déclaratif
> (`overrides.rs`, `docs/OVERRIDES.md`) — profil JSON par hash ROM/versions
> codegen/ABI, règles `insert_before`/`insert_after`/`replace` ancrées sur le
> C généré, marqueurs idempotents, fail-loud transactionnel, kill-switches
> runtime par fonctionnalité, marge 0 = 4:3 bit-identique, tests synthétiques
> CI Linux/Windows ; marge des hooks synchronisée sur `Ppu::frame_margin()`
> (M5-A2, `SFCRECOMP_WS_MARGIN` pour figer). C3, C4 et C5 ont été livrés
> depuis (voir les notes ci-dessus et `C5-SHADOW-TILEMAP.md`).
>
> **Découverte codegen étendue (2027-01-01, commits `83bec4d`/`4e0f8a6`)** :
> découverte des routines 2D appelées par tâches inline `JSL` (`TSC ; TCD`),
> tables indexées `$FFFF` et ROM directe (Aladdin 1303 → 5121 blocs), puis
> scan étendu validé des tables `JMP/JSR (abs,X)` (64 → 256 entrées, écart
> `0x1000` → `0x8000`, 40 trous consécutifs max, validation de la première
> instruction cible) et extension des tables de waits au-delà de 128 mots ;
> `CODEGEN_VERSION` inchangé, blocs legacy identiques, non-régression
> Aladdin/F-Zero/Lion King — voir `docs/CODEGEN-TABLES.md`.

| ID | Tâche | Prio | Effort | Critère de sortie |
|----|-------|------|--------|-------------------|
| C1 | Outils d'auteur : import symboles `.sym` (WLA-DX), mapping ROM→C généré, trace PPU (`BGMODE/BGSC/HOFS/VOFS/OAM/HDMAEN`), captures/diffs par frame, recherche variables caméra, gates de scène | P1 | 4–6 j | un profil de scène peut être capturé/diagnostiqué sans debugger externe |
| C2 | Framework d'overrides/hooks : règles déclaratives par hash ROM/profil appliquées au C généré (idempotent, fail-loud, versionné avec le codegen/ABI), ancrages motifs/symboles, kill-switches runtime, `marge=0` bit-identique | P1 | 4–6 j | réapplication idempotente, échec si ancre absente, tests 4:3 bit-identique |
| C3 | Guide/checklist des patterns P1–P16 (culling/spawn symétriques, OAM bit 9, staging, HUD, fenêtres HDMA, 4:3 fail-closed) et profil pilote Mode 7 (*F-Zero* déjà présent) | P2 | 2–3 j | checklist relue + profil F-Zero BSO/override validé |
| C4 | Premier profil 2D (BG 64 tuiles, jeu hors traductions FR ou overrides par motifs) : caméra/culling/spawn/OAM/HUD/fenêtres, budget sprites | P2 | 5–10 j | scène étendue sans pop/rebouclage, repli 4:3 hors scènes prouvées |
| C5 | R&D shadow tilemap monde (BG streamés 32 tuiles, style DKC1Recomp) : prototype isolé, sans engagement de couverture | P3 (M6 si non concluant) | 3–5 j | prototype documenté, critères perf/fail-closed |

### M5-D — Reste des outils et confort (existant, ~4–6 sem.)

> **Correctif PPU Mode 7 mixte (2027-01-01)** : en `w2`, une trame Mode 7
> qui mélange des lignes non-Mode 7 (HDMA, ex. *F-Zero*) étend ces lignes
> selon `b/B/c/C` ; les menus non-Mode 7 restent natifs. Rebouclage des
> cartes 64 tuiles statiques en trame Mode 7 mixte. Recette F-Zero :
> `w2s0W1609S0i0I0o1p1b1B1c2C3m0` (centre 0 diff, marges course/virages
> remplies, menus natifs).
>
> **UI-2/UI-3 (2027-01-01, livré sauf finitions UI-4)** : sélecteur de
> shaders GLSL dans
> l'overlay F1 (onglet Vidéo, presets sous `<config>/shaders/`) et la page
> Réglages, éditeur `.bso` par jeu dans la bibliothèque (touche `E`/clic
> `BSO Widescreen`, clés `w/W/s/b/B/c/C/i/I/S/o/p/m`, sauvegarde canonique),
> journal de recompilation persistant (`recompile.log` dans le dossier du
> projet), lancement automatique du backend C11 depuis `Jouer` s'il existe pour la
> ROM (repli interpréteur), conservation de la config widescreen/sprites au
> chargement d'état F9 et au rembobinage F4, effet d'affichage des clés `.bso`
> `o`/`p`/ratio (recadrage overscan 216/224 lignes, PAR 8:7 ou pixels carrés,
> bandes centrées pour les ratios ≠ 16:9), inspecteur CRC32 + DAT local
> (`SFCRECOMP_DAT`), nouveau profil BSO en `o1 p1`, journal de recompilation
> consultable depuis la bibliothèque (`J`/clic Statut AOT), recompilation en
> arrière-plan + file d'attente (`R` sur une autre ROM, badge AOT cliquable),
> sélection manuelle de projet C11 (`P`, persistance `library.conf`), guide
> BSO illustré (16 illustrations) et inspecteur CRC32/DAT (voir aussi
> `docs/UI.md`).

> **M5-D save states livré (2026-12-31)** : cœur (`5f33ec9`, `docs/SAVE-STATES.md`)
> + intégration CLI/frontend : `--save-state`/`--load-state`, slots `1-5`
> `F5`/`F9`, rewind `F4` (tampon circulaire réglable), pause/avance frame
> `F8`/`F7`, toasts et overlay Raccourcis ; tests cœur (rejeu déterministe
> hashes+audio), CLI (`state_cli`) et smoke fenêtré. Scripts d'entrées
> outillés (`run --headless --input/--input-file`, commentaires `#`),
> validation locale recompiled+save state sur *Aladdin* (reprise 4:3 → wide
> 100/100 hashes identiques). **Replays déterministes livrés (2027-01-01)** :
> format `.replay` (état initial optionnel + entrées frame par frame), CLI
> `--replay-save`/`--replay-load` (hashes identiques validés en CI),
> enregistrement/lecture GUI `F10`/`F12` — voir [REPLAY.md](REPLAY.md).
> **Viewers debug VRAM/OAM/CGRAM livrés (2027-01-01, commit `ec04f13`)** :
> panneau F6 (snapshot PPU en lecture seule, tuiles 2/4/8bpp/Mode 7, OAM 128
> entrées + aperçu sprite, CGRAM 256 couleurs), test unitaire et captures
> locales — voir [UI.md](UI.md). **Cheats Game Genie / Pro Action Replay
> livrés (2027-01-01, commit `14da0e2`)** : module `cheats` du cœur (décodage
> GG, PAR écrit au début de trame, hooks bus, reset/save state), CLI
> `--cheat`/`--cheat-file` et découverte `<rom>.cheats` (CLI + bibliothèque),
> tests unitaires/bus/CLI — voir [CHEATS.md](CHEATS.md). **Désassembleur 65816
> et breakpoints livrés (2027-01-01, commit `a8584a2`)** : module cœur
> `disasm` pur/déterministe (256 opcodes, modes M/X/E, symboles WLA-DX,
> `.byte` fail-closed), CLI `disasm` (`--pc/--count/--native/--m16/--x16/
> --sym`), `run --headless --break ADDR24` (répétable, arrêt avant
> instruction, `--disasm-break N`), tests unitaires et CLI `disasm_cli` —
> voir [DISASM.md](DISASM.md). **Packaging Linux/Windows livré (2027-01-01)** :
> `scripts/package-release.sh` (tar.gz + sha256), `scripts/package-release.ps1`
> (zip + sha256), workflow `.github/workflows/release.yml` (artefacts manuels
> et release sur tag `v*`) — voir [PACKAGING.md](PACKAGING.md). Restent :
> finitions UI-4/macOS.

- Quirks de précision : livrés (`c821fef`), limites connues dans
  [QUIRKS.md](QUIRKS.md).
- Performance : outil `bench` et chemins rapides PPU/horloge/APU livrés ;
  restent des pistes (regroupement de blocs, accès ROM/WRAM directs depuis le
  C) et le budget de rendu 16:9 à documenter au cas par cas.
- Finitions UI-4 : HiDPI, icônes, boîtes de dialogue natives, paquet macOS et
  SDL3 embarqué (le packaging Linux/Windows et les paquets d'artefacts sont
  livrés).

> **Backend graphique OpenGL + shaders GLSL livré (2026-12-31)** : backend
> OpenGL 3.3 core chargé dynamiquement (`SDL_GL_*`) avec repli automatique
> `SDL_Renderer`, chargeur de presets RetroArch `.glslp` multi-passes (FBO,
> sRGB, LUT PNG via `libSDL3_image`, alias, `PassPrevN`, `#pragma parameter`,
> tailles source/original/viewport/absolute), activation par `run --shader`,
> `SFCRECOMP_SHADER`, `shader=` dans `settings.conf` ou sélecteur de
> l'overlay F1 (onglet Vidéo, presets sous `<config>/shaders/`), validé
> localement avec crt-royal externe (12 passes). Restent : buffers de
> feedback et presets `.slangp`.

- Backend graphique SDL_GPU/Vulkan/Metal (HDR, shaders Slang) en complément
  d'OpenGL/GLSL, en conservant `SDL_Renderer` en repli.

**Sortie M5 :** parité fonctionnelle PPU/BSO avec bsnes-hd (config par
ROM/couche, sprites/windows/largeur), pipeline BPS/IPS + base de hashs,
framework d'overrides idempotent/fail-loud avec au moins un profil Mode 7
(*F-Zero*) et un profil 2D BG 64 tuiles validés, 4:3 bit-identique garanti,
outil utilisable au quotidien.

## M6 — Extension de la ludothèque (long terme)

> **M6-A1 livré (2027-01-01, commit `0f2d755`)** : HLE déterministe du DSP-1
> côté cœur, sans firmware ni table propriétaire — détection cartouche
> (`rom_type` `$03..=$05` + surcharge explicite `Coprocessor::Dsp1`), mappings
> LoROM petit/grand (`$20-$3F`/`$60-$6F`) et HiROM (`$00-$1F`) des ports
> DR/SR, protocole hôte octet par octet (statut prêt `$80`, LSB d'abord,
> sentinelle de fin, synchronisation `$80`, fail-closed), commandes
> mathématiques entières (multiplication, inverse flottant, triangle CORDIC,
> radius/range/distance, rotations 2D/3D) ; **save states v2** (discriminant
> coprocesseur + état protocole, v1 refusée) ; tests CI synthétiques
> (`dsp1::tests`, `cartridge::tests`, `bus::tests`, `state::tests`) et
> non-régression des ROMs sans DSP-1 — voir `docs/DSP1.md`. Les variantes
> DSP-2/3/4 et les commandes non couvertes échouent explicitement tant
> qu'elles ne sont pas implémentées.

- Mappings exotiques : ExHiROM, cartouches à tailles/miroirs particuliers.
- Coprocesseurs, par ordre effort/valeur :
  1. DSP-1/2/3/4 (livrés ; DSP-1 aussi sans firmware),
  2. CX4, ST010/ST011, OBC-1, MSX,
  3. S-DD1, SPC7110 (décompression),
  4. SuperFX (GSU : véritable second CPU à interpréter puis recompiler),
  5. SA-1 (livré ; son propre programme reste interprété).
- Support des cas particuliers : Satellaview/BS-X, périphériques exotiques.
- Matrice de compatibilité générée automatiquement à partir d'un DAT (boot, en jeu,
  son, sauvegarde), publiée dans le dépôt sans ROMs.

**Sortie :** couverture mesurée et publiée ; chaque nouveau coprocesseur a ses tests
et sa validation contre la référence.

## M7 — Recompilation à options et export assembleur (vers la 1.0)

Avant de recompiler, l'utilisateur choisit le résultat : jeu d'origine, 16:9
actif, patch, mods, améliorations. Chaque combinaison est une variante distincte.
Conception, limites et critères détaillés :
[RECOMPILATION-OPTIONS.md](RECOMPILATION-OPTIONS.md).
Algorithme proposé pour le 16:9 actif, avec mesures :
[ALGORITHME-16-9-ACTIF.md](ALGORITHME-16-9-ACTIF.md).

- **R1** variantes ; **R2** mods ; **R3** observation et découpage en scènes ;
  **R4** 16:9 actif du décor ; **R5** 16:9 actif des objets ; **R6** campagne.
- **D1** export assembleur réassemblable à l'identique ; **D2** graphismes et sons
  non compressés.

**Sortie :** les options se choisissent dans l'interface ; chaque règle 16:9 est
vérifiée automatiquement et une scène non prouvée reste en 4:3 ; l'image
d'origine reste identique bit à bit.

---

## Sujets transverses

- **Tests :** chaque jalon ajoute ses tests ; les tests dépendant de ROMs
  commerciales restent locaux (cible Cargo ignorée en CI), seuls les tests
  homebrew/fixtures libres tournent en CI.
- **Déterminisme :** pas de thread APU non synchronisé ; toute parallélisation
  éventuelle doit être déterministe.
- **Performance :** ne pas optimiser avant M4 ; mesurer à chaque jalon (IPS/temps
  par frame, coût de la synchro).
- **Documentation :** ADR pour chaque décision structurante, notes de précision
  matérielle dans `docs/`.

## Risques principaux et parades

| Risque | Parade |
|--------|---------|
| Précision cycle/dot insuffisante (effets mid-scanline, HDMA) | Rendu rattrapé par le CPU à la dot, harnais de comparaison dès M2 |
| Blocage CPU↔APU (handshake des ports) | SPC700 lockstep avec le 65816 dès M3, pas de thread audio séparé |
| Recompilation statique incomplète (sauts indirects, code en RAM) | Architecture hybride avec repli interpréteur, validée par hashes |
| Code C généré cassé par l'optimiseur (UB) | Règles anti-UB, tests GCC/Clang/MSVC, comparaison interpréteur vs recompilé |
| Scope creep « toute la ludothèque » | Paliers M0→M4 d'abord ; coprocesseurs en M6 uniquement après M4 |
| Légalité | Aucune ROM/firmware/code généré dans le dépôt ; CI sur homebrew |

## M0 — fait (2026-12-30)

- [x] Workspace Cargo : `sfcrecomp-core`, `sfcrecomp-cli` (`run`, `recompile`, `test` en stubs).
- [x] ADR 0001–0005 rédigés (`docs/adr/`).
- [x] MesenCE 2.2.1 installé et configuré en headless (`~/Applications/Mesen2/Mesen`), mode `--testrunner` validé.
- [x] Harnais de hashes de frames : `tools/run-mesen-harness.sh` + `tools/mesen/hash_frames.lua` (FNV-1a 64, déterministe, testé sur ROM libre et ROM locale).
- [x] ROMs de test libres : `scripts/fetch-test-roms.sh` (snes-test-roms v20210217, SingleStepTests 65816 échantillon) ; téléchargées dans `tests/roms/` (ignoré).
- [x] CI GitHub Actions : fmt + clippy (Linux), tests Linux + Windows (MSVC).
- [x] Stratégie de tests documentée dans `docs/TESTING.md`.

## M1 — fait (2026-12-30)

- [x] Chargeur de cartouche : header copier 512 octets, LoROM/HiROM (heuristique de score sur header), titres, tailles/miroirs, SRAM, région NTSC/PAL, checksum, vecteurs reset.
- [x] Bus mémoire : WRAM 128 Ko + miroir, ROM, SRAM, open bus, registres I/O de base, mul/div, WMDATA/WMADD, stubs PPU/APU/DMA, VBlank/NMI périodique.
- [x] Interpréteur 65816 complet (modes natif/émulation, BCD, M/X, cycles exacts, signaux de bus, WAI/STP, MVN/MVP, sauts/indirects, IRQ/NMI).
- [x] Validation SingleStepTests/65816 : **512 fichiers, 5 080 400 cas, 0 échec** (état, RAM, trace de cycles et signaux `dpvremxl` comparés exactement) via `SFCRECOMP_RUN_CPU_TESTS=1`.
- [x] Machine `Snes` (CPU + bus + reset + livraison NMI aux frontières d'instructions, gestion WAI) et CLI `run --headless --frames N`.
- [x] Testé sur les ROMs libres `snes-test-roms` et les 16 ROMs locales (chargement, métadonnées, exécution headless sans crash).

**Limites connues M1 (prévues M2/M3) :** PPU/APU/DMA/timers sont des stubs (pas de rendu, pas d'audio, pas d'IRQ H/V) ; les ROMs commerciales ne sont pas encore jouables. ExHiROM et base de cartouches : M5–M6.

## M2 — fait (2026-12-31, limites de finition listées ci-dessus)

- [x] PPU Rust dot-level : BG 0–7, Mode 7 et EXTBG, sprites (limites 32/34 slivers, priorité OAM, rotation), CGRAM/VRAM/OAM, fenêtres, color math, mosaic, brightness, overscan, latchs et buffer de lecture.
- [x] Synchro CPU/PPU master clock, DRAM refresh, ligne 240 raccourcie, alignement power-on ; DMA/HDMA 8 canaux avec coûts/alignements Mesen ; NMI/VBlank/RDNMI et timers IRQ H/V ; WAI.
- [x] APU S-SMP/SPC700 (ARAM 64 Ko, table 256 opcodes validée cycles compris, timers à deux étages, ports) + moniteur IPL natif sans ROM propriétaire cadencé au cycle SPC ; S-DSP de base en place (complété en M3).
- [x] Frontend SDL3 chargé dynamiquement (`libSDL3.so.0`/`SDL3.dll`) : fenêtre 256×239×3 (texture recréée dynamiquement en 512×478 hi-res/entrelacé), vsync, clavier, frame pacing NTSC/PAL ; mode headless partageant le même cœur.
- [x] Harnais Mesen2 fiabilisé (`--snes.DisableFrameSkipping=true`, `RamPowerOnState=AllZeros`) et validé : F-Zero 160/160, 8 jeux locaux 120/120 (Chrono Trigger, FF6 et Aladdin 300/300), snes-test-roms 29/29 identiques sur 120 frames ; SingleStepTests 65816 (5 080 400 cas) et SPC700 (256 000 cas) OK.
- [x] Finitions M2 : hi-res/pseudo-hi-res 512×478, entrelacement NTSC/PAL et overscan (263/313 lignes), échantillonnage des modes 5/6 via le cache de prélecture, color math hi-res et bascules mi-trame, double tampon Mesen, priorités OBJ mode 6, offset-per-tile modes 2/4/6 validé (scènes synthétiques différentielles MesenCE toutes identiques).

## M3 — fait (2026-12-31)

- [x] S-DSP fidèle Mesen : pipeline 32 micro-étapes/échantillon (32 040 Hz), BRR/boucles, ADSR/GAIN, Gauss, pitch modulation, bruit, écho/FIR/feedback, mixage stéréo ; 16/16 ROMs locales 1 200 frames et 17/17 ROMs synthétiques bit-exact.
- [x] SPC700 + IPL natif sans ROM propriétaire, horloge 1 025 280 Hz, timers, ports CPU/SPC au cycle, `IdleOrRead` CPU aligné Mesen ; SingleStepTests SPC700 256 000 cas / 65816 5 080 400 cas, 0 échec.
- [x] SRAM persistante `.srm`, mappings SRAM LoROM/HiROM/ExHiROM/ExLoROM alignés Mesen, `.srm` réels identiques (F-Zero, FF IV, ToP, Ys III, Ys IV).
- [x] Entrées complètes : auto-joypad, série, souris SNES, multitap, SuperScope (cœur/API + frontend SDL `--port1/--port2`).
- [x] Audio SDL3 32 040 Hz → 48 kHz avec file sans perte et régulation douce du ratio.
- [x] Checklist 16 ROMs locales : 1 200 frames différentielles vidéo (15/16 à 1200/1200, FF IV 1199/1200) + audio 16/16 exact + SRAM identique ; snes-test-roms 29/29 ; GoodSNES 1 859/1 861 OK.
- [x] Docs M3 à jour, `tools/compare-audio.py` livré.

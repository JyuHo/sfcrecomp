# Interface graphique sfcrecomp (option A — UI maison SDL3)

*Refonte visuelle validée sur maquettes (bibliothèque + inspecteur C11, overlay
F1 en jeu, pipeline de recompilation AOT) — 2026-12-31.*

## Choix technique

**Option A** : UI immédiate écrite en Rust, rendue avec SDL3 chargé
dynamiquement comme le reste du frontend (aucune dépendance SDL à la
compilation, aucun toolkit C++/webview). La même fenêtre sert de bibliothèque,
de page de réglages, de session de jeu et d'hôte des modales (overlay F1,
pipeline AOT). Le rendu jeu/UI utilise désormais un **backend OpenGL 3.3 core**
chargé dynamiquement via `SDL_GL_*` (aucune dépendance à la compilation),
avec repli automatique sur `SDL_Renderer` (pilote `dummy`, CI, OpenGL
indisponible ou `SFCRECOMP_BACKEND=sdl`).

Le texte utilise deux polices libres embarquées, **Inter** et **Rubik** (SIL
OFL 1.1, voir `crates/sfcrecomp-frontend/assets/fonts/`), réduites aux
caractères latins : 82 Ko au total. Les glyphes sont calculés à leur taille
exacte en pixels puis gardés dans un atlas (module `text`) ; les arrondis,
traits et cercles sont lissés par un shader. Le repli `SDL_Renderer` garde le
texte lissé et dessine les arrondis par segments. Icônes et jaquettes de
cartouches sont dessinées par le programme, sans aucune image copyrightée.

## Fenêtre 1 — Bibliothèque

Écran refait pour la version 0.2 d'après la maquette validée le 2027-01-02
(modules `theme` et `library/home.rs`).

- **En-tête** : onglets `Bibliothèque` et `Réglages`, avancement de la
  recompilation en cours, état de la manette.
- **Filtres** (colonne de gauche, avec compteurs) : tous les jeux, récents,
  favoris, recompilés, écran large (un `.bso` existe), puis USA, Europe,
  Japon et autres. `Tab` passe au filtre suivant.
- **Ajouter un dossier** : ouvre le choix de dossier du système
  (`SDL_ShowOpenFolderDialog`). Les dossiers et fichiers liés sont suivis.
- **Grille** : sous-dossiers compris, seules les cartes visibles sont
  dessinées. Jaquettes dessinées par le programme, région, badge
  `Recompilé` ou `Interprété`, étoile des favoris. La molette fait défiler.
- **Tri** (bouton ou `T`) : nom, dernière partie, taille.
- **Fiche du jeu** : région, taille, mapping et puce ; `Jouer` ; choix du
  moteur `Recompilé` ou `Interpréteur` ; `Recompiler ce jeu` ; dernière
  partie, écran large, patch `.ips`/`.bps`, somme de contrôle, et nom du DAT
  local si `SFCRECOMP_DAT` est défini ; boutons `Écran large` (éditeur BSO)
  et `Projets C`. Une puce non émulée est signalée par son nom.
- **Manette** : `A` jouer, `X` écran large, `Y` favori, `L`/`R` filtres, `B`
  quitter. Le pied de page montre les touches de la manette ou du clavier.
- **Thème** : `Sombre` (défaut) ou `Clair`, clé `theme=sombre|clair` de
  `settings.conf`. Les fenêtres pas encore refaites (recompilation, projets,
  éditeur BSO, journal, F1) restent sombres dans les deux thèmes.
- Les parties récentes sont gardées dans `library.conf`
  (`recent=<date Unix>\t<rom>`).
- **Triches** : chargées depuis `<rom>.cheats` au lancement (ou `--cheat` /
  `--cheat-file` en CLI) ; pas encore d'édition/toggle dans l'overlay F1 ou la
  bibliothèque — voir [CHEATS.md](CHEATS.md).
- **Projets C11 (`P`)** : modale `PROJETS RECOMPILES` listant les projets de
  `<config>/recompiled/` (manifeste lu sans charger la bibliothèque) pour la
  ROM sélectionnée : `Automatique` (projet par défaut du pipeline ou
  interpréteur), `Interpréteur` (force le backend interpréteur), puis chaque
  projet avec titre, empreinte courte, nombre de blocs et badge
  `Compatible`/`Incompatible` (comparaison `rom_fnv1a64`/`rom_len` avec la ROM
  patchée). `↑`/`↓`/`PgUp`/`PgDn`/`Début`/`Fin`, `Entrée`/`Utiliser` applique,
  `Échap`/`Fermer`/croix annule ; un projet incompatible est refusé avec
  message. Le choix est persisté dans `library.conf` (`proj=<rom>\t<dossier>`,
  valeur vide = interpréteur) et `Jouer` attache ce projet (repli interpréteur
  avec avertissement si le chargement échoue). Le badge `Recompilé` des cartes
  et le choix du moteur dans la fiche suivent le projet effectif.
- **Journal de recompilation (`J`)**, disponible dès
  qu'un projet compilé possède un `recompile.log` : modale
  `JOURNAL DE RECOMPILATION` (titre, chemin du projet, lignes colorées
  succès/erreur/annulation, barre de défilement), `↑`/`↓` ligne par ligne,
  `PgUp`/`PgDn` page, `Début`/`Fin`, `Échap`/`Entrée`/`J` ou clic sur la
  croix pour fermer ; plafond 2000 dernières lignes lues. Le pied de page
  affiche `J Journal` uniquement si un journal existe pour la sélection.
- **Éditeur BSO (`E` ou bouton `Écran large`)** : voir aussi le guide
  illustré [REGLAGES-BSO.md](REGLAGES-BSO.md) (effet et exemples côte à côte
  de chaque clé). Modale d'édition du
  `.bso` de la ROM sélectionnée (créé videmment à côté de la ROM si absent) :
  mode `w` (désactivé / Mode 7 / toutes scènes), largeur/ratio `W` (natif,
  48/64/96/128 colonnes, ratios 2:1/16:9/21:9, valeur personnalisée
  conservée), sprites `s` (Safe/Unsafe/Clip), politiques BG1–4 `b/B/c/C`
  (Off/On/Auto H+V/Auto H/Crop/CropAuto/Désactivée), fenêtres marges `i`
  (None/Outside/Outside+always/All), repli `I` (pas de 8), stretch `S`,
  overscan `o`, PAR `p`, marqueur `m` (Off, lignes/assombri alpha 1–10).
  Un nouveau profil (aucun `.bso` existant) démarre en Mode 7, `W=48`,
  `o=1`, `p=1` (352×224 en PAR 8:7, plein cadre 16:9). Le résumé de la fiche
  affiche correctement les ratios décimaux (`W1609` → `16:9`, `W2109` →
  `21:9`, `W403` → `4:3`).
  Aperçu du `.bso` canonique en pied de modale ; `Entrée`/`Enregistrer`
  écrit le fichier (format canonique `w s W S i I o p b B c C m`, les
  clés inconnues/commentaires du fichier d'origine ne sont pas conservés),
  `Échap`/`Annuler` ferme sans écrire, la fiche se rafraîchit après
  enregistrement.
- **Recherche/filtres** : la saisie filtre par sous-chaîne insensible à la
  casse/aux accents. Cliquer dans le champ (ou taper directement, sauf si le
  premier caractère est un raccourci `F`/`S`/`T`) active la recherche ;
  `Retour arrière` efface, `Échap` vide puis quitte. `Tab` cycle les filtres.
- **Lancement d'un jeu** : `Entrée`, double-clic sur une carte ou clic sur
  `Jouer` ; patch `.bps`/`.ips`, `.bso` et fichier de triches `<rom>.cheats`
  (formats Game Genie / Pro Action Replay, voir [CHEATS.md](CHEATS.md))
  découverts automatiquement, SRAM `.srm` persistée, retour bibliothèque sur
  `Échap` (la fermeture de fenêtre quitte l'application).
- **Réglages** : touche `S` ou onglet `Réglages`, voir ci-dessous.

## Page Réglages

Six catégories à gauche, une ligne par réglage à droite
(`library/settings_page.rs`). Tout est enregistré aussitôt dans
`settings.conf`.

| Catégorie | Réglages |
|---|---|
| **Image** | format d'écran, filtre, shader, résolution de rendu, taille de la fenêtre, plein écran, synchronisation verticale, images par seconde ; aperçu du format et du filtre |
| **Son** | activation, volume, délai (32, 64 ou 128 ms), coupure en arrière-plan |
| **Manettes** | périphérique de chaque port, touches du clavier, boutons de manette et raccourcis, retour aux touches par défaut |
| **Jeux et fichiers** | dossiers de jeux, fichiers des puces DSP (copiés dans `<config>/firmware/` après contrôle de leur taille), dossier de configuration, base de noms DAT |
| **Recompilation** | compilateur C détecté ou choisi, essai réel de compilation, optimisation (`-O1`, `-O2`, `-O3`), compilations en parallèle |
| **Général** | thème, taille de l'interface (100, 115, 130 %), durée du rembobinage (aucun, 10 s, 30 s) |

- **Clavier** : `Tab` change de catégorie, `↑`/`↓` de ligne, `←`/`→` modifie,
  `Entrée` valide, `Échap` revient. **Manette** : `L`/`R`, croix, `A`, `B`.
  Ces menus gardent toujours les touches par défaut.
- **Changer une touche** : valider la case puis appuyer. `Échap`, un clic ou
  dix secondes d'attente annulent. Une touche n'a qu'un usage : l'ancienne
  fonction est libérée et un message le signale.
- Seules les touches modifiées sont écrites, par position physique :
  `touche.B=26,29`, `manette.L=9,68` (64 et plus : axes), `raccourci.menu=58`.
- `SFCRECOMP_CC`, `SFCRECOMP_JOBS`, `SFCRECOMP_DAT` et
  `SFCRECOMP_REWIND_SLOTS`/`_INTERVAL` gardent la priorité sur ces réglages.
- Sous Windows, seul MSVC est utilisé : le choix du compilateur et le nombre
  de compilations en parallèle n'y sont pas proposés.

## Fenêtre 2 — Overlay Réglages en jeu (F1)

Overlay translucide par-dessus l'image du jeu (le jeu continue derrière),
panneau centré avec en-tête `Réglages (F1)`, fermeture `X` et 5 onglets :

| Onglet | Contrôles |
|---|---|
| **Vidéo** | Résolution interne 16:9 (720p / 1080p / 1440p / 4K UHD), Filtre d'image (Nearest / Linéaire / Scanlines CRT), Format d'écran (16:9 Actif 352×224 / 4:3 Natif / Natif 256×239), Mode Sprites BSO (Safe / Unsafe / Clip), Afficher IPS / Télémétrie (interrupteur), Shader GLSL (Aucun / presets `.glslp` sous `<config>/shaders/`) |
| **Entrées** | Choix gardé dans `settings.conf`. Entrée Port 1 et Port 2 : Manette Standard (XInput), Souris SNES, Multitap (4 manettes), SuperScope, Aucun — appliqué immédiatement en jeu (`set_port_device`) |
| **Audio** | Sortie audio (interrupteur, mute immédiat), fréquence S-DSP 32 040 Hz, tampon audio (volume et délai : page Réglages) |
| **Recompilateur** | Backend (Interpréteur + C11), ABI cible v3, optimisation C11 -O2 |
| **Raccourcis** | F1/F6 (réglages / viewers debug), F2/F3, F4 (rewind), F5/F9 (sauver/charger slot 1-5), F7/F8 (frame suivante/pause), F10/F12 (replay), F11/Échap, boutons SNES |

Navigation : `Tab` change d'onglet, `↑/↓` choisit une ligne, `←/→` modifie la
valeur, `Entrée` applique et ferme, `Échap`/`F1` ferme ; souris : clic sur les
onglets, segments, interrupteurs, flèches des listes et boutons
`[Échap] Fermer` / `[Entrée] Appliquer`. Les réglages sont sauvegardés dans
`settings.conf` (`ws_sprites=0|1|2`, `audio_enabled=0|1`). Le mode Sprites BSO
modifie la configuration widescreen du PPU à chaud (sans perdre les autres clés
du `.bso`).

## Fenêtre 3 — Pipeline de recompilation AOT (65816 → C11)

Le bouton `Recompiler (C11)` (ou `R`) lance la recompilation en arrière-plan
(thread dédié, l'interface reste réactive) et ouvre la modale :

- **Progression réelle** : `sfcrecomp-recomp` expose
  `RecompileProgress { percent, step, detail, blocks, instructions }` ; le
  callback est appelé à l'analyse CFG, à la génération C11 par banque, à chaque
  fichier C compilé (progression par fichier dans les chunks parallèles), à la
  liaison puis à la fin. Barre de progression dégradée + ligne de détail.
- **Étapes** cochées/actives/en attente : Analyse CFG 65816 (N blocs de base),
  Génération C11 par banque (LoROM / HiROM), Compilation C -O2
  (`libsfc_game.so` / `sfc_game.dll`), Liaison et vérification, Chargement
  dynamique (dlopen).
- **Télémétrie** : blocs C11 traduits, instructions C11, temps écoulé réel
  (mis à jour pendant la compilation), optimisations `C11 -O2` / `ABI v3`.
- **Logs** : bouton `Voir les logs` / `Masquer les logs` (journal des étapes,
  erreurs et résultat), également persisté dans
  `<config>/recompiled/<nom_rom>-<hash>/recompile.log` à la fin de chaque
  tentative (succès, échec ou annulation) ; le chemin est rappelé en fin de
  journal.
- **Arrière-plan, file d'attente et annulation** : fermer la modale
  (`X`/`Échap`) pendant une compilation la masque **sans l'annuler** ; le job
  continue et un badge `AOT xx%` (ou `AOT xx% (+N)` avec N jobs en attente)
  apparaît dans l'en-tête, cliquable pour rouvrir la modale (ou `R` sur la ROM
  en cours). Pendant qu'un job tourne, `R` sur une autre ROM l'ajoute à la
  file (dédoublonnée, toast `Ajouté à la file : … (N en attente)`) ; à la fin
  du job courant, le journal est écrit, la fiche se rafraîchit et le job
  suivant démarre automatiquement en arrière-plan (`Recompilation en cours :
  …`). Le bouton `Annuler` positionne le drapeau `AtomicBool` coopératif
  (interruption entre fichiers/étapes), vide la file et ferme ; sur un job
  terminé, `Fermer`/`Entrée`/`X`/`Échap` ferment le résultat et enchaînent la
  file. La modale affiche le nom de la ROM compilée et, s'il y a lieu, la
  taille de la file et le prochain jeu. Après succès, la fiche se met à jour
  (`Statut AOT`, badge `C11`, journal consultable avec `J`).
- **Sortie** : `<config>/recompiled/<nom_rom>-<hash>/` (profil
  `<rom>.overrides.json` découvert et appliqué comme en CLI). Le bouton
  `Jouer` attache automatiquement le projet C11 compilé s'il existe pour la
  ROM (même dossier `<config>/recompiled/<stem>-<hash>/`), avec repli
  interpréteur et avertissement si le manifeste/la ROM ne correspond pas.

## Replays déterministes (F10 / F12)

- **F10** démarre/arrête l'enregistrement des entrées (deux manettes standard)
  au frame courant, avec capture d'un état initial `save_state` ; le fichier
  est écrit dans `<config>/replays/<stem>-<hash>/replay_<frame>.replay`
  (toast avec le chemin et le nombre de frames).
- **F12** rejoue le dernier replay enregistré dans la session : état initial
  restauré, `.bso`/aspect réappliqués, audio/rewind vidés, entrées
  clavier/manettes ignorées, arrêt automatique en fin de replay (ou `F12` pour
  interrompre). `F9`/rembobinage `F4`/chargement d'état arrêtent lecture et
  enregistrement.
- CLI headless : `run --headless --input … --replay-save PARTIE.replay` puis
  `run --headless --hash-frames --replay-load PARTIE.replay` (frames déduites
  du replay, `--load-state` embarqué dans le replay s'il est fourni à
  l'enregistrement). Format, règles et limites : [REPLAY.md](REPLAY.md).

## Fenêtre 4 — Viewers debug VRAM / OAM / CGRAM (F6)

La touche **F6** ouvre (ou ferme) un panneau de debug indépendant de l'overlay
F1, superposé au jeu qui continue à tourner ; les entrées de jeu et les
raccourcis d'état (`F4`/`F5`/`F7`/`F8`/`F9`, slots `1-5`) sont suspendus
pendant que le panneau est ouvert (`F11` reste actif, `Échap`/`F1`/`F6` ou la
croix ferment). L'en-tête affiche la frame courante et les registres PPU
(`BGMODE`, `TM`, `TS`, `INIDISP`, `OBSEL`, `SETINI`, marge). Un snapshot
VRAM/CGRAM/OAM est recopié à chaque frame uniquement quand le panneau est
ouvert — aucune modification du PPU ni des hashes.

- **Onglets** (`Tab` ou clic) : `VRAM`, `OAM`, `CGRAM`.
- **VRAM** : grille de 16×12 tuiles (192 par page, 16×16×3 px) lues dans la
  VRAM, palette CGRAM directe, avec cadre de sélection, mots VRAM de la tuile
  et dump hexadécimal. `↑↓←→` déplace la tuile (16 par ligne),
  `PgUp`/`PgDn` change de page de 192 tuiles ; les touches `1`/`2`/`3`/`4`
  choisissent le format : `2bpp planaire`, `4bpp planaire` (défaut),
  `8bpp planaire`, `8bpp linéaire Mode 7` (1 024 tuiles de 32 mots).
- **OAM** : tableau des 128 sprites (16 lignes visibles, défilement par la
  sélection) : `IDX`, `X9` (coordonnée 9 bits brute), `Y`, `TILE` (numéro 9
  bits, table 2 comprise), `PAL`, `PRI`, `TAILLE` (`OBSEL` + bit high OAM),
  `FLIP` (`H`/`V`/`HV`). Panneau de détail : coordonnées, tuile, palette,
  priorité, taille, miroirs, drapeaux et **aperçu du sprite sélectionné**
  décodé en 4bpp depuis la VRAM avec la palette OBJ `128 + 8×pal`, miroirs
  appliqués, table de noms/second banc `OBSEL` respectés. `↑↓←→`/`PgUp`/
  `PgDn` déplacent la sélection (±1 / ±16).
- **CGRAM** : grille 16×16 des 256 couleurs (BGR555 → RGB888), sélection
  `↑↓←→`/`PgUp`/`PgDn` (±1/±16/±64), panneau de détail : palette, entrée,
  mot BGR555, composantes RGB, hexadécimal et grand échantillon.
- Variables de contrôle pour captures : `SFCRECOMP_UI_DEBUG_PAGE=vram|oam|cgram`,
  `SFCRECOMP_UI_DEBUG_FORMAT=2bpp|4bpp|8bpp|mode7`,
  `SFCRECOMP_UI_DEBUG_SEL=N` (sélection initiale).

Limites : viewer en lecture seule (pas d'édition VRAM/OAM/CGRAM), aperçu
sprite limité au 4bpp OBJ standard, pas encore de vue tilemap/scroll ni de
désassembleur autour du PC. Pour les replays, limites : manettes standard
uniquement, dernier replay GUI en mémoire (pas de sélecteur de fichier
`.replay` dans la bibliothèque), pas de vérification de hashes intégrée au
fichier — voir [REPLAY.md](REPLAY.md).

## Backend graphique et shaders (GLSL multi-passes)

- **OpenGL 3.3 core (défaut)** : contexte créé via `SDL_GL_CreateContext`
  (attributs 3.3 + core profile), résolution des fonctions par
  `SDL_GL_GetProcAddress` (`gl.rs`). Le jeu, les rectangles/texte de l'UI et
  les captures passent par ce backend ; en cas d'échec (driver `dummy`, pas
  de GL 3.3), la fenêtre est recréée avec `SDL_Renderer` sans changer l'API
  du frontend. `SFCRECOMP_BACKEND=sdl` force le repli.
- **Presets RetroArch GLSL (`.glslp`)** : `shader.rs` lit le preset, résout
  les chemins relatifs, compile chaque passe en `#version 330 core` (avec
  `VERTEX`/`FRAGMENT` et `PARAMETER_UNIFORM`), gère :
  - passes multiples et FBO dédiés (format `RGBA8`, `GL_SRGB8_ALPHA8` +
    `GL_FRAMEBUFFER_SRGB` si `srgb_framebufferN = true`, filtrage
    `filter_linearN`, `texture_wrap_modeN`) ;
  - tailles `scale_typeN` / `scale_type_xN` / `scale_type_yN` : `source`
    (sortie de la passe précédente, ou image source pour la passe 0),
    `original`, `viewport` (zone de contenu finale), `absolute` ; la
    dernière passe rend toujours dans le viewport final ;
  - textures LUT (`textures = "a;b;..."`, PNG chargés via `libSDL3_image`
    dynamique + `SDL_ConvertSurface` RGBA32, `wrap_mode`, `linear`,
    `mipmap` avec `glGenerateMipmap`) ;
  - alias de passes (`aliasN`, uniformes `ALIAStexture`,
    `ALIAStexture_size`, `ALIASvideo_size`), `PassPrevNTexture`/
    `PassPrevNTextureSize`/`PassPrevNInputSize`, `TextureSize`/`InputSize`/
    `OutputSize`/`OriginalSize`/`OrigInputSize`/`FinalViewportSize` ;
  - paramètres `#pragma parameter nom "libellé" défaut min max pas`,
    surchargés par `parameters = "a;b"` + `a = "..."` du preset ;
  - quad plein écran `VertexCoord`/`COLOR`/`TexCoord` (attributs 0/1/2),
    `MVPMatrix` identité ; orientation haut/bas conservée entre passes et
    retournée uniquement à l'affichage final.
- **Activation** (précédence CLI > env > `settings.conf`) :
  - CLI : `sfcrecomp run --shader /chemin/vers/crt-royal.glslp rom.sfc`
    (échec explicite si le preset est introuvable/invalide ou si le backend
    OpenGL est inactif ; avertissement seulement en `--headless`) ;
  - env : `SFCRECOMP_SHADER=/chemin/vers/preset.glslp` (un échec avertit
    sans quitter) ;
  - `settings.conf` : `shader=shaders/crt-royal.glslp` (chemin relatif
    résolu par rapport au dossier du fichier de configuration) ;
  - **overlay F1, onglet Vidéo, ligne `Shader GLSL`** : cycle `Aucun` +
    presets `.glslp` découverts sous `<config>/shaders/` (parcours récursif
    trié, plafond 64, chemins relatifs `shaders/…` persistés dans
    `settings.conf`) ; chargement à chaud sur le backend OpenGL, toast de
    confirmation/erreur (en cas d'échec le shader précédent reste actif) ;
    un preset chargé par `--shader`/`SFCRECOMP_SHADER` hors dossier est
    proposé comme entrée `(actif)`. Sur backend SDL/dummy, le chargement
    échoue avec un toast explicite (aucun shader rendu).
- **crt-royal** : validé localement avec le dépôt externe du shader (12 passes
  + 6 LUT PNG, alias, `PassPrev6`/`PassPrev5`/`PassPrev3`, `#pragma`),
  rendu F-Zero titre et motif de test dans `/tmp` hors dépôt. Les shaders
  tiers (crt-royal est GPL) ne sont **pas embarqués** dans le dépôt : copier
  le dossier complet (le `.glslp` référence `../blurs/`), par exemple
  ```sh
  mkdir -p ~/.config/sfcrecomp/shaders
  cp -r /chemin/vers/royal_repo ~/.config/sfcrecomp/shaders/royal
  ```
  puis choisir `royal/crt/crt-royale` dans l'overlay F1 (Vidéo → `Shader
  GLSL`) ou la page Réglages, ou pointer `--shader`/`SFCRECOMP_SHADER` sur
  le `.glslp`.
- **Limites** : `mipmap_inputN` des passes ignoré (pas de mipmaps générées
  sur les FBO), pas de buffers de feedback (`feedbackN`/`PassFeedback`), pas
  de shaders Slang (`.slangp`), GLSL réécrit en 330 core (certains shaders
  GLES/legacy non portables), LUT PNG nécessite `libSDL3_image` à
  l'exécution. Sur backend SDL (CI/`dummy`/`SFCRECOMP_BACKEND=sdl`), le
  shader n'est pas rendu (filtre SDL classique) et `--shader` échoue
  explicitement.

## Utilisation

```sh
# Ouvre la bibliothèque et enregistre les dossiers dans library.conf
./target/release/sfcrecomp library /home/gamer/ROMs/snes_goodsnes

# Relance sans argument : réutilise les dossiers enregistrés
./target/release/sfcrecomp library
```

Contrôles bibliothèque : flèches / souris (sélection), `Entrée` ou double-clic
(lancer), `Tab` (filtre), taper pour rechercher, `F` (favori), `T` (tri),
`S` (réglages), `R` (recompiler la ROM sélectionnée), `Échap` (effacer la
recherche / quitter), `F11` (plein écran), manette (croix, `A`/`Start`,
`B`).

## Configuration et variables d'environnement

- `library.conf` (à côté de `settings.conf` dans
  `~/.config/sfcrecomp/`, `%APPDATA%\sfcrecomp\`,
  `~/Library/Application Support/sfcrecomp/`) : `dir=<chemin>`,
  `fav=<chemin>`, `proj=<chemin ROM>\t<dossier projet>` (valeur vide =
  interpréteur forcé pour cette ROM ; absence = projet automatique).
- `settings.conf` : réglages vidéo globaux + `ws_sprites` (0 safe, 1 unsafe,
  2 clip), `audio_enabled` (0/1) et `shader=<chemin .glslp>` optionnel
  (relatif au dossier de configuration).
- Save states en jeu : `<config>/states/<stem>-<hash>/slot1..5.state`
  (`1`..`5` sélectionne le slot, `F5` sauvegarde, `F9` charge, `F4` maintenu
  rembobine, `F7` avance d'une frame en pause, `F8` pause/reprend) ; voir
  [SAVE-STATES.md](SAVE-STATES.md). `SFCRECOMP_REWIND_SLOTS` (défaut 50, soit 10 s) et
  `SFCRECOMP_REWIND_INTERVAL` (défaut 12 frames) règlent le tampon de rewind.
- Projets recompilés UI : `<config>/recompiled/<stem>-<hash>/` ; ils peuvent
  être passés à `run --recompiled`.
- Variables de développement/test :
  - `SFCRECOMP_BACKEND=sdl` : force le repli `SDL_Renderer` (par défaut
    OpenGL 3.3 core) ;
  - `SFCRECOMP_SHADER=/chemin.glslp` : preset de shader chargé au démarrage
    (comme `--shader`) ;
  - `SFCRECOMP_DAT=/chemin/base.dat` : DAT local No-Intro/Redump XML ou TSV
    pour la ligne `DAT` de l'inspecteur (jamais embarqué dans le dépôt ;
    chargé une fois au démarrage de la bibliothèque, ROM lue à la sélection) ;
  - `SFCRECOMP_UI_REPLAY_LOAD=/chemin.replay` : démarre la session en
    lecture du replay (état initial restauré, entrées rejouées) ;
  - `SFCRECOMP_UI_REPLAY_SAVE=/chemin.replay` : démarre un enregistrement de
    replay automatique au lancement et l'écrit à la sortie de la session ;
  - `SFCRECOMP_UI_MENU_TAB=0`, `SFCRECOMP_UI_MENU_ROW=5` : capture de
    l'overlay Vidéo avec la ligne `Shader GLSL` sélectionnée ;
  - `SFCRECOMP_UI_FRAMES=N` : arrêt après N rafraîchissements (smoke SDL
    `dummy`) ;
  - `SFCRECOMP_UI_SCREENSHOT=/chemin.bmp` et
    `SFCRECOMP_UI_SCREENSHOT_FRAME=N` (défaut 2) : capture BMP du tampon
    (via `SDL_RenderReadPixels`/`SDL_SaveBMP`, symboles optionnels) pour la
    bibliothèque et pour la session de jeu/overlay ;
  - `SFCRECOMP_UI_START=settings[:0-5]|pipeline|bso|log|projects` : démarre sur la
    page Réglages, ouvre le pipeline et lance la recompilation, ouvre
    l'éditeur BSO, le journal de recompilation ou la modale des projets C11
    de la première ROM sélectionnée (captures de contrôle) ;
  - `SFCRECOMP_UI_MENU_OPEN=1`, `SFCRECOMP_UI_MENU_TAB=0..4`,
    `SFCRECOMP_UI_MENU_ROW=N` : ouvre l'overlay F1 sur un onglet/ligne donnés
    (captures de contrôle) ;
  - `SFCRECOMP_UI_CLICKS="x,y;x,y"` : rejoue des clics dans la bibliothèque,
    en pixels de la fenêtre, un toutes les trois images.
- `SFCRECOMP_UI_FRAMES` et les captures ne sont pas nécessaires en usage
  normal.

## Architecture

- `crates/sfcrecomp-frontend/src/library.rs` : peintre vectoriel immédiat
  (`Ui` : rectangles arrondis, dégradés, cercles/anneaux, polygones, texte), icônes, cartouche procédurale, état de la
  bibliothèque, inspecteur C11, overlay F1, modale pipeline, scan/filtres/
  préférences, lancement de jeu.
- `crates/sfcrecomp-frontend/src/lib.rs` : fenêtre, sélection du backend
  OpenGL/SDL, texture de jeu, polices vectorielles, réglages,
  audio, entrées, boucle de jeu, hotkeys/overlay, capture optionnelle.
- `crates/sfcrecomp-frontend/src/text.rs` : polices embarquées, mesure, césure et
  atlas de glyphes.
- `crates/sfcrecomp-frontend/src/gl.rs` : backend OpenGL 3.3 core dynamique
  (programmes rectangle/texture, upload BGRA de la frame, rendu UI, capture
  BMP).
- `crates/sfcrecomp-frontend/src/shader.rs` : parseur/chargeur de presets
  RetroArch `.glslp`, LUT PNG, compilation GLSL 330 core, graphe de passes
  FBO et uniformes RetroArch.
- `crates/sfcrecomp-recomp/src/compile.rs` : API de progression/annulation
  (`RecompileProgress`, `recompile_cart_with_*_and_progress`).
- CLI : sous-commande `sfcrecomp library [DIRS]…`.

## Découpage / état

| Phase | Contenu | État |
|---|---|---|
| UI-1 | Bibliothèque virtualisée, scan/import dossier, recherche/filtres/tri/favoris, réglages globaux, lancement jeu, souris/clavier/manette | ✅ |
| Refonte maquettes | Bibliothèque + inspecteur C11 (badges, BSO/Patch/AOT), overlay F1 5 onglets, modale Pipeline AOT | ✅ |
| UI-2 | Éditeur graphique par jeu des `.bso` (couches BG/sprites/fenêtres/largeur), patch/DAT dans la fiche, modes d'image avancés | partiel (overlay vidéo/entrées/audio/sprites/shader + inspecteur + éditeur BSO complet + affichage `o`/`p`/ratio du `.bso`) |
| UI-3 | Assistant Recompilation complet : file, lancement du backend recompilé, diagnostics, DAT local, logs persistants | ✅ (pipeline + progression/logs/annulation, arrière-plan + file, journal consultable, DAT local, sélection manuelle de projet C11) |
| UI-4 | Finitions HiDPI, icônes, retours visuels, packaging Linux/Windows/macOS (SDL3 embarqué), tests manuels | à faire |

## Limites actuelles

- Pas encore de sélecteur de dossier natif SDL3 (`SDL_ShowOpenFileDialog`) :
  ajout des dossiers par la CLI `library DIR` (dossiers persistés).
- Le bouton `Jouer` utilise le backend C11 compilé s'il existe pour la ROM
  (sinon l'interpréteur) ; le chemin CLI `run --recompiled <dir>` reste
  disponible pour forcer un projet précis. La sélection manuelle (`P`) liste
  les projets présents sous `<config>/recompiled/` (pas encore de parcours
  arbitraire du disque sans boîte de dialogue native).
- Pas de jaquettes téléchargées, de tri par date ni de section « Récents » ;
  les visuels de cartouches sont générés procéduralement.
- Les réglages par jeu restent portés par les fichiers `.bso`/`.overrides.json` :
  l'éditeur graphique BSO couvre toutes les clés `w s W S i I o p b B c C m`
  (y compris les seuils par ligne standard), mais les overrides JSON ne sont
  pas encore éditables dans l'UI.
- **Affichage et `.bso`** : quand un `.bso` est chargé, `o=0` recadre 4 lignes
  en haut et 4 en bas de la zone active (216 lignes ; 231 si `SETINI.2`),
  `o=1` conserve toutes les lignes actives ; `p=1` applique le PAR 8:7,
  `p=0` laisse des pixels carrés. En mode `16:9`, l'image remplit le canvas si
  son ratio est à ≤ 2,5 % du 16:9 et ajoute sinon des bandes centrées (ex.
  ratio 21:9) ; en mode `4:3`, elle est ajustée dans le cadre 4:3 ; en
  `NATIF`, les pixels sont carrés (`p` ignoré). Sans `.bso`, le cadrage
  historique est conservé. L'overlay F1 propose les trois modes d'aspect
  génériques (16:9/4:3/natif) ; le ratio/PAR/overscan fins se règlent par le
  `.bso` (éditeur bibliothèque). Le framebuffer headless et les hashes ne
  sont jamais recadrés.
- Overlay F1 : navigation clavier/souris (pas encore de navigation manette
  dédiée dans l'overlay).
- Shaders : sélection via CLI `--shader`, `SFCRECOMP_SHADER`,
  `settings.conf` (`shader=`), l'overlay F1 (onglet Vidéo, ligne
  `Shader GLSL`) ou la page Réglages de la bibliothèque (mêmes presets sous
  `<config>/shaders/`) ; pas de `.slangp` ni de buffers de feedback.
- Save states/rewind : pas de sélection de slot graphique dans l'overlay
  (raccourcis clavier + toasts) ; tampon de rewind en RAM non compressé
  (~3,2 Mo par snapshot) ; validation avec un vrai backend recompilé en
  CLI/frontend restant à faire.
- HiDPI : mise à l'échelle globale par facteur `hauteur/734` (coordonnées
  logiques) ; finitions en UI-4.

# Patterns widescreen P1–P16 et profil pilote F-Zero (M5-C3)

*Guide/checklist adapté à `sfcrecomp` — 2026-12-31.*

Ce document transpose la checklist des 16 invariants widescreen issus de
l'expérience des recompilations SNES (référence : `WIDESCREEN_PATTERNS.md` du
projet `snesrecomp` / Mega Man X) aux leviers **réellement disponibles dans
`sfcrecomp`** :

- le **PPU + `.bso`** (`WidescreenConfig`, voir
  [RECHERCHE-WIDESCREEN-16-9.md](RECHERCHE-WIDESCREEN-16-9.md) §3.1 et
  `crates/sfcrecomp-core/src/widescreen.rs`) : géométrie, sprites, couches BG,
  fenêtres/color math, marqueurs ;
- le **framework d'overrides JSON** sur le C généré ([OVERRIDES.md](OVERRIDES.md)) :
  règles déclaratives ancrées (`insert_before`/`insert_after`/`replace`),
  fonctionnalités avec kill-switches, `sfc_ws_extra()`, marge synchronisée sur
  `Ppu::frame_margin()` ;
- les **outils d'auteur** ([OUTILS-AUTEUR.md](OUTILS-AUTEUR.md)) : import
  `.sym`, trace PPU (`--trace-ppu`), captures/diffs (`--dump-frames`,
  `tools/frame-diff.py`), `--hash-frames`.

Règle d'or : **la simulation reste intacte et le 4:3 reste bit-identique**. Le
PPU n'applique aucune politique widescreen quand la marge est nulle
(`frame_margin == 0`) ; les hooks C sont écrits pour se réduire à la constante
native quand `sfc_ws_extra() == 0` (voir P14/P16). Chaque pattern se valide par
un test/contrôle 4:3.

## Leviers `.bso` du PPU (rappel)

| Clé | Valeurs | Effet | Patterns concernés |
|---|---|---|---|
| `w` | `0` off, `2` Mode 7 (défaut), `1` toutes scènes | scènes étendues | P4, P5, P6 |
| `W` | `≤ 200` colonnes/8, `> 200` ratio `WWWH` (`1609`, `201`, `2109`) | marge 0..128 | P1, P16 |
| `s` | `0` safe, `1` unsafe, `2` clip | sprites dans les marges (OAM X 9 bits) | P8 |
| `b/B/c/C` | `0` off, `1` on, `2` auto H+V, `3` auto H, `10` crop, `11` cropAuto, `20` disable, `1000+N` y ≥ N, `2000+N` y < N | politiques BG 0–6 en `w1` (Mode 7 toujours étendu) | P2, P3, P5, P13 |
| `i` | `0` none, `1` outside, `2` outside&always, `3` all | ignore-window dans les marges | P5 |
| `I` | `0..255` (`>255`→128) | x de repli des fenêtres ignorées | P5 |
| `S` | `2` actif | bornes de fenêtres étirées `f(x)=2x−128` | P5 |
| `m` | `0`, `1..10` lignes, `11..20` assombrir (alpha) | marqueur de debug | — |
| `p`/`o` | `1` actif | PAR / overscan (affichage frontend + calcul `W > 200`) — voir [REGLAGES-BSO.md](REGLAGES-BSO.md) | P16 |

Rappels de sémantique utiles aux patterns : `w2` (défaut) n'étend que les
scènes **Mode 7** ; une scène non-Mode 7 garde ses marges en backdrop et clippe
les sprites (équivalent `wsOverride` bsnes-hd). En `w1`, les couches 0–6
suivent `bg[layer]` et les sprites `s`. En Mode 7, `bg[]` est ignoré (toujours
étendu). En 4:3 (marge 0), **toutes** les clés sont sans effet.

## Workflow type (profil par jeu)

1. **Référence 4:3** : `--dump-frames ref43/`, `--hash-frames`, `--trace-ppu`
   pour relever `bgmode`, `bgsc`, `hofs`/`vofs`, OAM, `hdmaen` d'une scène
   ([OUTILS-AUTEUR.md](OUTILS-AUTEUR.md)).
2. **Recette `.bso`** locale : copier `<rom>.bso` à côté de la ROM ou passer
   `--bso` ; commencer par `w2` (Mode 7) ou `w1` + `b/B/c/C` prudents.
3. **Overrides éventuels** : profil JSON local (jamais versionné s'il cible
   une ROM commerciale), ancres dérivées du C généré / `symbols.json` via
   `--sym`, fonctionnalités séparées (`cull`, `spawn`, `oam`, `stage`, …).
4. **Validation** : `--dump-frames`/`--hash-frames` wide vs 4:3 ; vérifier le
   centre 256×224 identique au natif, `tools/frame-diff.py` pour les diffs,
   kill-switches `SFCRECOMP_WS=0` et `SFCRECOMP_WS_<FEATURE>=0`,
   `SFCRECOMP_WS_MARGIN=0` pour figer la marge native.
5. **Portes de sortie** : 4:3 bit-identique (marge 0), wide déterministe,
   aucune modification de la caméra/collision/RNG/sauvegardes par les hooks
   de présentation.

## Checklist P1–P16

Pour chaque pattern : **invariant** / **levier sfcrecomp** / **contrôle 4:3**.

### P1 — La phase de scroll vient du PPU, pas d'un miroir WRAM
- **Invariant** : les marges doivent utiliser le scroll réellement rendu par
  le PPU (y compris fin et latchs Mode 7), pas une copie WRAM en retard d'une
  frame.
- **Levier** : le PPU échantillonne `bg_hofs`/`bg_vofs` et les latchs
  `m7_h_latch`/`m7_v_latch` directement (aucun miroir WRAM dans le PPU) ;
  ne jamais écrire les registres de scroll depuis un override pour « corriger »
  les marges.
- **Contrôle 4:3** : tests `wide_bg_sampler_matches_native_pipeline`,
  `wide_hires_bg_sampler_matches_native_pipeline`,
  `wide_bg_sampler_matches_native_double_width_and_large_tiles` (parité du
  sampling direct avec le pipeline natif) + hashes 4:3 inchangés.

### P2 — Les colonnes des marges doivent être peuplées avant affichage
- **Invariant** : la première frame où une colonne de marge est visible, son
  contenu doit déjà exister (pas d'historique VRAM périmé ni de rebouclage
  non voulu).
- **Levier** : pour les tilemaps 64 tuiles entièrement en VRAM, `b/B/c/C` `on`
  / `auto` étend l'échantillonnage direct (bornes de carte sans rebouclage,
  `wide_column_in_map`) ; les jeux qui *stream* leur tilemap exigent des
  overrides sur leurs routines de streaming (élargir le budget de colonnes)
  ou le fournisseur optionnel de tuiles monde (`WorldTileProvider`, C5
  option B : shadow capturée par hooks, interrogée uniquement en marge avec
  repli fail-closed). Les couches 32 tuiles ne sont
  étendues que si `on`/`auto` l'autorise explicitement (rebouclage demandé),
  sinon backdrop.
- **Contrôle 4:3** : `wide_column_in_map` et politiques `off`/`auto` (aucun
  rebouclage non demandé) ; hash de référence `bg` (64 tuiles) ; en 4:3,
  politiques inactives (`wide_policy_not_applied_in_native_4_3`).

### P3 — Couches périodiques : repli ; couches ancrées au monde : historique
- **Invariant** : une couche périodique (ciel, parallaxe répétée) se prolonge
  par repli/période ; une couche ancrée au monde doit provenir de données
  réelles, pas d'un rebouclage.
- **Levier** : `b/B/c/C` par couche : `on`/`autoHor`/`autoHorVer` (règles
  bsnes-hd : coupé si tuiles 8×8 et scroll nul), `crop`/`cropAuto` pour retirer
  les 8 px extrêmes/noirs, `off` pour laisser la couche en 4:3. Pour les
  scènes streamées, un fournisseur optionnel de tuiles monde (C5 option B)
  peut alimenter les marges via une shadow capturée par les hooks du profil
  local ; il ne sert que des cellules valides sinon backdrop/anneau VRAM.
- **Contrôle 4:3** : tests `wide_policy_all_auto_hor_rules`,
  `wide_policy_off_and_crop_native_rendering`,
  `wide_policy_crop_auto_black_rules` ; politiques ignorées à marge 0.

### P4 — La présentation se cale sur le scroll réellement rendu
- **Invariant** : toute clé de présentation (calibration, cache, masque) est
  indexée sur les valeurs rendues par le PPU cette frame-là, pas sur un
  décalage d'une frame.
- **Levier** : le PPU applique les politiques par ligne au moment du rendu
  (`row_active`, registres courants) ; les hooks d'override ne doivent pas
  modifier les registres PPU pour « doper » les marges. Utiliser `--trace-ppu`
  (état par frame) et `--dump-frames` pour corréler.
- **Contrôle 4:3** : hashes natifs de référence et parité d'échantillonnage
  (P1).

### P5 — Le gate HUD est un vrai discriminant d'état de jeu
- **Invariant** : un HUD/écran fixe ne doit pas être étiré ni dupliqué ; le
  gate doit refléter l'état réel (pas un registre détourné par un effet).
- **Levier** : par couche dans le `.bso` :
  `autoHor`/`autoHorVer` (coupe l'extension d'une couche 8×8 à scroll nul),
  `disable` (masque la couche partout, ex. HUD superposé), `off` (couche
  native seule), `beforeLine`/`afterLine` (`<N`/`>N`, ex. HUD en haut ou bas
  d'écran), `crop`/`cropAuto` ; pour les HUD dessinés en sprites, `s=2` (clip)
  ou `s=0` (safe). Côté overrides : fonctionnalités dédiées avec kill-switch
  (`features`), jamais un test sur un octet ambigu. Utiliser
  `scan-camera` ([OUTILS-AUTEUR.md](OUTILS-AUTEUR.md)) pour identifier les
  variables d'état fiables, puis les `gates` (`wram8`/`wram16`/`bg_mode`,
  fail-closed, évaluées par frame côté runtime Rust — voir
  [OVERRIDES.md](OVERRIDES.md)) pour conditionner une fonctionnalité ; ne
  jamais lire la WRAM dans un hook via `rt->read8` (cycle bus).
- **Contrôle 4:3** : tests de seuils/lignes/disable/crop et
  `wide_policy_not_applied_in_native_4_3` ; vérifier au `--trace-ppu` que le
  mode/état choisi ne bascule pas pendant les effets.

### P6 — Un octet de mode de jeu prouve le mode, pas la liveness
- **Invariant** : un mode « en jeu » peut rester actif pendant une cinématique
  ou un fondu ; n'activer les hooks que sur un état réellement vivant.
- **Levier** : `w=2` (Mode 7) vs `w=1` (toutes scènes) pour la portée des
  scènes étendues ; les gates de scène/overrides (`gates` : conditions
  `wram8`/`wram16`/`bg_mode`, opérateurs `eq/ne/lt/le/gt/ge`, évaluation par
  frame, fail-closed, priorité des kill-switches env — voir
  [OVERRIDES.md](OVERRIDES.md)) se testent sur tous les modes (menus, pause,
  boss, transition). Un script d'entrées `scan-camera --input` permet de
  parcourir ces modes et d'observer les variables candidates.
- **Contrôle 4:3** : hashes 4:3 par mode ; vérifier que les hooks coupés
  (`SFCRECOMP_WS=0`) redonnent exactement la référence.

### P7 — Les fenêtres de culling s'élargissent symétriquement, base conservée
- **Invariant** : un objet encore visible dans une marge ne doit pas être
  cullé ; la fenêtre de base du jeu (souvent asymétrique) doit être préservée
  et élargie des deux côtés.
- **Levier** : override JSON `replace` sur l'ancre du `CMP`/seuil de culling
  avec un helper du type `ws_cull_limit(base) = base + sfc_ws_extra()`
  (conserver la fenêtre de base propre à chaque routine : ennemis ≠
  projectiles). Voir l'exemple `cull-droite` dans [OVERRIDES.md](OVERRIDES.md).
- **Contrôle 4:3** : avec `sfc_ws_extra() == 0` (marge 0 ou
  `SFCRECOMP_WS_MARGIN=0`), l'expression doit rendre exactement la constante
  native ; comparer les hashes 4:3 avant/après profil.

### P8 — L'émetteur OAM est un second gate (et sa comparaison est non signée)
- **Invariant** : élargir le culling ne suffit pas : l'émetteur OAM du jeu
  (comparaisons non signées, bit 9 de X, parties multiples) coupe souvent les
  sprites aux bords natifs.
- **Levier** : côté PPU, `s` (`0` safe : un sprite à cheval sur la zone native
  déborde dans les marges ; `1` unsafe : sprites entièrement en marge rendus
  aussi ; `2` clip : coupés à 256 px) avec OAM X 9 bits décodé en anneau
  (0–383 positifs, 384–511 → −128…−1) et décision assumée d'exclure x=256 en
  `safe`. Côté jeu : overrides sur les tests d'émission OAM (gérer les
  comparaisons non signées et le bit 9 séparément du culling).
- **Contrôle 4:3** : `decode_oam_x_widescreen_ring_and_native_signed`,
  `native_4_3_sprite_behaviour_is_unchanged` (décodage signé historique et cas
  −256 conservés à marge 0), tests safe/unsafe/clip et `obj` de référence.

### P9 — Les ancres de spawn demandent marge + une colonne de marge
- **Invariant** : une ancre égale à la marge fait apparaître les objets sur la
  colonne visible la plus externe (pop-in) ; prévoir `marge + 32`.
- **Levier** : override JSON sur les seuils d'activation/spawn, avec
  `sfc_ws_extra() + 32` ; le PPU n'a pas de spawn (pas de patch de gameplay
  dans le cœur).
- **Contrôle 4:3** : à marge 0, `sfc_ws_extra() + 32` doit laisser la logique
  native intacte (fenêtre de base conservée) ; hashes 4:3 identiques.

### P10 — L'élargissement du spawn ne doit pas élargir la progression
- **Invariant** : déclencher boss/miniboss/scripts de caméra plus tôt modifie
  la progression et le RNG ; faire deux passes (ennemis ordinaires à l'ancre
  élargie, reste à l'ancre native).
- **Levier** : deux fonctionnalités d'override distinctes (ex. `spawn` vs
  `spawn-native`) et helpers C séparés ; ne jamais mélanger les deux dans une
  même règle. BSO `w`/`bg` sans effet sur la logique. Si une passe ne doit
  s'activer que dans un état de jeu précis, la conditionner par une `gate`
  fail-closed (`wram8`/`wram16`/`bg_mode`, voir [OVERRIDES.md](OVERRIDES.md))
  plutôt que par un test dans le code C.
- **Contrôle 4:3** : `SFCRECOMP_WS_SPAWN=0` et marge 0 → bit-identique ;
  comparer WRAM/hashes de frames.

### P11 — La passe native est un appel synthétique équilibré
- **Invariant** : ré-entrer dans un chemin de spawn natif doit préserver
  l'état CPU (pile, flags, octets d'ancre) ; sinon corruption silencieuse.
- **Levier** : le framework `replace` conserve la branche `else` d'origine
  (repli natif exact) ; placer la logique synthétique dans `helpers` et
  restaurer les octets modifiés. Idempotence et échec fail-loud sur ancre
  absente/ambiguë (voir [OVERRIDES.md](OVERRIDES.md)).
- **Contrôle 4:3** : réapplication idempotente ; marge 0 → hashes identiques
  à l'interpréteur (tests CI du framework).

### P12 — Les grands objets exigent une distance d'activation élargie
- **Invariant** : un grand sprite/boss ne s'éveille qu'au moment où son
  centre atteint le bord natif ; ses tuiles externes popent dans la marge.
- **Levier** : overrides sur les tests d'activation des « grands » objets
  (`marge + 32`), en feature dédiée ; le PPU rend correctement les tuiles
  tant que le jeu les active (et les OAM X restent dans 0–383/384–511).
- **Contrôle 4:3** : marge 0 → constantes natives ; tester les arènes de boss
  (hashes 4:3 avant/après).

### P13 — L'avance de staging ne dépasse pas la marge (et reste directionnelle)
- **Invariant** : déclencher le chargement de tuiles/CHR trop tôt écrase les
  graphismes de la section précédente encore visible ; biaiser la ligne de
  déclenchement dans le sens du déplacement, de la marge seulement, avec des
  conditions complémentaires (pas de boucle).
- **Levier** : overrides sur les tests de staging X uniquement (le staging Y
  n'a pas de marge) ; côté présentation, `beforeLine`/`afterLine` du `.bso`
  pour n'étendre une couche que sur une bande de lignes.
- **Contrôle 4:3** : marge 0 → conditions natives ; killer
  `SFCRECOMP_WS_STAGE=0` ; vérifier les transitions de section.

### P14 — Chaque élargissement a son propre kill-switch
- **Invariant** : pouvoir couper chaque élargissement indépendamment pour
  bisecter un bug sans perdre le reste.
- **Levier** : `features` distinctes par fonctionnalité dans le profil JSON →
  `SFCRECOMP_WS_<FEATURE>=0` (ex. `SFCRECOMP_WS_SPAWN=0`), global
  `SFCRECOMP_WS=0` / `SFCRECOMP_OVERRIDES=0`, et pour le PPU `w=0` ou
  `SFCRECOMP_WS_MARGIN=0` (marge d'auteur/de test figée, court-circuite la
  synchro PPU). Documenté dans [OVERRIDES.md](OVERRIDES.md).
- **Contrôle 4:3** : chaque feature coupée → hash 4:3 ; tests CI du framework
  (marge 0 et kill-switch identiques à l'interpréteur).

### P15 — Les aperçus de rendu s'effacent quand les vrais objets arrivent
- **Invariant** : un rendu de secours/preview dans les marges ne doit pas se
  superposer aux objets réels.
- **Levier** : le fournisseur de tuiles monde (C5 option B) est
  « fail-closed » : il ne sert que des cellules valides de la shadow, sinon
  anneau VRAM dans la carte ou backdrop (jamais de tuile inventée) ; les
  overrides ne dessinent rien dans le PPU et aucun aperçu n'est ajouté.
- **Contrôle 4:3** : marge 0 → rien n'est servi ; hashes natifs inchangés.

### P16 — Simulation intacte, 4:3 bit-identique (porte de sortie)
- **Invariant** : caméra/collision/IA/RNG/sauvegardes inchangés par les hooks
  de présentation ; le 4:3 reste bit-identique.
- **Levier / contrôles** :
  - **PPU/BSO** : marge 0 (`--widescreen` absent, `w=0`, ou
    `SFCRECOMP_WS_MARGIN=0`) ⇒ aucune politique (`i`/`S`/`m`/`bg[]`/`s`
    inertes). Tests :
    `widescreen_native_43_is_bit_identical_under_hostile_config` (config
    hostile sans effet), `widescreen_reference_hashes_layer_by_layer` (hashes
    natifs de référence), hashes locaux 4:3 avant/après.
  - **Overrides** : `sfc_ws_extra() == 0` ⇒ expression native ; `replace`
    conserve le `else` d'origine ; kill-switch global.
  - **Validation locale** : `--dump-frames ref43/` + `--dump-frames wide/` ;
    vérifier que le centre 256×224 wide (`cols marge..marge+256`, lignes
    actives) est identique à la zone active 4:3 (`rows 7..230` en 256×239) ;
    `tools/frame-diff.py` sur deux runs 4:3 wide désactivé.
  - **Audio/IPS** : suites `apu` et `rom_patch` du workspace ; aucune
    régression attendue (le widescreen ne touche ni bus/APU ni patchs).
  - **Perf** : test informatif `widescreen_perf_budget_synthetic` (wide 48
    ≈ 1,4×, wide 128 ≈ 1,9× le natif en debug), garde-fou lâche sans seuil CI
    serré.

## Profil pilote Mode 7 : *F-Zero* (Europe, PAL)

Validation **locale** sur une copie personnelle de `F-Zero (Europe)` (aucun
hash de ROM, aucun fichier de ROM, aucun profil commercial n'est versionné
dans le dépôt ; cette section ne contient que la recette et des résultats
qualitatifs/comptés).

### Recette `.bso` (à placer à côté de la ROM ou via `--bso`)

```
w2s0W1609S0i0I0o1p1b1B1c2C3m0
```

Variante historique validée en 352×224 : `w2s0W48S0i1I128o0p0b2B2c2C2m0`
(équivalente en géométrie ; `W1609 o1 p1` exprime le ratio 16:9 et remplit le
cadre 16:9 sans bandes, alors que `W48 o0 p0` affiche 352×216 pixels carrés
avec bandes latérales depuis que `o`/`p` pilotent l'affichage).

Forme canonique complète (`WidescreenConfig::to_bso_string`) ; la forme
abrégée équivalente est `w2s0W48`. Choix :

| Clé | Valeur | Raison |
|---|---|---|
| `w` | `2` (Mode 7) | F-Zero est une trame Mode 7 mixte en course (piste Mode 7 + bande HUD/ciel Mode 1 par HDMA) ; les lignes non-Mode 7 de la trame suivent `b/B/c/C` (BG1/BG2 étendus), tandis que les menus non-Mode 7 restent natifs (marges backdrop, sprites clippés) |
| `s` | `0` (safe) | laisse les sprites à cheval sur la zone native déborder dans les marges sans exposer les sprites hors zone |
| `W` | `1609` | ratio 16:9 → marge 48 = 352×224 avec `o1 p1` (référence SnesLab/bsnes-hd) |
| `S` | `0` | pas de stretch des fenêtres (le jeu n'adapte pas ses coordonnées) |
| `i` | `1` (outside) | ignore les effets de fenêtre « outside » dans les marges |
| `I` | `128` | repli au centre (défaut bsnes-hd) |
| `o`/`p` | `1`/`1` | 224 lignes actives affichées (aucun recadrage) et PAR 8:7 → 352×224 ≈ 16:9 (écart 1 %, tolérance d'arrondi) : remplit le canvas 16:9 sans bandes |
| `b/B/c/C` | `1/1/2/3` | en Mode 7 sans effet (toujours étendu) ; pour les lignes non-Mode 7 des trames mixtes en `w2` : BG1/BG2 étendus, BG3/BG4 auto |
| `m` | `0` | pas de marqueur de debug |

**Overrides** : aucun requis pour ce profil pilote. Le Mode 7 est étendu par
le PPU (projection affine, `i=1`/`I=128` pour les fenêtres) et `s=0` gère les
sprites de bord ; aucune caméra, aucun culling ni spawn à modifier. Si un
profil d'overrides devenait nécessaire pour un autre jeu, il suivrait
[OVERRIDES.md](OVERRIDES.md) avec un squelette local **non versionné** (hash
de ROM local obligatoire, ex. `features: ["cull","spawn","oam"]`, helpers
`sfc_ws_extra()`), et se validerait avec `SFCRECOMP_WS_MARGIN=0` pour le 4:3.

### Résultats locaux (aucun hash brut publié)

- **Géométrie** : 4:3 = 256×239 (224 lignes actives centrées, lignes 7..230),
  wide = 352×224 (marge 48). La frame 1 est désormais étendue elle aussi
  depuis la correction d'ordre CLI/frontend (`set_widescreen` avant `reset`,
  test CI `widescreen_is_active_from_first_frame`) ; les mesures de centre
  ci-dessous portent sur les frames 2..120 capturées avant cette correction
  (frames 2..120 inchangées).
- **Centre identique** : sur 120 frames capturées (`--dump-frames`) en 4:3 et
  en wide pilote, les 119 frames comparables (2..120) ont un centre 256×224
  **identique pixel à pixel** (colonnes 48..303 du wide vs lignes 7..230 du
  natif), 0 différence.
- **Hashes 600 frames** : 4:3 déterministe ; 4:3 avec `.bso` pilote = 4:3
  sans `.bso` (configuration inerte à marge 0) ; wide pilote déterministe
  (deux exécutions identiques) et identique au wide par défaut ; 4:3 vs wide :
  600/600 frames différentes après correction d'ordre (la frame 1 était
  native avant la correction : 599/600 différentes à l'époque ; contrôle
  2 frames après correction : 352×224 et hash distinct dès la frame 1).
- **Variantes de sprites** (`w2` 300 frames) : `s=0`, `s=1` et `s=2` donnent
  des hashes identiques sur la fenêtre testée (aucun sprite entièrement en
  marge visible pendant ces 300 frames) ; `s=0` reste retenu par défaut
  (safe).
- **Kill-switch / 4:3** : `SFCRECOMP_WS_MARGIN=0` et l'absence de
  `--widescreen` redonnent la géométrie et les hashes 4:3 ; le `.bso` n'a
  aucun effet hors widescreen.

### Limites connues du pilote

- Les écrans non-Mode 7 (menus, classement, transitions) ne sont pas étendus
  en `w=2` (marges backdrop) — comportement voulu.
- La comparaison pixel à pixel avec bsnes-hd reste **locale** (binaire
  externe non embarqué, pas de ROM dans le dépôt/CI) ; elle n'est pas
  automatisée ici.
- L'affichage applique désormais les clés du `.bso` (`o` : recadrage
  216/224 lignes, `p` : PAR 8:7 / pixels carrés, ratio `W>200` avec bandes
  centrées si nécessaire) ; l'overlay F1 garde ses trois modes d'aspect
  génériques (16:9/4:3/natif) et l'édition fine se fait dans l'éditeur BSO de
  la bibliothèque. Les overrides JSON (gates, ancres) restent des fichiers
  hors UI (`gates`, voir [OVERRIDES.md](OVERRIDES.md)).
- Aucun override F-Zero n'est fourni : le jeu n'en a pas besoin en Mode 7 ;
  le premier profil 2D (BG 64 tuiles, scène bornée, BSO + override local
  `ActorInRange` + portes) est documenté dans
  [PROFIL-2D-PILOTE.md](PROFIL-2D-PILOTE.md).

## Checklist rapide par profil (à cocher avant de versionner un profil)

- [ ] Recette `.bso` minimale et commentée (`w`, `s`, `W`, `i/I/S`, `bg[]`).
- [ ] Référence 4:3 capturée (`--dump-frames`/`--hash-frames`) avant profil.
- [ ] Centre 256×224 wide = zone active 4:3 (diff pixel à pixel).
- [ ] Hashes 4:3 avec et sans `.bso`/overrides identiques (marge 0).
- [ ] `SFCRECOMP_WS=0`, `SFCRECOMP_WS_<FEATURE>=0`, `SFCRECOMP_WS_MARGIN=0`
  redonnent la référence 4:3.
- [ ] Wide déterministe sur deux exécutions.
- [ ] Aucun hash de ROM commercial, aucune ROM, aucun patch tiers dans le
  dépôt ; seuls recette et résultats comptés/qualitatifs sont documentés.
- [ ] Patterns P1–P16 revus pour le jeu (ceux non applicables sont notés).

# Profil pilote 2D : BG 64 tuiles (M5-C4, Disney's *Aladdin*)

*Première scène 2D étendue en 16:9 sur BG 64 tuiles, profil local hors
dépôt — 2026-12-31.*

Ce document livre la partie **M5-C4** réalisable sans évolution hors
périmètre : une scène 2D à tilemap 64 tuiles prouvée sans rebouclage, sa
recette `.bso` + profil d'overrides local (lié au hash de la ROM locale),
les contrôles 4:3 / centre 256×224 / kill-switches / portes, et les limites
précises (streaming de tilemap → C5, routines non compilées, ordre CLI
`--load-state`/`--widescreen`, absence de `--input` dans `run`).

Aucune ROM, aucun patch, aucun hash de ROM ni profil commercial n'est
versionné dans le dépôt : le profil et le `.bso` définitifs vivent hors
dépôt dans `~/Projets/sfcrecomp-local/` (chemins ci-dessous).

## 1. Choix du jeu et de la scène

- **Jeu local** : *Disney's Aladdin* (USA) `[!]`, corpus GoodSNS
  `snes_goodsnes/USA` (version américaine d'origine, pas une traduction
  FR), LoROM, NTSC, 1 310 720 octets, **sans coprocesseur**, sans SRAM
  batterie. Le hash d'identité (FNV-1a 64 / SHA-256) est calculé sur la ROM
  locale et placé uniquement dans le JSON local hors dépôt.
- **Scène** : début du premier niveau (souk), juste après l'intro et la
  prise de contrôle, **frames 2481 à 2580** d'un état local pris à la
  frame 2480. Le script de boot/entrée/deplacement est conservé hors dépôt
  dans `~/Projets/sfcrecomp-local/aladdin-2d-pilote-input.txt` :

  ```text
  # reset -> titre -> passer l'histoire -> 1 joueur -> niveau
  none:1000 start:2 none:798 start:2 none:598 right:10 right+b:40 right:30
  # 100 frames de la scene prouvee (frame 2480 -> 2580)
  right:20 right+b:4 right:21 right+b:4 right:21 right+b:4 right:21 right+b:4 right:6
  ```

  `B` est le saut dans ce jeu ; le saut au-dessus du premier tonneau est
  nécessaire pour dépasser le décor et faire défiler la caméra.
- **Ce que montre la trace PPU** sur la scène (état par frame) :
  - `BGMODE = $09` (Mode 1 + priorité BG3), `TM = TS = $17` (BG1/BG2/BG3 +
    OBJ, écran principal et sous-écran), `CGWSEL = $30`, `CGADSUB = $21`,
    `COLDATA = [0,0,0]`, `MOSAIC = 0`, `SETINI = 0` ;
  - `BG1SC = $49`, `BG2SC = $41` : **BG1 et BG2 en tilemap 64×32 tuiles**
    (512×256 px, double largeur), `BG3SC = $5C` : BG3 en 32×32 (HUD) ;
  - `HDMAEN = $10` : canal 4, `DMAP4=$02`, `BBAD4=$0F` (BG2HOFS), table de
    bandes de parallaxe `$7EF400` (scroll BG2 par ligne) ;
  - aucune fenêtre active : `WH=[0,0,0,0]`, `TMW=TSW=0`, sélecteurs 0 ;
  - caméra/sol : `SCROLL_X_BEFORE` (`$7E:19E5`, mot) = `49..184`, `BG1 HOFS`
    = `49..184`, `BG2 HOFS` (valeur de frontière de frame, modulée par HDMA
    par ligne) = `61..230`, `VOFS` = 256 constant.
- **Fenêtre de validité de la carte 64 tuiles** : pour W=48, les marges
  virtuelles sont `x ∈ [-48,-1]` et `[256,303]`. Avec une carte 64 tuiles
  (bornes `0..63`), les deux marges restent dans la carte si et seulement si
  le scroll horizontal de la couche vérifie (pour tout arrondi de colonne)
  `48 ≤ hscroll ≤ 207` ; au-delà, `wide_column_in_map` refuse la colonne
  hors carte et la marge retombe sur le backdrop **sans rebouclage**.
  Test synthétique ajouté dans `crates/sfcrecomp-core/src/ppu.rs` :
  `wide_policy_64_tile_margins_fail_closed_outside_scroll_window`.
  La porte du profil utilise ce même intervalle sur `$7E:19E5`.

## 2. Recette `.bso` (fichier local hors dépôt)

`~/Projets/sfcrecomp-local/aladdin-2d-pilote.bso` contient une seule ligne :

```text
w1s0W48b3B3c0C0i1I128S0o0p0m0
```

| Clé | Valeur | Choix / contrôle |
|---|---|---|
| `w` | `1` (All) | Active les scènes 2D ; la porte et les politiques par couche limitent l'extension. |
| `W` | `48` | 352×224 (16:9, référence SnesLab/bsnes-hd). |
| `b/B` | `3` (AutoHor) | BG1/BG2 64 tuiles : extension seulement si `hofs ≠ 0`. À caméra 0/titre (`hofs=0`), les deux couches restent en 4:3 dans les marges (fail-closed). Contrôle : `b2` (AutoHorVer) étend la marge droite à caméra 0 (`vofs=256`) sur 10 368 px ; `b3` donne le backdrop. |
| `c/C` | `0` (Off) | BG3 (HUD 32×32) et BG4 jamais étendus en marge ; le centre garde le HUD natif. Contrôle : `c2` donne les mêmes 100 frames ; `c20` (Disable) retire le HUD du centre (90 586 px de différence sur 100 frames) → interdit. |
| `s` | `0` (safe) | `s1`/`s2` laissent le centre 256×224 identique (0 diff) mais changent quelques pixels de marge (54 px pour `s1`, 285 px pour `s2` sur 100 frames, sprites entièrement en marge) ; `s0` reste retenu tant que l'émetteur OAM n'est pas hooké (voir limites). |
| `i` | `1` (Outside) | Fenêtres inactives dans la scène (`WH/TMW/TSW=0`) : `i0`, `i3`, `S2` donnent exactement les mêmes 100 frames ; `S0` conservé pour le centre natif. |
| `I` | `128` | Repli fenêtres par défaut. |
| `S/o/p/m` | `0/0/0/0` | Pas de stretch fenêtre, pas d'overscan/PAR imposés, pas de marqueur de debug. |

**Contrôle 4:3** : sans `--widescreen` (ou `WIDE=0` dans le harnais local),
le `.bso` est totalement inerte : 100/100 hashes identiques au run sans
`.bso`. En mode `w1`, le centre 256×224 n'est jamais modifié par le `.bso`.

## 3. Profil JSON local (hors dépôt)

Fichier : `~/Projets/sfcrecomp-local/aladdin-2d-pilote.overrides.json`
(non versionné ; il contient le hash de la ROM locale et l'ancre exacte du
C généré). Structure et rôle :

- **Vérifications** : `format_version=1`, `codegen_version=1`, `abi_version=3`,
  `id="aladdin-2d-pilote-local"`, `rom.fnv1a64` (hash local), `rom.len`,
  `rom.sha256` (le tout refusé si la ROM ne correspond pas).
- **Fonctionnalité** : `features: ["range_wide"]`.
- **Porte de scène fail-closed** (`gates`, évaluée une fois par frame côté
  runtime Rust, avant le pas compilé ; le nom réel du variant est
  **`bg_mode`** ; l'alias historique `bgmode` reste accepté à la lecture —
  voir §5) :

  | Condition | Valeur | Raison |
  |---|---|---|
  | `bg_mode` `eq` | `1` | Mode BG 1 de la scène (le registre `BGMODE & 7` vaut 1, même si `$09` porte la priorité BG3). |
  | `wram16` `$7E:19E5` `ge` | `48` | Borne basse de la fenêtre de scroll où les deux marges tiennent dans la carte 64 tuiles. |
  | `wram16` `$7E:19E5` `le` | `207` | Borne haute de cette fenêtre ; hors fenêtre la porte coupe la fonctionnalité. |

  `$7E:19E5` est `SCROLL_X_BEFORE` (scroll X du terrain avant le pas de
  caméra de la frame). Le gate est fermé au titre/menus (`$19E5=0`) et dès
  que la caméra sort de la fenêtre prouvée.

- **Helper C** (inséré dans `sfc_overrides.h`) :
  - `sfc_al_range_span(x)` : table locale des 13 boîtes de portée 8 octets
    de `ActorInRange` (table ROM `80:CE73`, 13 × 8 octets, champs
    little-endian `(x_off, x_span, y_off, y_span)` ; seuls les `x_span` sont
    recopiés localement dans le helper, non publiés ici). Toutes ces boîtes
    sont symétriques (`offset = span/2`).
  - `sfc_al_widen_range_x(cpu)` : si `sfc_ws_extra() == 0`, ne touche à
    rien (4:3 strict natif). Sinon, après le `CMP AbsX` original de
    `ActorInRange` (axe X), remplace le carry par
    `(uint16_t)(cpu->a + extra) >= (uint16_t)(span + 2*extra)` : la boîte
    est élargie symétriquement de `marge` de chaque côté en X uniquement
    (la boîte Y reste native). Aucun accès bus/WRAM dans le hook : pas de
    lecture `rt->read8`, aucun cycle PPU/bus consommé, calcul sur
    registres/drapeaux CPU uniquement.

- **Règle** (`insert_after`) :
  - fichier `bank_83_0.c` ;
  - ancre unique (bloc **mode 0**, celui exécuté par le jeu ; le bloc mode 1
    a une ligne `sfc_finish_instr(cpu);` intercalée qui rend l'ancre
    ambiguë) :

    ```c
        /* 839638: dd Cmp AbsX */
        sfc_exec_readop(cpu, rt, SFC_OP_CMP, SFC_MODE_ABSX);
        if (*rt->nmi_pending != 0u || *rt->irq_pending != 0u) { if (rt->boundary(rt->ctx, cpu)) return; }
    ```

  - code inséré : `sfc_al_widen_range_x(cpu);` (encadré par
    `SFC_OVERRIDE_BEGIN/END`).
- **Compilation du profil** :

  ```sh
  ROM="$HOME/ROMs/snes_goodsnes/USA/Aladdin (U) [!].smc"
  PROFILE="$HOME/Projets/sfcrecomp-local/aladdin-2d-pilote.overrides.json"
  ~/Projets/sfcrecomp/target/release/sfcrecomp recompile \
    --overrides "$PROFILE" --no-patch "$ROM" \
    -o /tmp/opencode/build/aladdin_profile
  ```

  Attendu : `Overrides : profil aladdin-2d-pilote-local (1 règle(s), 1
  fonctionnalité(s))`, bloc `SFC_OVERRIDE_BEGIN:...:range-x-extension`
  présent dans `bank_83_0.c`, bibliothèque `libsfc_game.so` compilée.

## 4. Validation

Les mesures initiales de la scène scriptée ont été faites avec un petit
harnais local hors dépôt (`~/Projets/sfcrecomp-local/probe/`, API publique
du cœur + backend recompilé) qui applique le script d'entrées, le `.bso` et
`widescreen` après `load_state`, et attache la bibliothèque recompilée.
Depuis, le CLI headless accepte `--input` (même parseur que `scan-camera`)
et `--load-state` réapplique le `.bso` + `--widescreen` (voir §5) :
`sfcrecomp run --headless --frames … --input … --load-state … --widescreen
--bso … --recompiled …` rejoue la scène sans harnais. Les outils CLI livrés
(`scan-camera --input`, `--trace-ppu`, `recompile --overrides`, `identify`)
ont servi à identifier la scène, la caméra et le HUD.

Mesures obtenues (hashes = `frame_hash` RGB24 natif/étendu ; diff pixel à
pixel via tableaux RGB et `tools/frame-diff.py` pour les contrôles 4:3) :

| Contrôle | Résultat |
|---|---|
| Référence 4:3 interpréteur, 100 frames (2481..2580) | 100 hashes déterministes ; 100 frames capturées |
| 4:3 avec `.bso` (sans widescreen) vs sans `.bso` | **100/100 hashes identiques** (`.bso` inerte à marge 0) |
| 4:3 recompilé + profil (porte ouverte dans la fenêtre, marge 0) vs interpréteur | **100/100 hashes identiques** |
| 4:3 recompilé + profil avec `SFCRECOMP_WS_MARGIN=0`, `SFCRECOMP_WS_RANGE_WIDE=0`, `SFCRECOMP_WS=0` | **100/100 hashes identiques** à la référence |
| Wide 352×224 (`.bso`) vs 4:3 : centre 256×224 (`cols 48..303` vs lignes natives `7..230`) | **0 pixel différent sur 100/100 frames** (diff max canal 0) |
| Marges wide sur les 100 frames | 0 frame avec marge entièrement unie/backdrop ; 100/100 marges peuplées (scène/architecture), aucun rebouclage (bornes carte `wide_column_in_map`) ; inspection visuelle des frames clés 2481/2550/2580 OK |
| Wide recompilé + profil vs wide interpréteur | **100/100 frames entières identiques** (centre + marges) ; déterminisme (2 runs wide identiques) |
| Wide recompilé + profil avec `SFCRECOMP_WS_RANGE_WIDE=0` / `SFCRECOMP_WS=0` | mêmes frames dans la scène (le hook X n'a pas d'acteur à la limite de boîte dans cette fenêtre ; voir ci-dessous pour la preuve d'effet) |
| Variantes `.bso` : `s1`/`s2`/`c2`/`i0`/`i3`/`S2` | centre 0 diff ; `s1` +54 px, `s2` +285 px de marge (sprites), `c2`/`i*`/`S2` = 0 diff ; `c20` ≠ (HUD retiré du centre) ; `b2` ≠ à caméra 0 (extension hors fenêtre) |
| Écran hors scène : titre (frame 1800) wide vs 4:3 | centre 256×224 identique (0 diff) ; `AutoHor` (`hofs=0`) n'étend aucune couche ; marges sans rebouclage |
| Porte / kill-switch (profil diagnostic local avec marqueur WRAM) | marqueur écrit à `$19E5=49` (porte ouverte) ; **absent** à caméra 0 (`$19E5=0`) et hors fenêtre (`hofs=378`) ; absent avec `SFCRECOMP_WS_RANGE_WIDE=0` |
| Effet réel du hook `range_wide` | variante locale **sans porte** sur 700 frames wide : 9 frames et 367 octets WRAM diffèrent entre feature active et `SFCRECOMP_WS_RANGE_WIDE=0` (première divergence à la frame 3060, index 579 du rejeu depuis la frame 2480) ; avec la **vraie porte**, 700/700 hashes et 0 octet WRAM de différence (la porte coupe bien hors fenêtre) |
| `cargo test` cœur | test ajouté `wide_policy_64_tile_margins_fail_closed_outside_scroll_window` vert (bornes 64 tuiles, backdrop hors fenêtre, pas de wrap) |

## 5. Limites, blocages et points ouverts

1. **Tilemap streamée en anneau (C5)** : *Aladdin* remplit ses cartes 64×32
   par colonnes/lignes selon la caméra (`scroll_layer.c`). Dans la fenêtre
   `[48,207]` la carte locale est complète et les deux marges sont dans la
   carte. Hors de cette fenêtre, le PPU refuse les colonnes hors `0..63`
   (pas de rebouclage, marges backdrop) : la scène prouvée est donc bornée.
   L'extension continue sur tout le niveau demande le **shadow tilemap
   monde (C5)** ou un hook de streaming + une politique PPU dédiée ; non
   fait ici.
2. **Repli 4:3 automatique hors scène non disponible côté PPU/BSO** : les
   portes JSON ne pilotent que les hooks C. Le `.bso` `w1` reste chargé et
   `AutoHor`/`c0` + les bornes de carte assurent le fail-closed (pas de
   contenu inventé/rebouclé), mais la géométrie reste 352×224 avec marges
   backdrop hors fenêtre. Pour un vrai retour 4:3 par scène il faut soit
   couper `--widescreen`/choisir un autre `.bso`, soit ajouter une porte
   PPU/UI (hors périmètre). Le centre 256×224 reste natif dans tous les cas.
3. **Couverture codegen insuffisante pour les hooks OAM/spawn/in-view** :
   dans le projet généré, `ActorInRange` (83:962C) et les fonctions
   d'acteurs/collision sont compilées, mais les routines clés pour un
   profil 2D complet ne le sont pas : `PlacementsScroll/Across/Down`
   (82:A79C/A83E/A89D), `ActorsInView` (81:9198), `OamBuildBegin`,
   `OamDrawActors`, `OamDrawActor` (81:9230/9258/9309), `ScrollUpdate`
   (81:C5A4), `CameraStop*` (81:CA84/…), `ParallaxUpdate` (81:C772),
   routines `Layer*` (81:C0xx–C4xx). Conséquence : pas de hook culling
   `view_box` (`-32..+288` natif vs `-48..+304` wide, soit 16 px extrêmes
   par côté non couverts), pas de hook `range_box` X/Y alternate, pas de
   hook OAM ; `s0` (safe) et le rayonnement existant sont conservés.
   **Correctif minimal proposé côté recomp** (hors périmètre C4) : ajouter
   au `discover` de `codegen.rs` les cibles des tables de saut indirect
   `JMP (abs,X)`/`JSL` (tables de kinds/écrans), ou accepter des ancres par
   adresse PC routées vers l'interpréteur pour les blocs non compilés.
   Note : la fenêtre de placement d'origine (`caméra-64 .. caméra+320`)
   couvre déjà la vue W48 (`caméra-48 .. caméra+304`) ; un hook de spawn
   n'est donc pas nécessaire pour W48, seulement pour W plus large / C5.
4. **Sélection de scène / entrées dans le CLI (corrigé)** :
   - `sfcrecomp run --headless --input "boutons:frames ..."` (même parseur
     que `scan-camera`) applique le masque à `bus.joypad1` frame par frame ;
     script trop long/invalide ou `--input` hors headless refusés
     explicitement ; test CLI
     `run_options_cli::headless_input_script_drives_joypad`.
   - `--load-state` réapplique la `widescreen_config` résolue (`.bso`) et
     `--widescreen` après le chargement, en headless et dans
     `Frontend::run_with_state` ; test CLI
     `run_options_cli::load_state_reapplies_widescreen_and_bso`
     (`W64` → 384×224, 4:3 sans `--widescreen` → 256×239).
   - Validation réelle locale hors dépôt (2027-01-01, binaire release,
     profil/BSO/script locaux) : le script commenté (`#`) est accepté via
     `--input "$(cat …)"` ou `--input-file …` ; 2585 frames wide + recompilé
     + profil sortent en
     352×224 ; un état sauvegardé à la frame 2480 en 4:3 puis repris avec
     `--load-state … --widescreen --bso … --recompiled … --input …` donne
     **100/100 hashes identiques** (frames 2481..2580) au run continu wide.
5. **Nom de clé de porte (corrigé)** : `docs/OVERRIDES.md` documente la clé
   canonique `bg_mode` ; l'alias historique `bgmode` est accepté à la lecture
   (sérialisation en `bg_mode`) et testé. Le profil local peut utiliser
   `bg_mode`.
6. **Limites du hook `range_wide`** : seules les 13 boîtes de
   `ActorInRange` 8 octets sont élargies (axe X seul) ; les routines
   `ActorInRangeX/Y` et les tests directs par kind ne sont pas compilés ou
   pas hookés ; les boîtes plus étroites que la marge (ex. `span=0x130` →
   demi-boîte 152 px < 176 px de marge) restent donc partiellement
   couvertes seulement lorsqu'elles passent par `ActorInRange`. Le hook ne
   touche ni la caméra, ni la progression, ni le RNG, ni les collisions ;
   il ne lit pas la WRAM via le bus et ne s'active qu'avec `marge > 0` et
   porte ouverte. Il est **optionnel** pour la preuve visuelle de la scène
   (aucun acteur à la limite dans les 100 frames).
7. **Fenêtres/PAR/overscan** : aucune fenêtre active dans la scène
   (`WH/TMW/TSW=0`), donc `i`/`I`/`S` sont sans effet mesurable ici ; le
   color math (`CGWSEL/CGADSUB`) actif est composé par le PPU sur tout le
   cadre et le centre reste identique. Les scènes avec fenêtres HDMA
   demanderont des variantes `.bso` et des contrôles par scène.
8. **Pas de comparaison bsnes-hd** dans cette tranche (validation locale
   centre/4:3 et cohérence visuelle des marges uniquement) ; aucune donnée
   commerciale (hash, ROM, patch, JSON final) n'est dans le dépôt.

## 6. Revue rapide P1–P16 pour ce profil

- **P1/P4** : le PPU lit les scrolls rendus (`bg_hofs`/`vofs`, HDMA BG2
  par ligne) ; aucun hook n'écrit de registre PPU.
- **P2/P3** : fenêtre de scroll `[48,207]` où les deux marges sont dans la
  carte 64 tuiles ; hors carte `wide_column_in_map` → backdrop sans wrap.
  Le stream anneau hors fenêtre reste la limite C5.
- **P5/P6** : HUD BG3 32×32 laissé natif (`c0`) ; porte `bg_mode=1` +
  `$19E5∈[48,207]`, fail-closed au titre/caméra 0/hors fenêtre.
- **P7/P8/P9** : `range_wide` élargit symétriquement les boîtes X de
  `ActorInRange` de `sfc_ws_extra()` ; OAM 9 bits déjà géré par le jeu/PPU
  en `s0` (safe) ; placement natif couvre déjà W48.
- **P10/P11/P13** : aucune écriture caméra/RNG/progression ; hook C pur
  (pas de lecture WRAM bus, pas de pile/octets modifiés) ; pas de staging
  hooké.
- **P14** : `SFCRECOMP_WS_RANGE_WIDE=0`, `SFCRECOMP_WS=0`,
  `SFCRECOMP_OVERRIDES=0`, `SFCRECOMP_WS_MARGIN=0` testés ; `.bso` inerte
  en 4:3.
- **P15** : pas de preview/cache dans le PPU.
- **P16** : 4:3 bit-identique 100/100 avec/sans `.bso`, avec/sans profil
  recompilé, à marge 0 ; centre 256×224 wide = 4:3 100/100.

## 7. Fichiers locaux (hors dépôt)

- `~/Projets/sfcrecomp-local/aladdin-2d-pilote.bso`
- `~/Projets/sfcrecomp-local/aladdin-2d-pilote.overrides.json`
- `~/Projets/sfcrecomp-local/aladdin-2d-pilote-input.txt`
- `~/Projets/sfcrecomp-local/probe/` : harnais local minimal (entrées,
  BSO/widescreen après `load_state`, backend recompilé, captures/hashes)
  utilisé pour les mesures ci-dessus.
- Les builds de validation et captures temporaires sont dans
  `/tmp/opencode/` (non versionnés).

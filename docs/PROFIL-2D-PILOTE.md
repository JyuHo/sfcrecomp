# Profil pilote 2D : BG 64 tuiles (M5-C4, Disney's *Aladdin*)

*Première scène 2D étendue en 16:9 sur BG 64 tuiles, profil local hors
dépôt — 2026-12-31 ; couverture codegen 2D et hook `view_box_wide` —
2027-01-01.*

Ce document livre **M5-C4** : une scène 2D à tilemap 64 tuiles prouvée sans
rebouclage, sa recette `.bso` + profil d'overrides local (lié au hash de la
ROM locale), les contrôles 4:3 / centre 256×224 / kill-switches / portes,
et les limites précises. La mise à jour 2027-01-01 exploite le codegen
étendu `83bec4d` (5121 blocs, 17448 instructions) : les routines 2D clés
sont compilées et ancrables, le profil local ajoute `view_box_wide` (les
16 px extrêmes `-48..+304` sont couverts), et les limites restantes
concernent le streaming hors fenêtre (C5) et quelques culs-de-sac non
compilés (§5). L'extension validée des tables de waits (2027-01-01 soir)
porte le projet Aladdin à **8413 blocs / 26808 instructions** et couvre les
tables `83:8F4F`/`83:904F` (détails et limites dans
[CODEGEN-TABLES.md](CODEGEN-TABLES.md)).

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
| `s` | `0` (safe) | Défaut M5-C4 conservé. Variante locale `s1` (unsafe) revalidée après `83bec4d` (émetteur OAM compilé, X 9 bits + anneau PPU) : centre 256×224 identique (0 diff), 54 px de marge en plus sur 3/100 frames (bbox `x=305..309, y=163..174`, uniquement marge droite, aucun pixel centre) ; voir §4.1. `s2` (clip) coupe les sprites aux bornes natives (285 px de différence de marge). |
| `i` | `1` (Outside) | Fenêtres inactives dans la scène (`WH/TMW/TSW=0`) : `i0`, `i3`, `S2` donnent exactement les mêmes 100 frames ; `S0` conservé pour le centre natif. |
| `I` | `128` | Repli fenêtres par défaut. |
| `S/o/p/m` | `0/0/0/0` | Pas de stretch fenêtre, pas d'overscan/PAR imposés, pas de marqueur de debug. |

La variante `s1` est une option locale validée (même géométrie, même
centre) ; `s0` reste le défaut pour ne pas changer la référence C4 déjà
publiée. **Contrôle 4:3** : sans `--widescreen` (ou `WIDE=0` dans le
harnais local), le `.bso` est totalement inerte : 100/100 hashes identiques
au run sans `.bso`. En mode `w1`, le centre 256×224 n'est jamais modifié par
le `.bso`.

## 3. Profil JSON local (hors dépôt)

Fichier : `~/Projets/sfcrecomp-local/aladdin-2d-pilote.overrides.json`
(non versionné ; il contient le hash de la ROM locale et les ancres exactes
du C généré). Structure et rôle :

- **Vérifications** : `format_version=1`, `codegen_version=1`, `abi_version=3`,
  `id="aladdin-2d-pilote-local"`, `rom.fnv1a64` (hash local), `rom.len`,
  `rom.sha256` (le tout refusé si la ROM ne correspond pas).
- **Fonctionnalités** : `features: ["range_wide", "view_box_wide"]`, chacune
  avec son kill-switch (`SFCRECOMP_WS_RANGE_WIDE=0`,
  `SFCRECOMP_WS_VIEW_BOX_WIDE=0`).
- **Portes de scène fail-closed** (`gates`, évaluée une fois par frame côté
  runtime Rust, avant le pas compilé ; le nom réel du variant est
  **`bg_mode`** ; l'alias historique `bgmode` reste accepté à la lecture —
  voir §5). Les deux fonctionnalités ont la même porte :

  | Condition | Valeur | Raison |
  |---|---|---|
  | `bg_mode` `eq` | `1` | Mode BG 1 de la scène (le registre `BGMODE & 7` vaut 1, même si `$09` porte la priorité BG3). |
  | `wram16` `$7E:19E5` `ge` | `48` | Borne basse de la fenêtre de scroll où les deux marges tiennent dans la carte 64 tuiles. |
  | `wram16` `$7E:19E5` `le` | `207` | Borne haute de cette fenêtre ; hors fenêtre la porte coupe la fonctionnalité. |

  `$7E:19E5` est `SCROLL_X_BEFORE` (scroll X du terrain avant le pas de
  caméra de la frame). Le gate est fermé au titre/menus (`$19E5=0`) et dès
  que la caméra sort de la fenêtre prouvée.

- **Helpers C** (insérés dans `sfc_overrides.h`) :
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
    (la boîte Y reste native).
  - `sfc_al_view_span(x)` / `sfc_al_widen_view_x(cpu)` : même schéma pour
    les 5 boîtes X de `view_box` dans `ActorsInView` (table ROM `80:BA02`,
    index `actor_12`, spans natifs `0x140, 0x1C0, 0x200, 0x180, 0x120`).
    Après le `CMP AbsX` de l'axe X, le carry devient
    `(uint16_t)(cpu->a + extra) >= (uint16_t)(span + 2*extra)`. Pour W48
    (`extra=48`), la boîte native `[-32..+288]` devient `[-80..+336]` autour
    de la vue : les 16 px extrêmes visibles `[-48..+304]` sont couverts en
    conservant 32 px de marge de culling. `extra == 0` retourne sans toucher
    aux drapeaux (4:3 strict bit-identique).
  - Aucun de ces hooks ne lit/écrit le bus ou la WRAM : calcul sur
    registres/drapeaux CPU uniquement, aucun cycle PPU/bus consommé.

- **Règles** (`insert_after`) :
  1. `range-x-extension` (`range_wide`) : fichier `bank_83_0.c`, ancre
     unique bloc **mode 0** :

     ```c
         /* 839638: dd Cmp AbsX */
         sfc_exec_readop(cpu, rt, SFC_OP_CMP, SFC_MODE_ABSX);
         if (*rt->nmi_pending != 0u || *rt->irq_pending != 0u) { if (rt->boundary(rt->ctx, cpu)) return; }
     ```

     code inséré : `sfc_al_widen_range_x(cpu);`.
  2. `view-box-x-extension` (`view_box_wide`) : fichier `bank_81_1.c`, bloc
     `sfc_blk_81_91ce_6`, ancre unique sur l'axe X de `ActorsInView` :

     ```c
         /* 8191de: dd Cmp AbsX */
         sfc_exec_readop(cpu, rt, SFC_OP_CMP, SFC_MODE_ABSX);
         if (*rt->nmi_pending != 0u || *rt->irq_pending != 0u) { if (rt->boundary(rt->ctx, cpu)) return; }
     ```

     code inséré : `sfc_al_widen_view_x(cpu);`.
  Les blocs insérés sont encadrés par `SFC_OVERRIDE_BEGIN/END` et testent
  le bit de fonctionnalité (`sfc_override_feature`).
- **Compilation du profil** :

  ```sh
  ROM="$HOME/ROMs/snes_goodsnes/USA/Aladdin (U) [!].smc"
  PROFILE="$HOME/Projets/sfcrecomp-local/aladdin-2d-pilote.overrides.json"
  ~/Projets/sfcrecomp/target/release/sfcrecomp recompile \
    --overrides "$PROFILE" --no-patch "$ROM" \
    -o /tmp/opencode/build/aladdin_c4_final
  ```

  Attendu : `Overrides : profil aladdin-2d-pilote-local (2 règle(s), 2
  fonctionnalité(s))`, marqueurs
  `SFC_OVERRIDE_BEGIN:...:range-x-extension` dans `bank_83_0.c` et
  `...:view-box-x-extension` dans `bank_81_1.c`, 8413 blocs / 26808
  instructions (extension tables validées ; 5121 / 17448 avec le codegen
  `83bec4d` seul), bibliothèque `libsfc_game.so` compilée.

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

### 4.1 Revalidation après codegen `83bec4d` et hook `view_box_wide` (2027-01-01)

Recompilation locale avec le profil ci-dessus (binaire release) :
**5121 blocs, 17448 instructions**, 2 règles / 2 fonctionnalités appliquées,
`libsfc_game.so` compilée. Mesures sur la même scène (état frame 2480,
100 frames 2481..2580, harnais local et `probe` hors dépôt ; diff RGB24
octet par octet) :

| Contrôle | Résultat |
|---|---|
| 4:3 recompilé + profil vs interpréteur 4:3 | **0 octet différent sur 100/100 frames** (100/100 hashes identiques) |
| 4:3 recompilé + profil avec `SFCRECOMP_WS=0`, `SFCRECOMP_OVERRIDES=0`, `SFCRECOMP_WS_MARGIN=0`, `SFCRECOMP_WS_VIEW_BOX_WIDE=0` | **100/100 hashes identiques** à la référence |
| Centre 256×224 wide (`cols 48..303`) vs 4:3 (`lignes 7..230`) | **0 pixel différent sur 100/100 frames**, pour le profil final en `s0` et en `s1` (diff max canal 0) |
| Wide recompilé + profil vs interpréteur wide, `s0` | **0 octet différent sur 100/100 frames** (100/100 hashes) ; déterminisme : 2 runs identiques |
| Wide `s1` (variante BSO locale) recompilé + profil vs interpréteur `s1` | **0 octet différent sur 100/100 frames** ; `s1` vs `s0` : 3/100 frames, 54 pixels, bbox `(305,163)-(309,174)`, **0 pixel dans le centre**, uniquement marge droite |
| Marges / rebouclage (profil final, `s0` et `s1`) | 100/100 marges non vides et non uniformes ; scroll `$19E5` 49..184 dans `[48,207]` ; bornes carte PPU `wide_column_in_map` respectées (0 rebouclage) |
| Kill-switches wide (`SFCRECOMP_WS_VIEW_BOX_WIDE=0`, `SFCRECOMP_WS_RANGE_WIDE=0`, cumulés, `SFCRECOMP_WS=0`) | **100/100 hashes identiques** à la référence wide dans la scène (`view_box_wide` change bien un carry pour un acteur hors écran, mais aucun rendu/état final n'en dépend dans ces 100 frames) |
| Portes de scène (profil diagnostic local avec marqueurs WRAM `$7E:FFFD/$7E:FFFE`) | marqueurs `range=0x52`, `view=0x56` écrits dans la scène ouverte (`$19E5=184`) ; **absents** hors fenêtre (`$19E5=378`) ; `SFCRECOMP_WS_RANGE_WIDE=0` n'éteint que le marqueur range, `SFCRECOMP_WS_VIEW_BOX_WIDE=0` n'éteint que view, `SFCRECOMP_WS=0` éteint les deux |
| Effet réel de `view_box_wide` (diagnostic sans porte) | le helper observe dans la scène un changement de carry (boîte `x=0`, `A=0xFFE7` : natif hors boîte, élargi dans la boîte) ; 100 frames sans changement de hash/WRAM final (acteur hors écran) ; sur 700 frames hors porte, 1 octet WRAM (`$014C`, liveness d'acteur) diffère sans changement de hash frame |
| Prototype `spawn_window_wide` (4 ancres `PlacementsAcross/Down`, élargissement ±48 de la fenêtre de placement) | testé hors profil sur 100 frames scène et 700 frames : 0 diff hash/WRAM vs profil sans spawn ; **non retenu** (fenêtre native 384 px couvre W48 ; ancres disponibles pour W>48/C5) |

Les lignes du tableau §4 restent valides ; les contrôles `s1`/`s2` anciens
sont précisés par la variante `s1` ci-dessus.

### 4.2 Revalidation après extension des tables validées (2027-01-01 soir)

Le profil pilote (2 règles, 2 fonctionnalités) et le profil C5 local
(21 règles, 3 fonctionnalités) se réappliquent sans modification sur le
projet Aladdin produit par la nouvelle découverte : **8413 blocs, 26808
instructions** (`libsfc_game.so` compilée). Sur les 600 premières trames
de démarrage locales sans profil, l'interpréteur et le projet recompilé
produisent **600/600 hashes identiques** ; le C généré est identique sur
deux générations. Les mesures de scène §4.1 restent la référence visuelle
C5/C4 ; les cibles de waits nouvellement compilées sont documentées dans
[CODEGEN-TABLES.md](CODEGEN-TABLES.md).

## 5. Limites, blocages et points ouverts

1. **Tilemap streamée en anneau (C5)** : *Aladdin* remplit ses cartes 64×32
   par colonnes/lignes selon la caméra (`scroll_layer.c`). Dans la fenêtre
   `[48,207]` la carte locale est complète et les deux marges sont dans la
   carte. Hors de cette fenêtre, sans fournisseur le PPU refuse les colonnes
   hors `0..63` (pas de rebouclage, marges backdrop). **C5 étapes 1 et 2
   réalisées** : l'API PPU optionnelle `WorldTileProvider` et le pont
   runtime local alimentent les marges depuis la shadow monde ; validé
   localement (scène `[48,207]` 100/100 frames identiques, frame 2740
   colonnes valides sans rebouclage, trous backdrop, 4:3 identique). Détails,
   contrat du pont et limites dans [C5-SHADOW-TILEMAP.md](C5-SHADOW-TILEMAP.md).
2. **Repli 4:3 automatique hors scène non disponible côté PPU/BSO** : les
   portes JSON ne pilotent que les hooks C. Le `.bso` `w1` reste chargé et
   `AutoHor`/`c0` + les bornes de carte assurent le fail-closed (pas de
   contenu inventé/rebouclé), mais la géométrie reste 352×224 avec marges
   backdrop hors fenêtre. Pour un vrai retour 4:3 par scène il faut soit
   couper `--widescreen`/choisir un autre `.bso`, soit ajouter une porte
   PPU/UI (hors périmètre). Le centre 256×224 reste natif dans tous les cas.
3. **Couverture codegen 2D (résolue pour les routines clés, limites en §5.1)** :
   le codegen `83bec4d` compile désormais `PlacementsStart/Scroll/Across/Down`,
   `ActorsInView`, `OamBuildBegin/DrawActors/DrawList/DrawActor`,
   `ScrollUpdate`, `CameraStopAcross/UpDown`, `ParallaxUpdate` et
   `Layers*/Layer*` ; `ActorInRange` reste compilé et ancré. Le profil local
   ajoute le hook `view_box_wide` (culling X de `ActorsInView`) ; le hook
   `range_wide` existant est conservé. L'extension validée des tables
   `JMP/JSR (abs,X)` (scan 256 entrées, validation d'opcode cible, arrêt
   fail-closed) couvre les 128 mots des waits `83:8F4F`/`83:904F` et
   compile `ActorEndIfLeftBehind` (83:9738) et `ActorEndIfAhead` (83:9749) ;
   `ActorEndFarWithChildren` (83:C4AB) et `ActorInRangeX/Y` (83:9692/A8)
   restent hors CFG statique (aucune référence vers leurs entrées, mesuré
   dans [CODEGEN-TABLES.md](CODEGEN-TABLES.md)). Les ancres disponibles et
   les limites restantes (listes OAM 32 entrées, streaming hors fenêtre →
   C5) sont détaillées en §5.1.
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
   `ActorInRangeX/Y` (83:9692/A8, hors CFG statique) et les tests directs
   par kind ne sont pas compilés ou pas hookés ; les boîtes plus étroites
   que la marge (ex. `span=0x130` →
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

### 5.1 Inventaire des routines/ancres 2D générées et limites restantes

Toutes les routines ci-dessous sont des leaders de blocs du projet final
(codegen `83bec4d` + extension tables validées + profil local), donc
ancrables par override :

| Routine | Entrée | Fichier / bloc | Ancre / usage |
|---|---|---|---|
| `PlacementsStart` / `PlacementsScroll` | 82:A72C / 82:A79C | `bank_82_0.c` (`82a72c`, `82a79c`) | compilées ; fenêtre native `caméra-64..+320` couvre W48 |
| `PlacementsAcross` / `PlacementsDown` | 82:A83E / 82:A89D | `bank_82_0.c` (`82a83e`, `82a89d`, boucles `82a84c/86f`, `82a8a3/8c8`) | ancres fenêtre `82a876`/`82a87d` et `82a8cf`/`82a8d6` (ADC `#$40` / CMP `#$180`) disponibles ; non hookées dans le profil final (proto `spawn_window_wide` testé sans effet) |
| `ActorsInView` | 81:9198 | `bank_81_1.c` (`81_9198_0`, boucle `81_91ce_6`) | ancre `8191de` (CMP AbsX X) utilisée par `view_box_wide` |
| `ActorInRange` | 83:962C | `bank_83_0.c` (`83_962c_0/1`) | ancre `839638` (CMP AbsX X) utilisée par `range_wide` |
| `OamBuildBegin` / `OamDrawActors` | 81:9230 / 81:9258 | `bank_81_1.c` | compilées ; `OamDrawActors` calcule l'origine et parcourt les listes ; ancre d'entrée `819258` disponible |
| `OamDrawList` / `OamDrawActor` | 81:92EE / 81:9309 | `bank_81_1.c` (`81_9309_4` et blocs suivants) | OAM X 9 bits déjà émis (table haute) ; culling Y `-32..+223` (ancre `8193a0` CMP `#$100`) ; pas de cull X, pas de hook requis |
| `ScrollUpdate` | 81:C5A4 | `bank_81_3.c` (`81_c5a4_0`) | compilée ; caméra/scroll laissés natifs par choix P10 |
| `CameraStopAcross` / `CameraStopUpDown` | 81:CA84 / 81:CADA | `bank_81_3.c` (`81_ca84_6`, `81_cada_6`) | compilées ; non hookées |
| `ParallaxUpdate` | 81:C772 | `bank_81_3.c` (`81_c772_6`) | compilée ; non hookée |
| `LayersFill`/`Setup`/`Scroll` (`Layers*`) | 81:C060/C0B6/C1FA | `bank_81_3.c` (`81_c060_0`, `81_c0b6_0`, `81_c1fa_0`) | compilées ; hookées seulement par le profil local C5 hors dépôt (reset/seed/frame), pas dans le profil du dépôt |
| `LayerQueueColumn` / `LayerDrawColumn` / `LayerStepAcross` / `LayerStepUpDown` | 81:C276 / C2E0 / C41F / C45C | `bank_81_3.c` | compilées ; ancres utilisées par la capture C5 locale (`LayerDrawColumn/Row`), non hookées en W48 dans le dépôt |

Limites restantes précises :

- **Routines de kind/wait** : l'extension validée des tables
  `JSR/JMP (abs,X)` (plafonds 256 entrées / 40 trous / `0x8000`, validation
  d'opcode cible, legacy inchangé) couvre les tables de waits `83:8F4F` et
  `83:904F` (88/88 et 37/37 cibles uniques leaders) ; `ActorEndIfLeftBehind`
  (83:9738) et `ActorEndIfAhead` (83:9749) sont désormais des leaders
  compilés (modes 0/1). `ActorEndFarWithChildren` (83:C4AB) et
  `ActorInRangeX/Y` (83:9692/A8) restent en repli interpréteur : leurs
  appels sont dans des régions sans référence statique (entrées 83:C308,
  83:9677/96A4 non référencées ; 83:C31A est un `BRK` rejeté) ; mesures et
  raisons exactes dans [CODEGEN-TABLES.md](CODEGEN-TABLES.md). Leurs seuils
  directs (`-32` / `+0x120`) restent natifs tant qu'ils ne sont pas
  atteints par une entrée racine/hook dédiée.
- **Culling X asymétrique des kinds** : `ActorInRange` et `ActorsInView`
  sont élargis en X seulement (la hauteur 224 est native) ; les constantes
  propres aux kinds (`±$E0`, `±$120`, `±$140`, etc.) ne sont pas couvertes.
- **Listes OAM** : 32 acteurs par liste (4 listes) et budget 128 sprites
  inchangés ; élargir `view_box` peut ajouter des acteurs en marge sur des
  scènes denses, sans redimensionnement automatique ici.
- **Placements / OAM** : fenêtre de placement native 384 px suffisante pour
  W48 ; `s1` (unsafe) est la variante pour rendre les sprites entièrement en
  marge déjà émis par le jeu, `s0` reste le défaut ; aucun hook de spawn ou
  de budget OAM n'est retenu pour W48.
- **Hors fenêtre `[48,207]`** : sans fournisseur, le PPU reste fail-closed
  (backdrop, pas de rebouclage). **C5 étapes 1 et 2 réalisées** (hors
  dépôt) : profil local
  `~/Projets/sfcrecomp-local/c5/c5_capture.overrides.json` (capture sur
  `LayersFill`/`LayersScroll`/`LayerDrawColumn`/`LayerDrawRow` et
  `TileChangesApply`, API C5), fournisseur `WorldTileProvider` dans le PPU
  (marges seules, modes 0/1/3 8×8, repli anneau/backdrop) et pont runtime
  recomp (`SFCRECOMP_WS_C5_SHADOW=0`, reset état/PPU, `LayersFill`). Scène
  `[48,207]` : 100/100 frames identiques ; frame 2740 (scroll 352) :
  colonnes valides sans alias, trous backdrop, 0 diff centre/4:3 ;
  ~43 008 requêtes/frame bornées, 0 surcoût mesurable ; boot complet 4:3
  identique. Résultats, contrat et limites dans
  [C5-SHADOW-TILEMAP.md](C5-SHADOW-TILEMAP.md).

## 6. Revue rapide P1–P16 pour ce profil

- **P1/P4** : le PPU lit les scrolls rendus (`bg_hofs`/`vofs`, HDMA BG2
  par ligne) ; aucun hook n'écrit de registre PPU.
- **P2/P3** : fenêtre de scroll `[48,207]` où les deux marges sont dans la
  carte 64 tuiles ; hors carte, le fournisseur C5 optionnel peut servir une
  tuile monde valide (sans rebouclage), sinon `wide_column_in_map` →
  backdrop sans wrap. Les trous de streaming restent fail-closed.
- **P5/P6** : HUD BG3 32×32 laissé natif (`c0`) ; porte `bg_mode=1` +
  `$19E5∈[48,207]`, fail-closed au titre/caméra 0/hors fenêtre.
- **P7/P8/P9** : `range_wide` élargit les boîtes X de `ActorInRange` et
  `view_box_wide` celles d'`ActorsInView` (16 px extrêmes couverts, 32 px de
  marge de culling conservée) ; `OamBuildBegin/DrawActors/DrawActor` sont
  compilés, l'émetteur OAM écrit déjà le bit 9 de X et le PPU le décode en
  anneau : pas de hook OAM nécessaire, variante `s1` validée (54 px de marge
  en plus, centre 0 diff) ; placement natif 384 px couvre W48 (hook spawn
  disponible mais non retenu).
- **P10/P11/P13** : aucune écriture caméra/RNG/progression ; hook C pur
  (pas de lecture WRAM bus, pas de pile/octets modifiés) ; pas de staging
  hooké.
- **P14** : `SFCRECOMP_WS_RANGE_WIDE=0`, `SFCRECOMP_WS_VIEW_BOX_WIDE=0`,
  `SFCRECOMP_WS=0`, `SFCRECOMP_OVERRIDES=0`, `SFCRECOMP_WS_MARGIN=0`
  testés ; `.bso` inerte en 4:3.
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

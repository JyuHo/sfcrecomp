# Recherche — 16:9 complet SNES : patchs ASM, réglages et stratégie pour sfcrecomp

*Note de recherche — 31 décembre 2026. Aucune ROM ni code de jeu inclus.*

## 1. Réponse courte

**Il n'existe pas de patch ASM universel « tous les jeux ».** Le 16:9 sans bug
sur SNES combine toujours trois couches :

1. **PPU/émulateur étendu** (partie générique) : rendre 352×224 au lieu de
   256×224 (48 colonnes de plus de chaque côté) en échantillonnant les BG
   au-delà de la zone native.
2. **Réglages par jeu** : quelles couches BG sont étendues, si les sprites
   débordent dans les marges, comment les fenêtres/effets sont traités
   (format `.bso` de bsnes-hd).
3. **Adaptation du code du jeu** : patch 65816 par jeu (caméra, streaming des
   tilemaps, activation/désaffichage des objets, OAM 9 bits, HUD, fenêtres
   HDMA, scènes spéciales), **ou** l'équivalent côté recompilateur (hooks
   injectés dans le C généré + rendu de présentation), ce que font déjà les
   projets de recompilation SNES (snesrecomp / DKC1Recomp / etc.).

La couche 1+2 sans patch (mode « générique ») donne déjà des résultats corrects
sur **beaucoup de scènes Mode 7** et sur certains jeux à tilemap 64 tuiles, mais
reste imparfaite ailleurs : sprites absents ou coupés dans les marges, maps 32
tuiles qui rebouclent, HUD dupliqué, limites de caméra, etc. Les patchs
complets publiés (Super Mario World, Super Metroid, Secret of Mana, Donkey Kong
Country 1) représentent chacun des semaines/mois de travail, sont spécifiques
d'une révision/région et nécessitent un émulateur aux options équivalentes à
bsnes-hd.

Pour sfcrecomp, la stratégie réaliste est donc : **parité fonctionnelle avec
bsnes-hd (PPU + BSO) → chargement IPS/BPS → hooks/patchs par jeu (ou overrides
dans le C généré) → validation et repli 4:3 fail-closed**.

## 2. État actuel de sfcrecomp (lu dans le code)

- `WIDESCREEN_MARGIN = 48` → 352×224 en basse résolution, 704×448 en hi-res
  (`crates/sfcrecomp-core/src/ppu.rs`).
- En marge, seuls les BG sont échantillonnés (`compute_wide_rgb` /
  `sample_bg_wide`), **pas les sprites**. Les colonnes marginales sont limitées
  aux BG 64 tuiles (`bgsc.0`) et au Mode 7, avec refus des colonnes hors
  tilemap (`wide_column_in_map`) ; les BG 32 tuiles affichent le backdrop.
- Fenêtres/color math dans les marges : repli sur `x = 128`
  (`wide_window_x`), pas de mode « ignore window » configurable ni de
  « stretch windowing ».
- Pas de configuration par ROM/couche, pas de `.bso`, pas de patch BPS/IPS.
- Le chargeur recompilé vérifie le hash FNV-1a de la ROM contre le manifeste
  (`crates/sfcrecomp-recomp/src/runtime.rs`) : un ROM patché doit donc être
  recompilé (ou le manifeste/hash adapté) ; le repli interpréteur hybride
  couvre le code de patch non découvert.

Écarts principaux avec bsnes-hd (à combler avant même de parler de patchs) :

| Fonction bsnes-hd | sfcrecomp aujourd'hui |
|---|---|
| Sprites `safe` (un sprite à cheval sur le bord natif déborde dans la marge), `unsafe` (sprites entièrement dans la marge), `clip` | sprites totalement absents des marges |
| Config par BG : `on`, `off`, `autoHor`, `autoHor&Ver`, `crop`, `cropAuto`, `disable`, activation par ligne (`< 40`, `> 80`, etc.) | règle fixe 64 tuiles/Mode 7 |
| Fenêtres : `ignore window` (`outside`, `outside&always`, `all`), coordonnée de repli réglable, fenêtres étirées (`S2`) | repli fixe x=128 |
| Largeur `W` réglable (48/64/96/112…), ratio d'aspect, overscan/PAR | 48 fixe |
| Marqueurs de debug des marges, `VRAM doublée` pour certains patchs | absents |
| Mode `all` / `Mode 7` automatique | uniquement ce qui est détecté par couche |

## 3. Anatomie technique d'un patch 16:9 (ce que le patch ASM doit faire)

### 3.1 Géométrie et conventions

- **16:9 = 352×224** (48 colonnes ajoutées par côté, PAR ~8:7) ; 2:1 = 384×224
  (64/côté) ; 21:9 = 448×224 (96/côté) ; maximum 512×224 (128/côté). Référence :
  SnesLab, *Widescreen*.
- **OAM X sur 9 bits** (0–511) : 0–255 = écran natif, 256+ = hors écran à
  droite, 384–511 = négatif (repli −128…−1). En 16:9 la zone visible devient
  −48…303 ; un sprite de 64 px reste représentable jusqu'à ~96 colonnes de
  marge par côté (au-delà, collision de coordonnées). `snesrecomp` code
  `kWsExtraMax = 95`.
- **Fenêtres** : les registres TM/TW restent sur 8 bits. Pour étendre un effet
  à une surface de 512 px, la formule « stretch windowing » (bsnes-hd `S2`)
  est `f(x) = 2·x − 128` ; le patch doit alors adapter **toutes** les
  coordonnées de fenêtre du jeu.
- **Mode 7** : la matrice affine existe dans un monde 1024×1024 ; l'extension
  horizontale est donc « gratuite » côté géométrie. Restent les fenêtres
  (ex. zone ombrée de F-Zero, FF VI/III : `ignore window outside`), les
  sprites, et les réglages par couche/ligne (HyperZone `BG2 > 100`, Top Gear 2
  `crop`, Super Punch-Out `BG3` désactivé).
- **Fichier `.bso`** (bsnes-hd) : paires lettre/valeur, `%` bascule les
  commentaires, ex. `w1s1W48S2i0o1p1b1B1c1`. **Codes vérifiés dans le source**
  `bsnes/target-libretro/program.cpp` (le README bsnes-hd est ambigu/erroné
  sur `b/B/c/C` et `s`) :
  - `w` : `0` aucune, `1` toutes scènes, `2` Mode 7 (défaut) ;
  - `s` : `0` safe (défaut), `1` unsafe, `2` clip (pas de « none » en BSO) ;
  - `W` : ≤ 200 colonnes par côté (arrondi au multiple de 8), > 200 ratio
    décimal (ex. `1609` = 16:9) ;
  - `b/B/c/C` (BG1–4) : `0` off, `1` on, `2` auto H+V, `3` auto H,
    `10` crop, `11` cropAuto, `20` disable (couche entière),
    `1000+N` = étendu pour y ≥ N, `2000+N` = étendu pour y < N ;
  - `m` : `0` off, `1..10` lignes, `11..20` assombrir (alpha `1..10`) ;
  - `i` : `0` none, `1` outside (défaut), `2` outside&always, `3` all ;
  - `I` : x de repli des fenêtres (`> 255` → 128, défaut 128) ;
  - `S` : `2` = stretch windowing (`f(x)=2x−128`) ;
  - `p`/`o` : PAR/overscan (affichage, `1` = activé).
  Le patch SMW écrit aussi une signature/dummy vectors à `$FFE0` (`$22 $51…`).
  Implémentation sfcrecomp (M5-A1) : `crates/sfcrecomp-core/src/widescreen.rs`
  (parseur/sérialiseur, découverte `<rom>.bso`, option CLI `--bso`).

### 3.2 Catalogue des modifications de code jeu (avec exemples réels)

1. **Caméra / bornes de scroll**
   - Décaler les bornes de `!extra_columns` (SMW : `camera_x_limit_horz/vert`
     clampent `0+extra` … `$100−extra` ; niveaux à écran fixe : `STZ $1A`
     pour centrer).
   - Forcer le rendu de toute la largeur 512 (SMW `force_whole_render` sur les
     niveaux 1 écran).
   - Suivre le joueur en gardant le centre de la vue élargie ; gérer les
     cutscènes qui déplacent la caméra au-delà des bords de map (Secret of
     Mana : tables `reach` par map/ligne pour ne pas montrer la map voisine ni
     reboucler, repli sur les bords).
   - Décider quoi montrer au bord : contenu réel, tuile répétée/miroir,
     noir, ou repli 4:3 (fail-closed).

2. **BG / tilemap / streaming**
   - Élargir les fenêtres de streaming de colonnes et reconstruire les lignes
     sur 512 px (Secret of Mana : `$10000−!WS_EXT`, `256+!WS_EXT`, rows
     pleines, DMA en NMI ; ROM étendue à 4 Mo pour les tables).
   - Mettre à jour la tilemap pour les colonnes désormais visibles et gérer le
     rebouclage de la ring-buffer (DKC : largeur interne 368, streaming
     initial et continu).
   - **BG 32 tuiles** : il n'existe rien hors écran dans la tilemap ; soit on
     n'étend pas la couche (`autoHor`/off, comportement bsnes-hd), soit on
     change les données (SMW : niveaux réédités sous Lunar Magic + base BPS ;
     Secret of Mana : maps/art adaptés), soit on génère une présentation
     (shadow tilemap de DKC1Recomp).
   - Mode 7 : streaming séparé pour les ciels/panoramas (Secret of Mana,
     Flammie).

3. **Sprites, OAM, objets**
   - Élargir les tests de culling/activation (ex. SoM : `CMP #256+WS_EXT` /
     `#$10000−WS_EXT` ; SMW : spawn horizontal/vertical, tables
     `SUB_OFF_SCREEN`, drapeaux `$15A0`).
   - Propager le **9e bit de X** (tables `x-high`, `$14E0` ; sinon le sprite
     « saute » de l'autre côté), car les routines historiques ne manipulaient
     que 8 bits.
   - Drawers multi-parties (SoM : clip range + bit 8 pour le drawer C2),
     projectiles/effets/smoke/score/extended sprites (SMW consacre ~15 fichiers
     ASM aux sous-systèmes de sprites : sprites, spin, extended, minor,
     bounce, quake, cluster, shooters, generators, score, Yoshi, boss…).
   - Cacher proprement un slot « garé » (SoM `ws_piece_skip`) et les grands
     objets dont le centre est hors zone.
   - **Pièges** : un cull élargi ne suffit pas si l'émetteur OAM garde une
     comparaison non signée ou une limite native (snesrecomp P8) ; le budget
     scanline 32 sprites / 34 slivers doit être augmenté d'un slot par colonne
     de 8 px visible (DKC1Recomp) sinon des morceaux de sprites disparaissent ;
     les tables de « offscreen » du jeu doivent être élargies.

4. **Activation / spawn / despawn (souvent oublié)**
   - Élargir les ancres de spawn avec une marge (`margin + 32`, pas juste
     `margin`), doubler les tests : passe élargie limitée aux ennemis
     ordinaires, passe native pour les déclencheurs de progression/miniboss
     (sinon RNG et progression changent) — snesrecomp P9–P12.
   - Ne pas décaler les déclencheurs de staging de tuiles/CHR plus que la
     marge (sinon graphismes écrasés trop tôt) — P13.
   - Prévoir des kill-switches par fonctionnalité — P14.

5. **HUD / UI / fenêtres / HDMA**
   - Garder le HUD en 4:3 : soit désactiver l'extension de sa couche
     (`.bso` `autoHor`/`off` ; SoM `b:3 B:3 c:3 C:3`), soit le recentrer par
     patch. Attention aux HUD dessinés en sprites (non couverts par les
     réglages BG).
   - Effets HDMA (fenêtres circulaires, keyhole, boîtes de dialogue, météo,
     transitions) : les routines calculent en 256 px ; il faut les réécrire
     pour l'espace 512 (SMW `windowing_effects.asm`) et activer `S2` dans le
     BSO. Sinon, `ignore window outside` + repli x=128 masque les bords
     (utile pour FF VI, F-Zero).
   - Menus hi-res 512, écrans de transition, fades, menus/écrans de sauvegarde
     restent souvent en 4:3 (limitation documentée du patch SoM).

6. **Mécanique ROM**
   - Asar (65816), `freecode`/`freedata`, extension de ROM (SoM 4 Mo), mise à
     jour du checksum, puis BPS/IPS + BSO. Vérifier région/révision (CRC32/SHA-1/
     SHA-256) : un patch US ne s'applique pas à une traduction FR ni à un
     romhack. `wide-snes` exige même des niveaux réédités (base BPS + Lunar
     Magic).
   - Licence : les patchs communautaires ont leurs propres licences/auteurs ;
     ne pas embarquer leur contenu dans le dépôt sfcrecomp sans accord.

### 3.3 Check-list « sans bug » (issue des retours d'expérience)

- **4:3 bit-identique** : sans extension, le rendu et la simulation doivent
  être exactement les mêmes qu'avant (snesrecomp P16 ; DKC1Recomp le teste par
  hashes WRAM/VRAM/OAM/frame).
- **Simulation intacte** : idéalement, la vue large ne change ni la caméra
  logique, ni la collision, ni le RNG, ni les sauvegardes (approche
  « présentation » de DKC1Recomp ; à l'inverse le patch ROM DKC déplace la
  caméra et a dû corriger une longue liste de bugs : coordonnées des bananes,
  sondes de fin de niveau, sorties de caverne, groupes d'objets, etc.).
- **Fail-closed** : si une scène n'est pas reconnue/calibrée, afficher le 4:3
  centré plutôt qu'une marge fausse (DKC1Recomp).
- **Validation déterministe** : captures/replays par frame, comparaison
  couche par couche (BG/OBJ/backdrop), balayage exhaustif des scènes (SoM :
  397 entrées de map, 21 saves, 44 arènes de boss ; SMW : niveaux/boss/écrans
  titre/crédits). bsnes-hd est la référence de rendu ; Mesen2/MesenCE n'a pas
  de widescreen SNES documenté, donc le harnais Mesen actuel ne suffit pas
  pour valider les marges (tests synthétiques + captures de référence).

## 4. Deux voies pour sfcrecomp (recommandation : les combiner)

### Voie A — Patchs ROM BPS/IPS + BSO (réutilise l'écosystème)

- Appliquer le patch au ROM avant `recompile` (le manifeste est alors calculé
  sur le ROM patché ; le repli interpréteur couvre le code de patch non
  découvert). Ou appliquer le patch en mémoire au chargement si on découple le
  hash.
- Avantages : bénéficie immédiatement des patchs existants (SMW, Super Metroid,
  Secret of Mana, etc.) **à condition** que sfcrecomp reproduise les options
  bsnes-hd qu'ils utilisent (sprites `unsafe`, `S2`, config par BG, largeur
  `W`, `$FFE0`…).
- Limites : révisions vanilla uniquement (les 16 ROMs FR du dossier sont des
  traductions → patchs US inapplicables tels quels), couverture faible (une
  poignée de jeux complets), pas de patch pour la majorité des jeux, travail
  de portage par titre.

### Voie B — Widescreen natif « recomp » (overrides + présentation)

C'est ce que font les projets SNESRecomp (SMW, Zelda ALTTP, Mega Man X,
DKC1Recomp, Demon's Crest Recomp, etc.) :

- Passerelle d'overrides **idempotente et fail-loud** sur le C généré
  (`apply_overrides.py`, `dc_apply_widescreen_hooks.py`) : ancrée sur des
  motifs de code émis, elle élargit culls/spawns, corrige les comparaisons
  OAM et le bit 9, ajoute des slots sprites, etc. En mode natif (marge 0) les
  expressions injectées se réduisent aux constantes d'origine → 4:3
  bit-identique.
- Rendu : PPU avec espace supplémentaire (`PpuSetExtraSpace…`) + **shadow
  tilemap monde** pour les BG streamés (DKC1Recomp : cache keyé par coordonnée
  monde, prérempli depuis les données ROM, calibré sur l'image native,
  périodique pour les couches parallax, fallback transparent/4:3).
- Politique par scène : identité de scène (mode/zone/entrée/layout PPU) et
  gates ; kill-switches par fonctionnalité ; « défauts 4:3 » tant qu'une
  scène n'est pas prouvée.
- Avantages pour sfcrecomp : pas de modification du ROM ; toggles runtime ;
  compatible traductions/versions si les ancres sont des motifs ou des
  symboles ; les invariants P1–P16 de snesrecomp sont un guide prêt à l'emploi
  (phase de scroll lue sur le PPU, préremplissage des marges, périodique vs
  monde, clé de présentation sur le scroll rendu, gates de HUD, culls
  symétriques, OAM, spawn, staging, 4:3 bit-identique).
- Limites : toujours du travail par moteur/jeu (pas de génération automatique
  fiable), nécessite outillage de debug/traces et validation.

### Voie C — Générique pur (à faire d'abord, mais pas « complet »)

Implémenter la parité bsnes-hd (config BSO, sprites safe/unsafe/clip,
autoHor, ignore/stretch window, marqueurs) sans toucher aux jeux. Cela couvre
déjà correctement les scènes Mode 7 (F-Zero, Mario Kart, Pilotwings…) et des
scènes 2D à tilemap 64 tuiles ; documenter honnêtement que le reste demande
BSO + patchs/overrides. Les listes communautaires (~172 titres « potentiels »)
montrent l'étendue du « ça marche parfois » et la faiblesse des cas non
Mode 7 sans patch (sprites qui pop, HUD dupliqué, bordures qui rebouclent).

### Plan proposé pour sfcrecomp

1. **PPU/BSO (M5)** : ajouter `WidescreenConfig` par ROM (`.bso` + réglages
   F1), sprites dans les marges (safe/unsafe/clip + budget scanline étendu en
   option), config par BG (`autoHor`, lignes, crop, disable), fenêtres
   (ignore + fallback + stretch), largeur/aspect (`W`), marqueurs de debug,
   Mode 7 vs all. Tests unitaires synthétiques dans `ppu.rs` sur le modèle des
   tests widescreen existants.
2. **Pipeline ROM** : applicateur IPS/BPS, base CRC32/SHA-256, découverte
   `.bps`/`.bso` à côté de la ROM, application avant `recompile`, option CLI.
3. **Outils d'auteur** : import symboles `.sym`, trace PPU (BGMODE/BGSC/HOFS/
   VOFS/OAM/HDMAEN), recherche des variables caméra, captures/diff par frame,
   comparaison à bsnes-hd patché, gates de scène.
4. **Premiers profils/overrides** : commencer par un jeu Mode 7 (F-Zero déjà
   présent) puis un jeu 2D à BG 64 tuiles ; s'inspirer des patterns P1–P16 et
   des patchs SMW/SoM. Prévoir un format de profil par ROM (hash + BSO +
   règles/hook) et un mode « fail-closed » par défaut.
5. **Patches/traductions FR** : pour le corpus local (Chrono Trigger FR,
   FF VI FR, Secret of Mana FR, Zelda ALTTP FR…), les BPS US ne s'appliquent
   pas ; privilégier les overrides ancrés par motifs/symboles ou rejouer les
   patchs sur les ROMs traduites. Les RPG (batailles/menus 32 tuiles) gagnent
   peu hors Mode 7 ; prioriser les scènes Mode 7/64 tuiles.

## 5. Références

- SnesLab — *Widescreen* (dimensions, OAM 9 bits, fenêtres) :
  <https://sneslab.net/wiki/Widescreen>
- DerKoun — *bsnes-hd* (README : réglages, dimensions, BSO, technical) :
  <https://github.com/DerKoun/bsnes-hd>
  - rendu : `bsnes/sfc/ppu-fast/{background,object,line,mode7hd}.cpp`
  - overrides : `pack/gamefixes/*.bso`, patch Super Metroid
- Vitor Vilela — *wide-snes* (Super Mario World, sources ASM) :
  <https://github.com/VitorVilela7/wide-snes> (voir `BUILDING.md`,
  `super-mario-world/asm/`)
- ocesse — *Super Metroid Widescreen Patch* (thread, versions v0.2.1 → v0.3.10) :
  <https://forum.metroidconstruction.com/index.php?topic=5168.0>
- tidyhf — *Secret of Mana Widescreen Hack* (source asar 2 500 lignes, BSO) :
  <https://github.com/tidyhf/secret-of-mana-widescreen>
- elliotttate — *DKC-Widescreen-358x224* (patch ROM + WORKLOG détaillé) :
  <https://github.com/elliotttate/DKC-Widescreen-358x224/blob/main/docs/WORKLOG.md>
- elliotttate — *DKC1Recomp* (widescreen présentation, shadow tilemap,
  fail-closed, budget OAM) :
  <https://github.com/elliotttate/DKC1Recomp/blob/main/docs/WIDESCREEN.md>,
  `docs/WIDESCREEN_PLAYBOOK.md`, `docs/WIDESCREEN_CAMERA_AUDIT.md`
- elliotttate — *snesrecomp* (framework, `docs/WIDESCREEN_PATTERNS.md` P1–P16,
  `runner/src/widescreen.{h,c}`, `runner/src/snes/ppu.c`) :
  <https://github.com/elliotttate/snesrecomp>
- Exemples d'overrides générés : `magnopaz/DemonsCrestSNESRecomp`
  (`tools/dc_apply_widescreen_hooks.py`), `mstan/ZeldaAlttPSNESRecomp`,
  `mstan/SuperMarioWorldRecomp`, `mstan/MegaManXSNESRecomp`
- Autres portages natifs avec widescreen : `TemplarServant/BelthasarProject`
  (Chrono Trigger, C), `rages4calm/BreathOfFire2SNESRecomp`,
  `rages4calm/earthbound-companion`, `1weell/DKC2Recomp-Switch`
  (`docs/WIDESCREEN_DIAGNOSTICS.md`)
- Patchs partiels / limites : `Raid-rgb/Earthbound-Widescreen-patch-for-BSNES-HD`
  (BG corrects mais sprites qui pop aux bords), `snaphat/final_fantasy_vi_widescreen`
- Listes de compatibilité : GameFAQs (bsnes-hd beta 10.6), Codex Gamicus
  (172 titres « potentiels »)
- Outillage générique de recherche de caméra (autres consoles) :
  `monteslu/romdev` (scan/track de champs caméra, approche automatisable)
- MesenCE (pas d'option widescreen SNES documentée) :
  <https://github.com/nesdev-org/MesenCE>

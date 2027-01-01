# C5 — shadow tilemap monde (étape 1 : capture seule)

*Preuve de concept locale hors dépôt — 2027-01-01. Aucun changement du PPU,
du cœur ou du codegen n'est nécessaire pour cette étape ; le rendu reste
branché sur les cartes natives.*

## Résumé et décision

L'étape 1 demandée est réalisée sur *Aladdin* local : un profil d'overrides
hors dépôt capture les écritures de tuiles du jeu dans une **shadow tilemap
monde** C (2 couches, coordonnées de tuiles monde), sans lire/écrire le bus
ni consommer de cycles émulés, puis compare la shadow aux cartes natives.

Résultats principaux :

- **Parité fenêtre `[48,207]`** : 0 écart sur les 2048 cellules/layer de la
  carte native, à 5 checkpoints de la scène 2481..2580 (état frame 2480) ;
- **Hors fenêtre** (frame 2740, `$19E5=352` > 207) : 0 écart sur la fenêtre
  native 64×32 (incluant le raccord de tuile 64, sans alias) ; les colonnes
  visibles non encore dessinées par le jeu restent **invalides** (aucune
  tuile inventée) ;
- **Coût** : O(1) par mot de tuile écrit, mémoire statique bornée (~2,8 Mo),
  maximum observé 32 mots/frame en scène (1 colonne), 4 224 mots sur la
  frame de remplissage initiale ; pas d'écart mesurable de temps headless ;
- **Déterminisme et non-régression** : shadow identique octet pour octet
  entre deux runs (boot complet et reprise d'état), hashes/pixels 4:3 et
  wide identiques au profil existant, centre 256×224 inchangé.

**Décision A/B** : l'option A (reprojection hooks seuls dans l'anneau VRAM)
n'est **pas retenue seule** en l'état : la capture est fiable et bornée,
mais le jeu ne dessine à l'avance que sa fenêtre native et les lignes/colonnes
hors de cette fenêtre laissent des trous valides/invalides qu'une simple
reprojection afficherait en backdrop ou demanderait de dupliquer le
streaming. **Recommandation : spécifier l'option B** (fournisseur optionnel
de tuiles monde côté PPU, spécification minimale ci-dessous) en réutilisant
cette couche de capture ; aucun changement cœur n'est appliqué dans cette
tranche.

## Méthode de capture

Profil local : `~/Projets/sfcrecomp-local/c5/c5_capture.overrides.json`
(base : profil pilote `range_wide` + `view_box_wide`, plus la fonctionnalité
`c5_shadow` — 21 règles, 3 fonctionnalités au total). Scripts locaux :
`c5/make_seed.py`, `c5/verify_shadow.py`. Harnais : `probe/` local existant
avec dumps WRAM/VRAM et `C5_DUMP_PATH`/`C5_SEED_PATH`.

### Ancres utilisées (codegen `83bec4d`)

| Rôle | Routine / ancre | Fichier généré | Effet |
|---|---|---|---|
| Reset scène | `LayersFill` `81:C060` (`PH D`) | `bank_81_3.c` | vide shadow + compteurs (chargement/changement de niveau) |
| Début frame | `LayersScroll` `81:C1FA` (`PHP`) | `bank_81_3.c` | charge le seed si reprise d'état sans `LayersFill` |
| Fin frame | `LayersScroll` `81:C274` (`PLP`) | `bank_81_3.c` | clôture les compteurs de frame |
| Colonne | `LayerDrawColumn` `81:C2E7` map, `C2EC` block, `C2F1` half, `C2F6` longueur, `C330` mot de tuile, `C380` commit | `bank_81_3.c` | mémorise les champs du bord puis les 32 mots écrits dans `LAYER_COLUMN_BUF`, commit en coordonnées monde |
| Ligne | `LayerDrawRow` `81:C38A` map, `C38F` block, `C394` half, `C399` longueur, `C3CE` mot de tuile, `C41B` commit | `bank_81_3.c` | idem pour `LAYER_ROW_BUF` (32/38/68 mots selon couche/niveau) |
| Tuiles dynamiques | `TileChangesApply` `81:99E7`/`99EC` x/y, `9A09` invalidation après écriture `level_tiles`, `9A71` mot de quart | `bank_81_2.c` | invalide le bloc 2×2 puis réécrit les quarts visibles ; 0 événement sur les routes testées |

`LayerQueueColumn/Row`, `LayerSetup`, `EdgeStep*` et `LayersCopyToVram` ne
sont pas hookés : ils déplacent les bords/recopient les buffers mais
n'écrivent pas de nouveau mot de tuile ; leurs effets sont déjà reflétés
dans les champs `EDGE_MAP/BLOCK/HALF` lus par `LayerDrawColumn/Row`, et le
remplissage initial passe par `LayerDrawColumn` dans `LayersFill`.

Les hooks sont du C pur sur `SfcCpuState` : aucune lecture/écriture
`rt->read8/write8`, aucun cycle ajouté. L'état partagé entre les unités de
compilation générées est porté par des symboles faibles GCC (PoC local
uniquement ; une intégration produit utilisera un état moteur/PPU dédié).

### Modèle de données

- Grille fixe par couche : `2 × 352 × 1344` cellules (origine tuile
  `(-64,-32)`), `uint16_t tile` + bit `valid` ; ~2,8 Mo statiques, aucun
  `malloc`, garde de bornes (`oob`), compteur de cohérence de longueur
  (`bad_len`).
- Décodage monde depuis un bord : `map_base` par couche (`0x0000`/`0x0400`),
  `rel = EDGE_MAP - map_base`, colonne/écran = `(rel & 0x3E)>>1`, ligne =
  `rel>>6`, métatile dans l'écran depuis `EDGE_BLOCK`, demi-tuile depuis
  `EDGE_HALF` → `(tx,ty)` monde.
- `LayerDrawColumn` écrit `(tx, ty+i)` pour `i=0..longueur-1` ; `LayerDrawRow`
  écrit `(tx+i, ty)`. Chaque écriture met à jour `valid/tile`, compte les
  recouvrements identiques/différents, et incrémente les compteurs de frame.
- Reconstruction : **boot complet** depuis `LayersFill` (remplissage 66
  colonnes puis streaming) ; **reprise d'état frame 2480** via seed binaire
  construit par `make_seed.py` depuis la VRAM native (`world 0..63 × rows
  31..62`, 4096 cellules), chargé une fois au premier `LayersScroll`.

## Résultats

### 1. Parité avec la carte native dans la fenêtre `[48,207]`

Scène 2481..2580 depuis l'état frame 2480 avec seed VRAM natif ; checkpoints
à N = 1, 25, 50, 75, 100 frames (5 processus séparés, même état/seed) :

| Mesure | Résultat |
|---|---|
| Parité layer0 monde x 0..63 × y 31..62 | 2048 cellules vérifiées, **0 manquante, 0 écart**, aux 5 checkpoints |
| Parité layer1 idem | 2048 cellules vérifiées, **0 manquante, 0 écart**, aux 5 checkpoints |
| Hashes des préfixes 1..N vs référence wide | identiques aux 5 checkpoints |
| Intégrité shadow | `oob=0`, `bad_len=0`, `overwrites_diff=0` |
| Boot complet 0→2580 sans seed | parité layer0 et layer1 2048/2048, **0 écart** ; `scene_resets=1`, `seed_loads=0` ; 2112 cellules/layer (66 colonnes initiales `-2..63`) |
| État frame 2580 (100 frames, seed) | 2048 cellules/layer ; `seed_cells=4096`, `seed_loads=1` ; 25 colonnes redessinées (800 mots) toutes identiques (`overwrites_diff=0`) |

### 2. Cohérence hors fenêtre (frame 2740, `$19E5=352`)

Route locale depuis frame 2480 sur 260 frames avec sauts
(`… right:50 right+b:10 right:95`) : frame 2740, `$19E5=352` (> 207),
layer0 scroll 354, layer1 scroll 177, `vofs=256`.

| Mesure | Résultat |
|---|---|
| Étendue shadow layer0 | tuiles monde x 0..77 × y 31..62 (2496 cellules) ; layer1 x 0..63 (2048) |
| Parité fenêtre native layer0 x 14..77 (64 colonnes) | **2048 vérifiées, 0 manquante, 0 écart** (inclut le raccord x=63→64) |
| Parité fenêtre native layer1 x 0..63 | **2048 vérifiées, 0 manquante, 0 écart** |
| Absence de rebouclage | monde x 64..77 vs alias x 0..13 : **346 cellules distinctes**, 102 identiques (motifs coïncidents) ; coordonnées monde séparées, pas d'écrasement mod 64 |
| Tuiles inventées | aucune : cellules non dessinées restent `valid=0` ; vue large layer0 tx 38..81 : 40 colonnes couvertes, **trous 78..81 invalides** |
| Intégrité | `oob=0`, `bad_len=0`, `overwrites_diff=0`, `tile_changes=0` |

Test complémentaire des **lignes** (même état/seed, route frame 2740 avec
`vofs=213`, scroll 248) : `row_draws=10` (5/layer), étendue y 26..62,
`max_frame_ops=138`, `max_frame_rows=2`, `bad_len=0`, `oob=0` ; parité des
cellules capturées dans les fenêtres natives : layer0 x 3..66 × y 26..57
(1864 vérifiées, **0 écart**, 184 cases non dessinées laissées invalides),
layer1 x 17..80 × y 26..57 (1588 vérifiées, **0 écart**).

### 3. Coût et déterminisme

| Mesure | Résultat |
|---|---|
| Coût par frame (scène 100 frames) | max **32 mots/frame** (1 colonne), moyenne 8 mots/frame ; `max_frame_cols=1`, `max_frame_rows=0` |
| Coût chargement niveau | 4 224 mots sur la frame de `LayersFill` (132 colonnes × 32) ; 5 312 mots au total sur 663 frames de boot |
| Coût lignes | max 138 mots/frame, 2 lignes/frame sur la route verticale |
| Mémoire | ~2,8 Mo statiques (grille + valid), pas d'allocation par frame |
| Temps headless (scène 100 frames, 5 mesures) | baseline 1,218 s médian ; capture 1,218 s médian (bruit de quantification ~50 ms) |
| Temps headless (boot 2580 frames) | baseline 23,293 s ; capture 23,125 s (même ordre, aucun surcoût mesurable) |
| Déterminisme | boot complet 2580 deux runs : shadow identique octet pour octet (payload) ; reprise état 100 frames deux runs : dump `.c5` identique octet pour octet ; reset `LayersFill` déterministe |

### 4. Non-régression du profil existant

- Profil capture actif, boot complet 2580 frames : **2580/2580 hashes
  identiques** au profil C4 sans capture (`range_wide` + `view_box_wide`).
- Scène 100 frames, capture active : 4:3 et wide `s0` **100/100 frames
  identiques octet pour octet** aux références (donc centre 256×224 à
  0 diff) ; hash wide = référence.
- `SFCRECOMP_WS_C5_SHADOW=0` ou `SFCRECOMP_WS=0` : hashes de référence,
  aucun dump shadow produit ; les règles `range_wide`/`view_box_wide`
  restent appliquées et inchangées.

## Limites restantes

- **Rendu non branché** : la shadow n'est lue par aucun chemin de rendu ;
  aucun fichier cœur/PPU/CLI n'est modifié.
- **Reprise d'état** : le seed VRAM natif de frame 2480 est produit par le
  harnais local ; une intégration réelle doit reconstruire la shadow depuis
  l'état de niveau/carte ou sauvegarder la shadow dans les états. Le seed
  actuel ne contient pas les colonnes hors niveau `-2,-1` du boot complet.
- **Streaming incomplet pour la vue large** : le jeu ne dessine à l'avance
  que sa fenêtre native ; à scroll 352, 4 colonnes visibles (78..81) ne sont
  pas encore dessinées et restent invalides. Une reprojection A devrait donc
  soit étendre le streaming, soit préremplir depuis la carte de niveau/zone
  (fail-closed sinon).
- **Tuiles dynamiques** : les hooks `TileChangesApply` sont en place
  (invalidation 2×2 + quarts) mais `tile_changes=0` sur toutes les routes
  testées ; ce chemin n'est donc pas validé dynamiquement. Les tuiles
  animées/CHR hors tilemap ne sont pas couvertes.
- **Couverture monde** : grille statique bornée (`1344×352` tuiles,
  suffisante pour les niveaux Aladdin mais fixe), couche parallaxe périodique
  non traitée comme un cas spécial (seules les écritures réelles sont
  capturées), lignes non dessinées laissées invalides, pas de gestion des
  palettes/CHR ni des fenêtres.
- **PoC local** : état partagé entre unités de compilation via symboles
  faibles GCC, profil lié à la ROM/hash local hors dépôt, aucune donnée
  commerciale versionnée.

## Recommandation A/B et spécification minimale option B

**A (reprojection hooks seuls)** : utile comme banc d'essai, mais insuffisant
seul pour un rendu continu : il faudrait recopier/réécrire l'anneau 64×32 à
partir de la shadow tout en coexistant avec les écritures DMA natives, gérer
les trous de streaming, les lignes partielles et les deux écrans 32×32 ; le
coût et les risques de conflit VRAM sont élevés.

**B (fournisseur de tuiles monde optionnel côté PPU)** : recommandé. La
capture ci-dessus fournit déjà la source de tuiles ; il reste à définir une
API minimale, sans modifier le rendu 4:3 ni le cœur dans cette tranche :

- **API** : enregistrer un fournisseur optionnel par couche BG
  `bool provider(void *ctx, uint8_t layer, int32_t tile_x, int32_t tile_y,
  uint16_t *word)` (ou fonction C exposée par le runtime recomp) ; le PPU
  l'interroge uniquement en marge wide quand `frame_margin > 0` et que la
  fonctionnalité est activée ; `word` réutilise le format tuile SNES
  (tile/palette/priorité/flips) dans le pipeline large existant.
- **Coordonnées** : le PPU calcule la tuile monde à partir du scroll de la
  ligne (`bg_hofs`/`bg_vofs`, HDMA comprise) et de la colonne large ; pour
  les fonds périodiques, le fournisseur applique sa période avant lecture.
- **Fail-closed** : si le fournisseur est absent, désactivé, ou renvoie
  `false`, le PPU garde le comportement actuel (`wide_column_in_map` /
  backdrop) ; à `frame_margin == 0`, aucun appel, chemin natif
  bit-identique.
- **Intégration** : le runtime fournit le contexte/état shadow au PPU
  (capture ou carte niveau) ; chargement d'état/scène déclenche
  reconstruction/reset déterministe ; pas d'allocation dans la boucle de
  pixels, cache par ligne/frame borné.
- **Tests minimaux** : marge 0 bit-identique ; tuile valide/invalide →
  fallback backdrop sans rebouclage ; palette/priorité/flips ; continuité
  de tuile au raccord 64 ; déterminisme et coût par ligne borné ; tests
  synthétiques PPU uniquement (aucune ROM commerciale).
- **Fichiers pressentis (hors périmètre actuel)** :
  `crates/sfcrecomp-core/src/ppu.rs` et `widescreen.rs` pour le point
  d'échantillonnage/flag, `crates/sfcrecomp-recomp/src/runtime.rs` pour le
  pont ; à spécifier et valider dans une tranche dédiée.

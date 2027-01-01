# C5 — shadow tilemap monde et fournisseur de tuiles PPU (option B)

*Étape 1 : capture seule hors dépôt. Étape 2 : API PPU optionnelle,
tests synthétiques et pont runtime local. 2027-01-01.*

## Résumé

L'option B est implémentée et validée sur *Aladdin* local :

- **API cœur** (`widescreen.rs`, `ppu.rs`) : fournisseur optionnel
  `WorldTileProvider` installé sur le PPU, interrogé **uniquement** dans
  les marges élargies (`frame_margin > 0`), jamais dans le centre natif ni
  en 4:3. Le mot SNES retourné (tuile/palette/priorité/miroirs) réutilise
  le pipeline CHR/couleur existant. `None`, fournisseur absent ou
  désactivé retombe sur l'anneau VRAM dans la carte ou le backdrop hors
  carte (fail-closed, aucun rebouclage ni tuile inventée).
- **Coordonnées monde** : dérivées du scroll de ligne (`bg_hofs`/`bg_vofs`,
  HDMA comprise) et de la position virtuelle, sans réduction modulo la
  carte. Les modes 0/1/3 à tuiles 8×8 sans grandes tuiles 16×16 sont
  couverts ; modes 2/4/5/6/7 et grandes tuiles conservent le chemin
  historique.
- **Tests synthétiques** : 9 tests PPU dédiés (marge 0 bit-identique et
  zéro appel, marges seules, palette/priorité/H-V flips, raccord 64,
  repli `None` identique au fail-closed existant, scroll par ligne/HDMA,
  modes non gérés, transitoire au reset, coût borné/déterministe) ; tests
  existants 64 tuiles et trames Mode 7 mixtes inchangés.
- **Pont runtime local** (`runtime.rs`) : si le manifeste déclare la
  fonctionnalité `c5_shadow` et que la bibliothèque exporte
  `sfc_c5_world_tile`/`sfc_c5_reset_state`, le runtime installe un
  fournisseur C5 dans le PPU. Kill-switch `SFCRECOMP_WS_C5_SHADOW=0` (ou
  `SFCRECOMP_WS=0`). Reset déterministe au chargement d'état et au reset
  PPU, reconstruction au changement de niveau par le hook `LayersFill`.
- **Validation locale Aladdin** (hors dépôt) : scène `[48,207]`
  **100/100 frames identiques octet pour octet** (centre et cadre complet)
  à la référence wide ; hors fenêtre frame 2740 (scroll 352) les colonnes
  valides remplissent la marge droite sans rebouclage, les trous restent
  backdrop ; 4:3 identique sur les scènes et le boot complet ; shadow
  déterministe ; coût par frame borné (~43 008 requêtes/frame, pas de
  surcoût mesurable).
- **Limites** : pont lié au contrat local (`c5_shadow` + symboles C5,
  profil/seed hors dépôt, état faible GCC de validation) ; grille monde
  statique 2×352×1344 ; pas de persistance de la shadow dans les save
  states ; chemin tuiles dynamiques non exercé ; pas de cache par tuile
  (une requête par pixel de marge, coût linéaire borné).

## Étape 2 — API PPU option B

### Contrat public

```rust
pub trait WorldTileProvider: fmt::Debug + Send + Sync {
    fn tile_word(&self, layer: usize, tile_x: i32, tile_y: i32) -> Option<u16>;
}

impl Ppu {
    pub fn set_world_tile_provider(&mut self, provider: Option<Arc<dyn WorldTileProvider>>);
    pub fn has_world_tile_provider(&self) -> bool;
}
```

- Le mot retourné est le mot de tilemap SNES standard : bits 0–9 index de
  tuile, 10–12 palette, 13 priorité, 14 miroir H, 15 miroir V.
- Le fournisseur est **transitoire** : non sérialisé dans les save states,
  remis à `None` par `Ppu::reset()` (un PPU relu depuis un état est
  reconstruit sans fournisseur). Le runtime propriétaire le réinstalle.
- `Arc<dyn WorldTileProvider>` garde `Ppu: Clone + Debug + Send + Sync`.

### Coordonnées et échantillonnage

Pour un pixel virtuel `x` d'une marge (`x < 0` ou `x >= 256`) sur la ligne
courante :

- `sx = mosaic ? floor(x / taille_mosaic) * taille_mosaic : x` ;
- `hscroll = bg_hofs[layer]`, `vscroll = bg_vofs[layer]` (valeurs de la
  ligne, latches HDMA déjà appliqués par le bus/PPU) ;
- `real_y = real_y_for_fetch(layer, false)` (scanline, entrelacement et
  mosaic vertical compris) ;
- `tile_x = floor((sx + hscroll) / 8)`, `tile_y = floor((real_y + vscroll) / 8)`.

Aucune coordonnée n'est réduite modulo 64 : une couche périodique doit
appliquer sa période dans son fournisseur. Le PPU ne consulte le
fournisseur que si toutes les gardes sont vraies : `frame_margin > 0`,
fournisseur installé, mode BG `0`, `1` ou `3`, et bit de grandes tuiles
16×16 de la couche à 0. Les modes 2/4 (offset par tuile), 5/6 (hi-res) et
7 (Mode 7) ainsi que les grandes tuiles gardent le chemin existant. Les
couches masquées (`TM`/`TS`) et le centre natif (prélecture `sample_bg`)
ne l'interrogent jamais.

Le mot fourni passe par `load_tile_with_word`, partage exact du chemin
`load_tile_direct` pour les plans CHR, puis par le même décodage
`tile_pixel_color`, palette, rang de priorité et mélange large. Un
`Some(word)` remplace la lecture de tilemap mais pas le CHR/CGRAM.

### Repli fail-closed et coût

Ordre de décision dans `sample_bg_wide` :

1. `world_tile_provider_word` retourne `Some(word)` → tuile fournisseur ;
2. sinon `wide_column_in_map` accepte la colonne → anneau VRAM existant ;
3. sinon → transparent/backdrop (jamais de rebouclage ni de tuile inventée).

Coût par ligne visible : au plus `2 × marge` appels par couche BG
étendue (96 en W48), soit une borne indépendante du contenu de la carte.
Aucune allocation dans le chemin pixel ; le fournisseur est appelé par
pixel (pas de cache par tuile dans cette tranche). La séquence d'appels ne
dépend que du scroll, du mosaic et des couches activées.

### Tests synthétiques (`ppu.rs`)

| Test | Couverture |
|---|---|
| `world_tile_provider_not_called_and_bit_identical_at_margin_zero` | marge 0 : 0 appel, hash de trame identique, appels latéraux ignorés |
| `world_tile_provider_called_only_in_wide_margins_not_center` | centre natif et couches masquées : 0 appel ; marges : `2×marge` |
| `world_tile_provider_uses_snes_word_palette_priority_and_flip` | palette, bit priorité/rang, HFLIP, VFLIP, H+V |
| `world_tile_provider_falls_back_or_fills_across_64_tile_seam` | tuile 63 dans la carte / tuile 64 hors carte, `None` → backdrop, retrait → anneau |
| `world_tile_provider_none_matches_existing_fail_closed_backdrop` | repli identique au comportement existant pour 5 scrolls |
| `world_tile_provider_tracks_line_scroll_and_hdma_latches` | coordonnées mises à jour par scroll H/V et latches par ligne |
| `world_tile_provider_ignored_for_unsupported_modes_and_large_tiles` | gardes modes 2/4/5/6/7 et grandes tuiles |
| `world_tile_provider_is_transient_across_ppu_reset` | fournisseur effacé au reset PPU |
| `world_tile_provider_per_line_cost_bounded_and_deterministic` | 96 appels/ligne, deux rendus et journaux identiques |

## Pont runtime recompilé

Dans `crates/sfcrecomp-recomp/src/runtime.rs` :

- au chargement, si le manifeste contient la fonctionnalité `c5_shadow`,
  le runtime cherche les symboles optionnels `sfc_c5_world_tile` et
  `sfc_c5_reset_state` dans la bibliothèque générée. Absence de l'un des
  deux → aucun fournisseur installé, comportement PPU historique ;
- le fournisseur enveloppe l'appel C et un `AtomicBool` synchronisé sur le
  bit de fonctionnalité courant (portes de scène + kill-switch). Désactivé,
  il retourne `None` **sans appel C** ;
- `Ppu::reset()` et le rechargement d'état recréent un PPU sans
  fournisseur. Au pas suivant, le runtime appelle `sfc_c5_reset_state()`
  puis réinstalle le fournisseur : l'état monde repart de zéro de façon
  déterministe, puis le jeu recharge son seed ou reconstruit au
  `LayersFill` de niveau ;
- le fournisseur garde un `Arc<Library>` : la bibliothèque reste chargée
  tant que le PPU peut l'appeler ;
- kill-switch dédié : `SFCRECOMP_WS_C5_SHADOW=0` (mécanisme générique
  `SFCRECOMP_WS_<FEATURE>`) ou global `SFCRECOMP_WS=0`. Les hooks C5 et le
  fournisseur sont coupés ensemble ; `range_wide`/`view_box_wide` restent
  inchangés.

Contrat C local (profil hors dépôt) :

```c
SFC_EXPORT int  sfc_c5_world_tile(uint32_t layer, int32_t tile_x,
                                  int32_t tile_y, uint32_t *out_word);
SFC_EXPORT void sfc_c5_reset_state(void);
```

Le profil local `~/Projets/sfcrecomp-local/c5/c5_capture.overrides.json`
garde les 21 règles de capture de l'étape 1 (3 fonctionnalités, 2 portes
`range_wide`/`view_box_wide`), ajoute l'API ci-dessus et des compteurs de
requêtes. Le hi-res, les grandes tuiles, les modes hors périmètre et les
trous restent hors fournisseur ou en repli.

## Validation locale Aladdin (hors dépôt)

Harnais : projet recompilé local avec le profil C5, état frame 2480 +
seed VRAM natif (`C5_SEED_PATH`), BSO pilote, probe headless. Aucune ROM,
aucun hash ni profil commercial n'est versionné.

### Scène `[48,207]` (100 frames, état 2480 + seed)

| Mesure | Résultat |
|---|---|
| Cadre wide complet et centre vs référence `SFCRECOMP_WS_C5_SHADOW=0` | **100/100 frames identiques octet pour octet**, 100/100 hashes identiques, 0 pixel différent |
| Shadow | 2048 cellules/layer, parité cartes natives **0 écart**, 800 écritures, `seed_loads=1`, `seed_cells=4096`, `oob=0`, `bad_len=0`, `overwrites_diff=0` |
| Requêtes fournisseur | 4 300 800 sur 100 frames (43 008/frame = 2 couches × 96 px × 224 lignes), 4 232 164 hits, 68 636 replis `None` ; max compté 49 536/frame (borne théorique 4 couches : 86 016) |
| 4:3 même scène | **100/100 frames identiques**, **0 requête** |

### Hors fenêtre : frame 2740 (`$19E5=352`, 260 frames depuis l'état 2480)

Route locale : scène 105 frames + `right:50 right+b:10 right:95`.
Fin : `bg_hofs=[352,440]`, `bg_vofs=[256,256]`, scroll WRAM `$19E5=352`.

| Mesure | Résultat |
|---|---|
| Shadow layer0 | tuiles x 0..77 × y 31..62 (2496 cellules) ; layer1 x 0..63 (2048) |
| Parité fenêtres natives | layer0 x 14..77 et layer1 x 0..63 : 2048/2048, **0 écart** |
| Absence de rebouclage | monde 64..77 vs alias 0..13 : **346 cellules distinctes**, 102 identiques ; coordonnées séparées |
| Trous | tx 78..81 invalides, aucune tuile inventée |
| Effet wide vs référence kill-switch | centre **0 diff**, marge gauche 0 diff (contenu anneau identique), marge droite : 3456 pixels modifiés uniquement sur les colonnes de sortie **304..319** (16 px = tuiles monde valides 76..77) ; colonnes **320..351** (trous 78..81) **0 diff**, backdrop fail-closed |
| Requêtes | 11 182 080 (260 × 43 008), 10 138 857 hits, 1 043 223 replis ; max 49 536/frame |
| Déterminisme | deux runs : hashes 260/260 identiques, shadow identique octet pour octet, frame finale identique |
| 4:3 même route | **260/260 hashes identiques**, frame finale identique, **0 requête** |
| Intégrité | `oob=0`, `bad_len=0`, `overwrites_diff=0`, `tile_changes=0` |

### Coût, boot et non-régression

| Mesure | Résultat |
|---|---|
| Temps headless, scène 100 frames (5 mesures) | médiane référence 1,271 s ; fournisseur actif 1,264 s (écart dans le bruit) |
| Temps headless, route 260 frames (3 mesures) | médiane référence 3,233 s ; fournisseur actif 3,220 s |
| Boot complet 2580 frames, wide, scène 2481..2580 | **100/100 hashes identiques** à la référence, frame finale identique ; shadow : `scene_resets=1`, `seed_loads=0`, 2112 cellules/layer, parité 2048/layer **0 écart**, 4 224 mots au remplissage initial |
| Boot complet wide hors fenêtre validée | 274 frames (1924..2473) ont des marges différentes de la référence C4 : le fournisseur remplit les colonnes monde valides hors anneau natif, comportement option B voulu ; centre/état inchangés (prouvé par le boot 4:3) |
| Boot complet 4:3 | **2580/2580 hashes identiques**, frame finale identique, **0 requête** |
| Kill-switch `SFCRECOMP_WS_C5_SHADOW=0` | aucun dump shadow, cadres wide identiques à la référence C4/étape 1 |

### Limites restantes

- **Contrat de pont local** : le nom de fonctionnalité `c5_shadow`, les
  symboles C5 et le format de seed sont un contrat de profil local hors
  dépôt ; une intégration produit déclarera le fournisseur dans le
  manifeste/config et portera l'état monde dans le moteur plutôt que dans
  des symboles faibles GCC.
- **Reprise d'état** : la shadow n'est pas sérialisée dans les save states ;
  le seed VRAM local (`C5_SEED_PATH`) est fourni par le harnais. Le runtime
  réinitialise l'état C puis réinstalle le fournisseur, mais une reprise
  réelle doit reconstruire la shadow depuis l'état de niveau ou la
  persister.
- **Couverture monde** : grille statique 2×352×1344 tuiles, couches 0/1,
  modes 0/1/3 tuiles 8×8 sans grandes tuiles ; pas de gestion des tuiles
  dynamiques validée dynamiquement (`tile_changes=0` sur les routes), ni
  des palettes/CHR/fenêtres au-delà du pipeline PPU existant.
- **Streaming incomplet** : les colonnes non encore dessinées par le jeu
  restent invalides et affichées en backdrop ; aucune extrapolation.
- **Coût** : un appel fournisseur par pixel de marge et par couche
  (linéaire borné) ; un cache par ligne/tuile pourra réduire les appels
  sans changer le contrat.
- **Recompilation avec découverte étendue** : le profil C5 local
  (21 règles, 3 fonctionnalités) se réapplique sur le projet Aladdin à
  8413 blocs / 26808 instructions issu de l'extension validée des tables
  de waits ([CODEGEN-TABLES.md](CODEGEN-TABLES.md)) ; les 600 premières
  trames de boot locales donnent 600/600 hashes identiques
  interpréteur/recompilé.

## Étape 1 — capture de la shadow (historique)

L'étape 1 avait validé la source de tuiles sans toucher au PPU :
capture C pure dans le profil local (hooks `LayersFill` 81:C060,
`LayersScroll` 81:C1FA/C274, `LayerDrawColumn` 81:C2E7..C330,
`LayerDrawRow` 81:C38A..C41B, `TileChangesApply` 81:99E7..9A71), sans
lecture/écriture bus ni cycle émulé.

Modèle : grille fixe par couche `2 × 352 × 1344` cellules (origine tuile
`(-64,-32)`, ~2,8 Mo statiques), `tile` + bit `valid`, écriture O(1),
garde de bornes et compteurs d'intégrité. Reconstruction par boot complet
(`LayersFill` + streaming) ou reprise d'état via seed VRAM natif
(`make_seed.py`, `verify_shadow.py` locaux).

Résultats étape 1 conservés : parité 2048 cellules/layer **0 écart** dans
la fenêtre et hors fenêtre (frame 2740, sans alias), 32 mots/frame max en
scène, 4 224 mots pour le remplissage initial, shadow déterministe,
hashes 4:3/wide inchangés sans fournisseur. L'option A (reprojection dans
l'anneau) avait été écartée au profit de l'option B, réalisée ci-dessus.

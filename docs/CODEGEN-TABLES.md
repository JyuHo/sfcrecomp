# Découverte de code et tables du codegen

*Couverture des routines 2D (TaskCreate/TaskExec, tables de saut, OAM et
placements) — 2027-01-01.*

`crates/sfcrecomp-recomp/src/codegen.rs` découvre récursivement les blocs à
partir des vecteurs d'interruption, puis génère un fichier C par paquet de
512 blocs et un manifeste. Cette note documente les règles de découverte
ajoutées pour couvrir les routines 2D appelées par tâches inline, ainsi que
leurs bornes et leur caractère fail-closed.

## Découverte legacy et découverte étendue

`generate_c` exécute deux découvertes :

1. **legacy** (`enhanced = false`) : comportement historique exact ;
2. **étendue** (`enhanced = true`) : ajoute les cibles inline, les sauts de
   tables `$FFFF` et le filtrage ROM direct.

Les blocs legacy sont émis **en premier**, avec leurs noms de fonctions et
leurs fichiers `bank_XX_N.c` inchangés. Les blocs supplémentaires de la
découverte étendue sont ajoutés ensuite, sans renuméroter les fichiers
existants. Les ancres des profils d'overrides restent donc valides et
`CODEGEN_VERSION` reste à `1`. Une recompilation reste nécessaire pour que
le manifeste et `dispatch.c` incluent les nouveaux blocs.

## Entrées et bornes

| Mécanisme | Règle | Borne / arrêt |
|---|---|---|
| Racines | Vecteurs reset/NMI/IRQ/BRK/COP/ABORT et modes associés | Ensemble fini |
| Flux linéaire, branches, `JSR/JSL`, retours | Décodage des instructions supportées | `MAX_NODES = 60_000` par découverte ; arrêt propre si dépassé |
| Tables `JMP/JSR (abs,X)` | Entrées 16 bits dans la banque courante | 64 entrées max, `MAX_DELTA = 0x1000`, arrêt sur cible invalide ou hors zone |
| Trous de tables indexées par kind | Les cases `$FFFF` sont sautées en découverte étendue | Même borne de 64 entrées et même `MAX_DELTA` |
| Arguments inline après `JSL` | 3 octets (`dl cible`) ou 5 octets (`db param ; dl cible`) | Signature `TSC ; TCD` dans les 12 premiers octets de la routine appelée, un seul candidat retenu (le plus court), cible et reprise validées |

### Arguments inline (`TaskCreate` / `TaskExec`)

Sur Aladdin, les tâches sont créées par un `JSL` vers une routine qui fait
`TSC ; TCD` pour lire ses arguments sur la pile, puis revient sur l'adresse
suivant les octets de données inline. Sans traitement, ces octets sont
décodés comme du code et masquent l'entrée de tâche et la suite de la
routine appelante.

`scan_inline_jsl` n'active l'extraction que si la routine appelée contient
`3B 5B` (`TSC ; TCD`) dans ses 12 premiers octets ROM. Elle essaie dans
l'ordre `dl cible` (3 octets, reprise `next_pc + 3`) puis `db param + dl
cible` (5 octets, reprise `next_pc + 5`). La cible et la reprise doivent :

- être des adresses ROM directes valides (`rom_byte_direct`) ;
- ne pas déborder de la banque par repli `u16` ;
- décoder leur première instruction avec les opcodes supportés.

Le premier candidat valide est retenu : les deux candidats éventuellement
valides ne sont pas émis simultanément, ce qui évite les faux blocs.

### Lecture ROM directe (`rom_byte_direct`)

`rom_byte` utilise le repli miroir de `Cartridge::rom_offset` (modulo la
taille ROM pour les tailles non puissance de deux). Sur une cartouche comme
Aladdin (1,25 Mio), ce repli peut valider des banques hors ROM et créer des
faux blocs. `rom_byte_direct` reprend le mapping LoROM/HiROM/ExLoROM/ExHiROM
mais rejette tout offset hors de `cart.rom` :

- banques `$7E`/`$7F` refusées ;
- banques directes LoROM/HiROM à `$0000-$7FFF` refusées ;
- banques hors cartouche refusées sans repli miroir ;
- ExLoROM/ExHiROM suivent le mapping de `Cartridge::rom_offset` sans modulo.

## Effet mesuré

Comparaison avant/après sur la même machine (binaire release, `recompile
--no-overrides --no-patch`) :

| ROM | Blocs avant → après | Instructions avant → après | Banques | Temps avant → après |
|---|---:|---:|---:|---:|
| Aladdin (U) [!] | 1303 → 5121 | 4402 → 17448 | 7 → 8 | 14,1 s → 45,5 s |
| F-Zero (E) | 3896 → 3896 | 13729 → 13729 | 4 → 4 | 28,3 s → 27,7 s |
| Lion King (FR) | 1905 → 1905 | 8870 → 8870 | 8 → 8 | 29,0 s → 29,2 s |
| hdma-2100-glitch (test) | 89 → 89 | 413 → 413 | 2 → 2 | 1,7 s → 1,8 s |

Sur Aladdin, les 1303 blocs legacy sont conservés à l'identique (même
fonction, même fichier, même nombre d'instructions) et les routines 2D
suivantes sont désormais des leaders de blocs générés : `PlacementsStart/
Scroll/Across/Down/Index/ByColumn`, `ActorsInView`, `OamBuildBegin`,
`OamDrawActors`, `OamDrawActor`, `FrameStep`, `PlayLoopStart`, `BootTask`,
`TaskScheduler`, `Layers*`, `Layer*`, `Parallax*`, `CameraStopAcross` et
`CameraStopUpDown`. Les 600 premières trames de démarrage produisent des
hashes identiques entre interpréteur et build recompilé.

## Couverture 2D validée sur profil local (hors dépôt)

Le profil pilote M5-C4 (*Aladdin* US local, scène 2481..2580) a été
recompilé avec `83bec4d` : **5121 blocs, 17448 instructions**, et toutes
les routines 2D visées sont bien des leaders de blocs ancrables :
`PlacementsStart/Scroll/Across/Down`, `ActorsInView`, `OamBuildBegin`,
`OamDrawActors`/`OamDrawActor`/`OamDrawList`, `ScrollUpdate`,
`CameraStopAcross/UpDown`, `ParallaxUpdate`, `Layers*` et `Layer*`
(`LayerQueueColumn`, `LayerDrawColumn`, `LayerStepAcross/UpDown`). Le
profil local ajoute deux hooks X (`range_wide` sur `ActorInRange`,
`view_box_wide` sur `ActorsInView`) ; l'inventaire exact des ancres, les
mesures 4:3/wide et les limites restantes sont dans
[PROFIL-2D-PILOTE.md](PROFIL-2D-PILOTE.md) §5.1. Aucun changement de
codegen n'a été nécessaire dans cette tranche ; le plan de suite pour le
streaming hors fenêtre est dans [C5-SHADOW-TILEMAP.md](C5-SHADOW-TILEMAP.md).
Les étapes 1 et 2 C5 (hors dépôt) réutilisent ces mêmes ancres
(`LayersFill` 81:C060, `LayersScroll` 81:C1FA/C274, `LayerDrawColumn`
81:C2E7…C380, `LayerDrawRow` 81:C38A…C41B, `TileChangesApply` 81:99E7…9A71)
sans nouvelle modification de codegen : capture shadow (21 règles locales,
3 fonctionnalités), API `WorldTileProvider` dans le PPU (marges wide
seulement) et pont runtime recomp optionnel (`c5_shadow` + symboles C5,
kill-switch `SFCRECOMP_WS_C5_SHADOW=0`). Validation locale : parité 0 écart
fenêtre `[48,207]` et frame 2740 (colonnes valides sans rebouclage, trous
backdrop), 4:3 identique, coût borné ; détails et limites dans
[C5-SHADOW-TILEMAP.md](C5-SHADOW-TILEMAP.md).

Limites de découverte restantes observées sur ce profil :

- Le scan des tables `JSR/JMP (abs,X)` est borné à **64 entrées** et
  `MAX_DELTA = 0x1000`. Les tables de waits `83:8F4F`/`83:904F` font 128
  mots et certains handlers sont plus loin dans la banque : une partie des
  waits de kinds et leurs culs-de-sac (`ActorEndIfLeftBehind` 83:9738,
  `ActorEndIfAhead` 83:9749, `ActorEndFarWithChildren` 83:C4AB,
  `ActorInRangeX/Y` 83:9692/A8) ne sont pas compilés et retombent sur
  l'interpréteur, avec leurs seuils natifs. Une découverte dédiée devrait
  valider les opcodes cibles et rester plafonnée avant d'élargir ces
  bornes.
- Les tables indexées restent supposées proches et dans la même banque ;
  les sauts calculés et les constantes propres aux kinds ne sont pas
  résolus.
- Le hook `view_box_wide` élargit les 5 boîtes X de `ActorsInView` de la
  marge wide (`extra=48` pour W48 : `[-32..+288]` → `[-80..+336]`) ; il ne
  change pas les tests Y, ni les listes OAM de 32 entrées, ni le budget de
  128 sprites.

## Limites

- L'heuristique inline est volontairement étroite (`TSC ; TCD` dans les 12
  premiers octets) : une autre convention d'arguments inline dans un autre
  jeu ne sera pas découverte sans règle dédiée.
- Un seul candidat inline est retenu par appel (le plus court valide) ; les
  cas où les deux dispositions seraient légitimement utilisées au même site
  ne sont pas distingués.
- Les tables indexées sont supposées dans la banque courante, en entrées de
  16 bits contiguës et proches du code appelant ; les sauts calculés hors de
  ces motifs restent non résolus.
- La croissance du code généré sur Aladdin (environ 3,9× blocs, 3,3×
  instructions) augmente le temps de compilation ; elle reste bornée par
  `MAX_NODES` et les bornes de tables ci-dessus.

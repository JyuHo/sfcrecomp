# Découverte de code et tables du codegen

*Couverture des routines 2D (TaskCreate/TaskExec, tables de saut, OAM et
placements) et extension validée des tables de waits — 2027-01-01.*

`crates/sfcrecomp-recomp/src/codegen.rs` découvre récursivement les blocs à
partir des vecteurs d'interruption, puis génère un fichier C par paquet de
512 blocs et un manifeste. Cette note documente les règles de découverte
(flux, tâches inline, tables `JMP/JSR (abs,X)`), leurs bornes et leur
caractère fail-closed.

## Découverte legacy et découverte étendue

`generate_c` exécute deux découvertes :

1. **legacy** (`enhanced = false`) : comportement historique exact ;
2. **étendue** (`enhanced = true`) : ajoute les cibles inline, les sauts de
   tables `$FFFF`, le filtrage ROM direct et le **scan étendu validé** des
   tables `JMP/JSR (abs,X)`.

Les blocs legacy sont émis **en premier**, avec leurs noms de fonctions et
leurs fichiers `bank_XX_N.c` inchangés ; les blocs supplémentaires de la
découverte étendue sont ajoutés ensuite. Les ancres des profils d'overrides
restent valides et `CODEGEN_VERSION` reste à `1`. Une recompilation reste
nécessaire pour que le manifeste et `dispatch.c` incluent les nouveaux blocs.

## Entrées et bornes

| Mécanisme | Règle | Borne / arrêt |
|---|---|---|
| Racines | Vecteurs reset/NMI/IRQ/BRK/COP/ABORT et modes associés | Ensemble fini |
| Flux linéaire, branches, `JSR/JSL`, retours | Décodage des instructions supportées | `MAX_NODES = 60_000` par découverte ; arrêt propre si dépassé |
| Tables `JMP/JSR (abs,X)` — scan strict | Entrées 16 bits dans la banque courante | 64 entrées max, `MAX_DELTA = 0x1000`, arrêt sur cible invalide ou hors zone ; comportement historique conservé |
| Tables `JMP/JSR (abs,X)` — scan étendu validé (étendu uniquement) | Second scan des mêmes tables après le scan strict ; cases `$FFFF` sautées ; cibles validées avant acceptation | `EXTENDED_TABLE_MAX_ENTRIES = 256`, suite de trous `EXTENDED_TABLE_MAX_HOLE_RUN = 40` max, écart `EXTENDED_TABLE_MAX_DELTA = 0x8000` (toute la banque), arrêt sur cible invalide ou fin de banque |
| Validation des cibles étendues | `valid_jump_table_target` : adresse ROM directe (`rom_byte_direct`, sans miroir) **et** première instruction compilable (`analyze_instr_impl` sans exploration des tables/successeurs) | Opcodes non supportés (`BRK`, `COP`, `WAI`, `STP`, combinaisons invalides) rejetés ; le scan s'arrête fail-closed avant l'entrée suivante |
| Trous de tables indexées par kind | Les cases `$FFFF` sont sautées en découverte étendue | Scan strict : 64 entrées ; scan étendu : plafond 256 entrées et 40 trous consécutifs max |
| Arguments inline après `JSL` | 3 octets (`dl cible`) ou 5 octets (`db param ; dl cible`) | Signature `TSC ; TCD` dans les 12 premiers octets de la routine appelée, un seul candidat retenu (le plus court), cible et reprise validées |

### Scan étendu validé des tables

Le scan strict (`scan_jump_table`) reste inchangé, y compris en mode
étendu : il s'arrête aux premières 64 entrées ou au premier écart
`> 0x1000`. En mode étendu uniquement, `scan_jump_table_extended` effectue
un second balayage de la table avec les plafonds explicites ci-dessus.
Ses cibles sont ajoutées aux successeurs de l'instruction `JMP/JSR (abs,X)`
après déduplication avec le scan strict.

Avant d'accepter une entrée non vide, `valid_jump_table_target` exige :

- une adresse ROM directe valide dans la banque courante (pas de repli
  miroir, pas de banque `$7E/$7F`) ;
- une première instruction décodable et compilable par le codegen
  (`analyze_instr_impl(..., allow_indirect_tables = false)`), sans suivre
  les successeurs pour éviter toute récursion ou exploration non bornée.

Le scan s'arrête dès qu'une entrée non vide échoue à cette validation, dès
qu'une suite de trous dépasse 40 mots, ou au plafond de 256 entrées. Ces
limites sont des constantes explicites ; aucun parcours non borné n'est
introduit. En découverte legacy, le scan étendu n'est jamais appelé.

Sur Aladdin, les tables de waits `83:8F4F` et `83:904F` (128 mots chacune)
sont ainsi entièrement couvertes : les 88 cibles uniques de `83:8F4F` et
les 37 cibles uniques de `83:904F` (hors `$FFFF`) sont désormais des leaders
de blocs compilés. Les entrées creuses `$FFFF` sont sautées ; les cibles
hors code ou les opcodes invalides restent rejetés.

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
--no-overrides --no-patch`, mesure locale) ; « avant » = codegen `83bec4d`,
« après » = présente tranche :

| ROM | Blocs avant → après | Instructions avant → après | Banques | Temps avant → après |
|---|---:|---:|---:|---:|
| Aladdin (U) [!] | 5121 → 8413 | 17448 → 26808 | 8 → 8 | 47,4 s → 59,8 s |
| F-Zero (E) | 3896 → 4152 | 13729 → 14493 | 4 → 4 | 29,0 s → 29,0 s |
| Lion King (FR) | 1905 → 1905 | 8870 → 8870 | 8 → 8 | 30,2 s → 30,3 s |

- **Aladdin** : +3292 blocs et +9360 instructions ; +2218 blocs bank83,
  +707 bank84, +257 bank81, +61 bank82, +49 bankA5). Les 1303 blocs legacy
  conservent leur fonction, leur fichier et leur nombre d'instructions ;
  `CODEGEN_VERSION` reste `1`. Parmi les blocs étendus déjà présents,
  1138 changent de fichier source par re-découpage en paquets de 512 et 5
  sont découpés par de nouveaux leaders (instructions modifiées) ; aucun
  bloc n'est retiré. Les profils locaux pilote (2 règles) et C5 (21 règles)
  s'appliquent toujours sur le projet à 8413 blocs.
- **F-Zero** : +256 blocs (252 bank00, 4 bank03), +764 instructions ; aucun
  bloc existant retiré ou modifié ; temps de compilation inchangé.
- **Lion King** : sortie identique (1905 blocs, 8870 instructions) ; temps
  dans le bruit de mesure.

Routines de waits/cibles sur Aladdin (profil local hors dépôt) :

| Cible | État après extension | Mesure / raison |
|---|---|---|
| `ActorEndIfLeftBehind` `83:9738` | **leader compilé** (modes 0 et 1, `sfc_blk_83_9738_0/1`, 4/3 instructions) | atteint par les handlers des tables `83:8F4F`/`83:904F` (ex. entrées 60, 84, 113) |
| `ActorEndIfAhead` `83:9749` | **leader compilé** (modes 0 et 1, `sfc_blk_83_9749_0/1`, 5/7 instructions) | atteint depuis `83:F3F1`/`83:F406` (table `83:8F4F` entrée 113) |
| `ActorFarWithChildren` `83:C4AB` | non découvert | seul appel `JSR $C4AB` à `83:C31C`, dans le code `83:C302/C308` sans référence statique (0 branche/appel/table vers `C302` ou `C308` ; `C302` n'apparaît qu'à `83:8D25` comme mot de données) ; `83:C31A` est `BRK #$00`, opcode non compilé et rejeté |
| `ActorInRangeX` `83:9692` | non découvert | 3 appels `JSR $9692` (`83:967B/9686/968E`) dans la région dont l'entrée `83:9677` n'a **0 référence statique** (16 ou 24 bits) ; l'occurrence à `83:8D3E` est une donnée hors flux ; aucune entrée de table |
| `ActorInRangeY` `83:96A8` | non découvert | seul appel bank83 `JSR $96A8` à `83:96A4` (entrée `83:96A4` : 0 référence) ; les autres références sont des `JSL $81:96A8` vers la routine bank81 déjà compilée ; aucune entrée de table vers bank83 |

Les 600 premières trames de démarrage d'Aladdin (local, sans profil)
produisent **600/600 hashes identiques** entre l'interpréteur et le build
recompilé avec la nouvelle découverte. Le C généré est déterministe : le
test unitaire `generate_c_is_deterministic_and_keeps_legacy_blocks` compare
deux générations complètes (fichiers C, en-têtes et manifeste) et vérifie
les blocs legacy ; en local, deux recompilations complètes produisent
27/27 fichiers `.c`/`.h`/`.json` identiques octet pour octet.

## Couverture 2D validée sur profil local (hors dépôt)

Le profil pilote M5-C4 (*Aladdin* US local, scène 2481..2580) a été
recompilé avec `83bec4d` : **5121 blocs, 17448 instructions** ; avec
l'extension validée il compte **8413 blocs, 26808 instructions**, et les
routines 2D visées restent des leaders ancrables : `PlacementsStart/
Scroll/Across/Down`, `ActorsInView`, `OamBuildBegin`, `OamDrawActors`/
`OamDrawActor`/`OamDrawList`, `ScrollUpdate`, `CameraStopAcross/UpDown`,
`ParallaxUpdate`, `Layers*` et `Layer*` (`LayerQueueColumn`,
`LayerDrawColumn`, `LayerStepAcross/UpDown`). Le profil local ajoute deux
hooks X (`range_wide` sur `ActorInRange`, `view_box_wide` sur
`ActorsInView`) ; l'inventaire exact des ancres, les mesures 4:3/wide et
les limites restantes sont dans [PROFIL-2D-PILOTE.md](PROFIL-2D-PILOTE.md)
§5.1. Les étapes 1 et 2 C5 (hors dépôt) réutilisent ces mêmes ancres
(`LayersFill` 81:C060, `LayersScroll` 81:C1FA/C274, `LayerDrawColumn`
81:C2E7…C380, `LayerDrawRow` 81:C38A…C41B, `TileChangesApply` 81:99E7…9A71) ;
le profil C5 local (21 règles, 3 fonctionnalités) se réapplique sur le
projet à 8413 blocs. Détails C5 et limites dans
[C5-SHADOW-TILEMAP.md](C5-SHADOW-TILEMAP.md).

## Limites de découverte restantes

- **Plafonds du scan étendu** : 256 entrées et 40 trous consécutifs max ;
  une table plus longue ou plus creuse s'arrête proprement et les cibles
  au-delà restent en repli interpréteur. Les tables restent supposées
  contiguës en mots 16 bits dans la banque courante ; les sauts calculés
  hors de ces motifs ne sont pas résolus.
- **Cibles sans référence statique** : `ActorEndFarWithChildren` 83:C4AB,
  `ActorInRangeX/Y` 83:9692/A8 ne sont pas découverts car aucun flux
  racine/branche/appel/table ne mène à leurs sites d'appel (mesures
  ci-dessus) ; un ciblage explicite (hook/override ou entrée racine dédiée)
  serait nécessaire si ces routines hors CFG statique devaient être
  compilées, et n'est pas ajouté ici pour rester fail-closed.
- **Opcode `BRK`** : rejeté par `analyze_instr` (repli interpréteur) ; un
  flux qui ne continue qu'après un `BRK` n'est pas exploré.
- **Croissance du code généré** : sur Aladdin, 8413 blocs / 26808
  instructions (environ 1,64× les blocs et 1,54× les instructions de la
  découverte étendue précédente, 6,46× / 6,09× le legacy) et ~+26 % de
  temps de compilation ; elle reste bornée par `MAX_NODES`, les plafonds
  de table et le nombre de cibles validées.
- **Heuristique inline** : volontairement étroite (`TSC ; TCD` dans les 12
  premiers octets) ; un seul candidat retenu par appel (le plus court
  valide) ; une autre convention d'arguments inline demande une règle
  dédiée.
- **Hooks et constantes de kinds** : `view_box_wide` élargit les 5 boîtes X
  de `ActorsInView` (`extra=48` pour W48 : `[-32..+288]` → `[-80..+336]`)
  sans changer les tests Y, les listes OAM de 32 entrées ni le budget de
  128 sprites ; les constantes propres aux kinds restent natives hors des
  hooks X existants.

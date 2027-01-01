# Outils d'auteur (M5-C1/M5-D, partiel)

*Capturer, tracer, désassembler et diagnostiquer une scène sans debugger
externe — 2027-01-01.*

Ce document décrit les outils livrés avec M5-C1/M5-D pour préparer un profil
d'overrides (M5-C2, voir [OVERRIDES.md](OVERRIDES.md)) : import de symboles
WLA-DX, cartographie vers le C généré, trace PPU par frame, captures/diffs
RGB24, désassembleur 65816 et breakpoints headless (voir
[DISASM.md](DISASM.md)). La recherche automatique de variables caméra et les
gates de scène intégrés restent à faire (voir limites).

## 1. Symboles WLA-DX `.sym`

```sh
sfcrecomp recompile --sym jeu.sym rom.sfc -o build/jeu
```

Le fichier `.sym` est lu avant la compilation (une erreur de format échoue
immédiatement). Sections reconnues : `[labels]` et `[symbols]` au format
WLA-DX `BB:AAAA nom` (banque et adresse hexadécimales, commentaires `;`
ignorés, espaces autour tolérés). Les autres sections (`[definitions]`,
`[equates]`, `[source-files]`, `[addr-to-line-mapping]`, …) sont ignorées.
Une ligne malformée dans `[labels]`/`[symbols]`, un fichier sans ces sections
ou sans symbole est refusé avec le numéro de ligne.

Le projet généré contient alors `symbols.json` :

```json
{
  "format_version": 1,
  "rom_fnv1a64": "…",
  "symbol_count": 2,
  "mapped_count": 2,
  "symbols": [
    {
      "bank": 0, "addr": "8000", "pc24": "008000",
      "name": "Reset", "kind": "label",
      "blocks": [
        { "function": "sfc_blk_00_8000_1", "source": "bank_00_0.c", "mode": 1 }
      ],
      "containing": null
    },
    {
      "bank": 0, "addr": "8001", "pc24": "008001",
      "name": "Mid", "kind": "label",
      "blocks": [],
      "containing": { "function": "sfc_blk_00_8000_1", "source": "bank_00_0.c", "mode": 1 }
    }
  ]
}
```

- `blocks` liste les blocs dont le point d'entrée est exactement l'adresse du
  symbole (un par mode M/X/E compilé) — c'est le cas des étiquettes de code
  ciblées par un saut/appel, qui sont des leaders de bloc.
- `containing` donne, à défaut, le bloc précédent le plus proche dans la même
  banque (étiquette interne ou donnée dans un bloc) ; c'est une heuristique
  sans taille de bloc, pas une garantie de découpage instruction par
  instruction.
- Les symboles de WRAM (`7E:xxxx`, `7F:xxxx`) figurent dans `symbols.json`
  avec `blocks: []` et `containing: null` ; ils servent d'aide-mémoire pour
  les variables (caméra, mode de scène).
- Le fichier sert à retrouver le fichier C et le commentaire d'instruction
  (`/* 008021: 29 And Imm */`) à utiliser comme ancre dans un profil
  d'overrides. Les ancres par nom de symbole directement dans les règles ne
  sont pas encore branchées.

## 2. Trace PPU par frame

```sh
sfcrecomp run --headless --frames 300 --trace-ppu trace.jsonl rom.sfc
```

Une ligne JSON par frame terminée (échantillonnage à la frontière de frame,
après la trame) :

| Champ | Contenu |
|---|---|
| `frame` | numéro de frame (1…) |
| `width`, `height` | dimensions du framebuffer (256×239 natif, 512×478 hi-res, largeur étendue en widescreen) |
| `bgmode` | `$2105` (mode BG + bits taille/mosaïque) |
| `bgsc` | 4 valeurs `$210B/$210C` (taille de tilemap BG1–4) |
| `hofs`, `vofs` | décalages horizontaux/verticaux BG1–4 (`$210D–$2114`) |
| `mosaic` | `$2106` |
| `inidisp`, `tm`, `ts`, `setini` | registres PPU correspondants |
| `hdmaen` | `$420C` courant |
| `oam_hash` | FNV-1a 64 des 544 octets OAM (comparaison rapide) |
| `oam` | 128 entrées `[x9, y, tile, attr]` ; `x9` = X sur 9 bits reconstruit avec la table haute OAM (0–511, convention SNES ; 384–511 = négatif) |

La trace est un état **par frame** (pas par scanline) : elle suffit à
identifier mode BG, tilemaps, scrolls, OAM et HDMA d'une scène ou à diffuser
deux exécutions (interpréteur vs recompilé) ; les effets split-screen
intra-ligne ne sont pas échantillonnés.

## 3. Captures et diffs frame par frame

```sh
# Une frame RGB24 (dernière) ou toutes les frames dans un répertoire
sfcrecomp run --headless --frames 120 --dump-frame frame.rgb rom.sfc
sfcrecomp run --headless --frames 120 --dump-frames captures/a rom.sfc

# Hashes déterministes (même format que le harnais Mesen2)
sfcrecomp run --headless --frames 120 --hash-frames rom.sfc

# Diff de deux captures (fichiers ou répertoires de frame_*.rgb)
tools/frame-diff.py --width 256 --height 239 captures/a captures/b
```

`--dump-frames DIR` écrit `frame_000001.rgb`, `frame_000002.rgb`, … en RGB24
brut (largeur × hauteur × 3 octets, dimensions rappelées par `--trace-ppu` ou
la sortie finale). `tools/frame-diff.py` (stdlib uniquement) compare deux
fichiers ou répertoires, affiche par frame le nombre de pixels différents, la
différence maximale par canal et la boîte englobante des différences, puis
renvoie 0 si tout est identique et 1 sinon. Pour un diff 4:3 strict, comparer
l'interpréteur et le recompilé avec la même configuration et `marge=0`.

## 3 bis. Recherche de variables caméra (`scan-camera`)

```sh
sfcrecomp scan-camera --frames 300 \
  --input "none:60 right:120 right+a:60" \
  --sym jeu.sym --top 10 rom.sfc
```

Observe la WRAM (128 Ko) et le défilement BG1 (`bg_hofs[0]`, `bg_vofs[0]`) à
chaque frame et classe les octets/mots 16 bits dont les variations coïncident
avec celles du scroll. Options : `--frames N`, `--input "boutons:frames ..."`
(boutons `b` `y` `select` `start` `up` `down` `left` `right` `a` `x` `l` `r`
combinés par `+`, `none` ; les dernières entrées sont maintenues jusqu'à la fin),
`--sym fichier.sym` pour annoter les adresses WRAM (`7E:xxxx`/`7F:xxxx`),
`--top K`, `--patch`/`--no-patch`, `--recompiled DIR` ; `--input-file FICHIER`
remplace `--input` en lisant le script depuis un fichier (commentaires `#` et
retours à la ligne acceptés).

Sortie : nombre de changements de scroll H/V, puis tableau classé
(`Taille` 8/16 bits, `WRAM $7E:xxxx`/`$7F:xxxx`, axe `H`/`V`, `Matchs`,
`Extra` = changements hors scroll, `Total` = changements de scroll, `Symbole`).
Le score privilégie les correspondances et pénalise les changements hors
scroll ; les candidats exigent au moins 2 matchs. Sans mouvement de caméra
(aucun changement de scroll BG1), aucun candidat n'est proposé : fournir un
script d'entrées ou utiliser une séquence d'attract mode. Les variables ainsi
repérées servent de conditions `gates` dans un profil d'overrides
(`docs/OVERRIDES.md`).

## 3 ter. Script d'entrées de `run --headless` (`--input`)

```sh
# Rejoue un scénario scripté (même format que scan-camera)
sfcrecomp run --headless --frames 120 --input "none:60 start:2 right:60" \
  --hash-frames rom.sfc

# Ou depuis un fichier (commentaires # et retours à la ligne acceptés)
sfcrecomp run --headless --frames 120 --input-file script.txt \
  --hash-frames rom.sfc
```

`--input "boutons:frames ..."` applique le masque de boutons au port 1
(`bus.joypad1`) avant chaque frame ; boutons `b` `y` `select` `start` `up`
`down` `left` `right` `a` `x` `l` `r` combinables par `+`, `none`/`-` pour
aucun, dernière entrée maintenue jusqu'à la fin. Les commentaires `#` en fin
de ligne ou sur une ligne entière sont ignorés ; `--input-file FICHIER`
(exclusif avec `--input`, disponible aussi pour `scan-camera`) lit le script
depuis un fichier. Un script plus long que
`--frames`, un bouton inconnu ou un segment à 0 frame échoue explicitement.
L'option est réservée à `--headless` (`--input` en mode fenêtré → erreur) ;
elle s'utilise avec `--save-state`, `--load-state`, `--widescreen`, `--bso`
et `--recompiled` (le `.bso`/`--widescreen` sont réappliqués après
`--load-state`).

## 3 quater. Éditeur BSO dans la bibliothèque

Touche `E` (ou clic sur la ligne `BSO Widescreen` de la fiche) : ouvre
l'éditeur du `.bso` de la ROM sélectionnée (`<rom>.bso` ou fichier
découvert existant). Chaque ligne se règle aux flèches gauche/droite (ou
par clic) ; `Entrée` enregistre le format canonique
(`w s W S i I o p b B c C m`), `Échap` annule. Utile pour préparer un
profil (`w1`, `W48`, `b3`/`B3`, `c0`/`C0`, `s0`, `i1`, `I128`…) sans éditer
le fichier à la main ; voir [REGLAGES-BSO.md](REGLAGES-BSO.md) pour l'effet
détaillé de chaque clé. Capture de contrôle : `SFCRECOMP_UI_START=bso`.

## 3 quinquies. Désassembleur 65816 et breakpoints (M5-D)

```sh
# Désassembler autour du vecteur reset (ou d'un PC24), avec symboles .sym
sfcrecomp disasm --count 16 --sym jeu.sym --no-patch rom.sfc
sfcrecomp disasm --pc 00:8003 --count 8 --no-patch rom.sfc

# Modes M/X/E : émulation par défaut (reset), natif explicite
sfcrecomp disasm --pc 80:8000 --native --m16 --x16 --no-patch rom.sfc

# S'arrêter avant l'instruction à 00:8003 et désassembler autour
sfcrecomp run --headless --frames 120 --break 00:8003 \
  --disasm-break 5 --sym jeu.sym --no-patch rom.sfc

# Plusieurs breakpoints (répétition et/ou virgules)
sfcrecomp run --headless --frames 120 --break 00:8003,01:A2B4 --no-patch rom.sfc
```

`disasm` lit la ROM mappée via `Cartridge` (LoROM/HiROM, patch IPS/BPS
optionnel), affiche `BB:AAAA  octets  MNEMONIQUE operande` et annote les
symboles WLA-DX optionnels (`; Label`, `; -> Cible`). Le format par défaut
est le mode émulation (E=1, M=8, X=8) car le vecteur reset est chargé ainsi ;
`--native`, `--m16` et `--x16` couvrent le mode natif et les largeurs
d'immédiats. Les octets tronqués/illisibles deviennent `.byte $XX`.

Avec `run --headless`, `--break ADDR24` (répétable ou séparé par virgules)
arrête le CPU **avant l'exécution** de l'instruction au PC24 correspondant,
affiche le résumé CPU/PPU/frame et le nombre d'instructions exécutées, puis
sort avec le code 0. `--disasm-break N` affiche N instructions autour du
point d'arrêt (mode M/X/E courant, symboles via `--sym`) ; les options sont
réservées à `--headless`. Un breakpoint jamais atteint laisse les hashes et
le run complet inchangés. Détails, API pure `sfcrecomp_core::disasm`,
exemples et limites : [DISASM.md](DISASM.md).

## 4. Workflow conseillé pour un profil widescreen

1. Capturer la référence 4:3 (`--dump-frames`, `--hash-frames`) et une trace
   PPU d'une scène ; noter les `bgmode`/`bgsc`/`hofs`/`oam` de la scène.
2. Recompiler avec `--sym` pour obtenir `symbols.json` et repérer les blocs C
   (`bank_XX_N.c`, fonction `sfc_blk_...`) des routines de cull, spawn, OAM,
   caméra, HUD et fenêtres.
3. Écrire les règles du profil JSON (ancres exactes sur le commentaire
   d'instruction + ligne d'appel ; `replace` pour conserver le natif dans le
   `else`), déclarer une fonctionnalité par famille de hooks (P14) et utiliser
   `sfc_ws_extra()` pour que `marge=0` reste bit-identique (P16).
4. Recompiler avec le profil, vérifier :
   - `SFCRECOMP_WS_MARGIN=0` → hashes identiques à la référence interpréteur ;
   - `SFCRECOMP_WS_MARGIN=48` → différence attendue sur la scène ;
   - `SFCRECOMP_WS_<FEATURE>=0` → retour au comportement natif ;
   - `--trace-ppu` / `--dump-frames` avant/après pour vérifier OAM et image
     dans les marges (sprites 9 bits, HUD, pas de rebouclage).

## 5. Limites actuelles

- **Recherche de variables caméra** : outil `scan-camera` livré (BG1 H/V,
  WRAM 8/16 bits, script d'entrées, annotation `.sym`) ; les couloirs/écrans
  multiples et les variables non corrélées au scroll BG1 restent à identifier
  à la main.
- **Gates de scène** : livrées via `gates` dans le profil d'overrides
  (`docs/OVERRIDES.md`) — conditions WRAM 8/16 bits et mode BG évaluées par
  frame côté runtime Rust, fail-closed, compatibles kill-switches. Un hook ne
  doit toujours pas appeler `rt->read8` pour lire la WRAM (cycle bus/PPU
  consommé, P16) ; les conditions avancées (registres PPU, par scanline) ne
  sont pas encore disponibles.
- La trace PPU est par frame, pas par scanline/HDMA ; l'extension par ligne
  pourra s'ajouter sans casser le format JSONL (champs supplémentaires).

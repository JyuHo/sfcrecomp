# Désassembleur 65816 et points d'arrêt (M5-D)

*Désassemblage statique de la ROM autour d'un PC et arrêt avant instruction
en headless — 2027-01-01.*

Ce document décrit le module cœur `sfcrecomp_core::disasm`, la sous-commande
`disasm` et les options `--break`, `--disasm-break` et `--sym` de
`run --headless`. Aucune donnée commerciale n'est nécessaire : les exemples
sont des ROMs LoROM synthétiques.

## 1. API cœur (`crates/sfcrecomp-core/src/disasm.rs`)

Le désassembleur est **pur et déterministe** : il ne lit que les octets
fournis par un lecteur `FnMut(u32) -> Option<u8>` (adresses CPU 24 bits) et
ne dépend ni du bus, ni du PPU, ni de l'horloge.

```rust
use sfcrecomp_core::cpu::CpuState;
use sfcrecomp_core::disasm::{DisasmMode, SymbolMap, decode_instruction,
                             disassemble, render_instruction};

// Mode depuis un état CPU (E, M, X), ou explicite :
let mode = DisasmMode::from_cpu_state(&state);
let mode = DisasmMode::emulation();          // E=1, M=8, X=8
let mode = DisasmMode::native(true, false);  // E=0, M=16, X=8

// Lecteur d'octets ROM (ici une fermeture quelconque) :
let mut read = |addr: u32| -> Option<u8> { /* ... */ None };
let lignes = disassemble(mode, 0x00_8000, 16, &mut read);
let symboles: SymbolMap = SymbolMap::new(); // BTreeMap<u32, String>
for inst in &lignes {
    println!("{}", render_instruction(inst, Some(&symboles)));
}
```

- `DisasmMode` : `emulation`, `m16`, `x16` ; `normalized()` force M=X=8 en
  émulation ; `from_cpu_state()` lit E/M/X du CPU.
- `decode_instruction(mode, pc24, &mut read)` décode une instruction (ou un
  `.byte`). Les opérandes sont relus dans la **même banque** avec repli u16
  sur `$FFFF` (comme le fetch CPU).
- `disassemble(mode, start_pc24, count, &mut read)` enchaîne `count`
  instructions ; la progression est une adresse 24 bits linéaire, chaque
  `.byte` consomme un octet.
- `render_instruction(inst, symbols)` produit la ligne lisible ; `SymbolMap`
  est une `BTreeMap<u32, String>` indexée par PC24. Le CLI la construit depuis
  le `SymbolTable` WLA-DX existant (`symbols.rs` du crate recomp), sans
  dépendance cœur → recomp.
- `DisasmInstruction` expose `pc24`, `bytes`, `mnemonic`, `operand`, `valid`
  et `target` (cible PC24 des branches/sauts/appels/PER connue statiquement).

### Format de ligne

```text
00:8000  78           SEI
00:8001  A9 0F        LDA #$0F              ; Reset
00:8003  8D 00 21     STA $2100
00:8009  4C 06 80     JMP $8006             ; -> Loop
```

- adresse 24 bits `BB:AAAA` (banque:offset) ;
- octets machine en hexadécimal majuscule, champ aligné sur 11 caractères
  (`??` si le premier octet est illisible) ;
- mnémonique 65816 majuscule et opérande séparés par une espace ;
- commentaires optionnels : `; Nom` si un symbole existe au PC courant,
  `; -> Cible` si la cible de contrôle de flux a un symbole (les deux sont
  concaténés : `; Depart -> Arrivee`).

### Modes M / X / E et tailles

| Contexte | E | M/X | Effet sur les immédiats |
|---|---:|---|---|
| Défaut CLI (`disasm`, reset) | 1 | 8/8 | `LDA #$12` (2 octets), `LDX #$FF` (2 octets) |
| `--native` | 0 | 8/8 | M/X 8 bits |
| `--m16` (implique natif) | 0 | 16/8 | `LDA/ADC/CMP/BIT… #$1234` (3 octets) ; `LDX #$12` reste 2 octets |
| `--x16` (implique natif) | 0 | 8/16 | `LDX/LDY/CPX/CPY #$1234` (3 octets) ; `LDA #$12` reste 2 octets |
| `--m16 --x16` | 0 | 16/16 | les deux largeurs 16 bits |

`REP`/`SEP` prennent toujours un immédiat de 1 octet (`REP #$30`), même en
M=16. En mode émulation, M et X sont toujours 8 bits (les drapeaux sont
ignorés par `normalized()`), comme sur le 65816 réel.

### Modes d'adressage reconnus

| Mode | Exemple (octets → texte) |
|---|---|
| Impliqué / accumulateur | `EA` → `NOP` ; `1A` → `INC A` ; `0A` → `ASL A` |
| Immédiat | `A9 12` → `LDA #$12` ; `A9 34 12` (M=16) → `LDA #$1234` |
| Direct page | `A5 12` → `LDA $12` ; `B5 12` → `LDA $12,X` ; `B6 12` → `LDX $12,Y` ; `A3 12` → `LDA $12,S` |
| Indirection DP | `B2 12` → `LDA ($12)` ; `A1 12` → `LDA ($12,X)` ; `B1 12` → `LDA ($12),Y` |
| Long DP | `A7 12` → `LDA [$12]` ; `B7 12` → `LDA [$12],Y` ; `B3 12` → `LDA ($12,S),Y` |
| Absolu / indexé | `AD 34 12` → `LDA $1234` ; `BD 34 12` → `LDA $1234,X` ; `B9 34 12` → `LDA $1234,Y` |
| Long 24 bits | `AF 56 34 12` → `LDA $12:3456` ; `BF 56 34 12` → `LDA $12:3456,X` |
| Relatif 8 bits | `D0 FE` à `00:8000` → `BNE $8000` (cible même banque) |
| Relatif 16 bits | `82 10 00` → `BRL $8013` ; `62 FD FF` → `PER $8000` |
| Block move | `54 7E 7F` → `MVN $7F,$7E` (octets : destination `$7E`, source `$7F`) |
| Spéciaux | `00 00` → `BRK #$00` ; `02 05` → `COP #$05` ; `42 42` → `WDM #$42` ; `20 34 12` → `JSR $1234` ; `22 56 34 12` → `JSL $12:3456` ; `4C 34 12` → `JMP $1234` ; `5C 56 34 12` → `JML $12:3456` ; `6C 34 12` → `JMP ($1234)` ; `7C 34 12` → `JMP ($1234,X)` ; `DC 34 12` → `JML [$1234]` ; `FC 34 12` → `JSR ($1234,X)` ; `F4 34 12` → `PEA $1234` ; `D4 12` → `PEI ($12)` |

Les 256 valeurs d'opcode sont décodées (toutes ont une signification
officielle 65816, y compris WDM/WAI/STP/BRK/COP). Un flux **tronqué** ou une
donnée **illisible** produit `.byte $XX` et ne consomme qu'un octet ; si même
le premier octet est illisible, la ligne est `.byte $??`.

## 2. Sous-commande `disasm`

```sh
# Vecteur reset (00:FFFC) en mode émulation, 16 instructions par défaut
sfcrecomp disasm rom.sfc

# PC explicite et nombre d'instructions
sfcrecomp disasm --pc 00:8001 --count 2 --no-patch rom.sfc

# Symboles WLA-DX et mode natif M/X
sfcrecomp disasm --pc 80:8000 --native --m16 --x16 \
  --sym jeu.sym --no-patch rom.sfc

# Patch IPS/BPS avant lecture (ou --no-patch explicite)
sfcrecomp disasm --patch fix.ips rom.sfc
```

Options : `--pc <ADDR24>` (défaut : vecteur reset du header, banque `$00`),
`--count N` (défaut 16, `0` refusé), `--sym <fichier.sym>`, `--patch` /
`--no-patch`, et extensions de mode `--native`, `--m16`, `--x16`. Les
adresses acceptent `008000`, `00:8000`, `$00:8000` et `0x008000`.

Le mode par défaut est **émulation (E=1, M=8, X=8)** car le vecteur reset
est chargé dans l'état CPU après reset ; `--native` (et `--m16`/`--x16`)
permet de désassembler du code natif. Une adresse PC non mappée dans la ROM
(`LoROM`/`HiROM` via `Cartridge::rom_offset`) ou mal formée est refusée avec
un message explicite et un code de sortie 1. Le désassembleur ne modifie ni
le CPU ni le PPU.

Exemple de sortie sur la ROM synthétique des tests :

```text
ROM : /tmp/.../program.sfc
Mapping : LoROM
Mode : émulation (E=1, M=8, X=8)
PC : 00:8000 (vecteur reset)
00:8000  78           SEI                   ; Reset
00:8001  A9 0F        LDA #$0F
00:8003  8D 00 21     STA $2100              ; StaDisplay
00:8006  A2 FF        LDX #$FF              ; Loop
00:8008  9A           TXS
00:8009  4C 06 80     JMP $8006             ; -> Loop
```

## 3. Points d'arrêt headless (`run --headless --break`)

```sh
# S'arrête avant l'instruction à 00:8003
sfcrecomp run --headless --frames 120 --break 00:8003 --no-patch rom.sfc

# Plusieurs adresses : répétition et/ou virgules
sfcrecomp run --headless --frames 120 \
  --break 00:8003,00:8003 --break 01:A2B4 --no-patch rom.sfc

# Désassemble 5 instructions autour du point d'arrêt avec symboles
sfcrecomp run --headless --frames 120 --break 00:8003 \
  --disasm-break 5 --sym jeu.sym --no-patch rom.sfc
```

- `--break <ADDR24>` est répétable et accepte des adresses séparées par des
  virgules. Une adresse vide, mal formée ou hors 24 bits est refusée avant
  exécution (code 1).
- Le point d'arrêt se déclenche **avant l'exécution** de l'instruction dont
  le PC24 vaut l'adresse, lorsque le CPU est en cours d'exécution
  (`Running`). Les cycles d'attente `WAI` ne comptent pas comme instructions
  et ne déclenchent pas un arrêt anticipé.
- Sortie en cas de succès (code 0) : adresse atteinte, nombre d'instructions
  exécutées, numéro de frame, ligne `CPU :` (PC24, A/X/Y, S, P, D, DBR, PBR,
  E/M/X) et ligne `PPU :` (INIDISP, BGMODE, TM, TS, OBSEL, SETINI, COLD,
  CGWSEL, CGADSUB, LN, DOT). Exemple :
  ```text
  Breakpoint atteint (point d'arrêt avant exécution) : 00:8003
  Instructions exécutées : 2
  Frame : 0
  CPU : PC=00:8003 PC24=008003 A=000F X=0000 Y=0000 S=01FF P=34 D=0000 DBR=00 PBR=00 E=1 M=8 X=8
  PPU : INIDISP=80 BGMODE=00 TM=00 TS=00 OBSEL=00 SETINI=00 COLD=[00, 00, 00] CGWSEL=00 CGADSUB=00 LN=0/262 DOT=0
  ```
  Si l'arrêt tombe après des frames, celles déjà terminées restent
  inchangées ; l'exécution s'arrête immédiatement (le run ne va pas
  jusqu'à `--frames`).
- Si aucun point d'arrêt n'est atteint, le run se termine normalement et
  les hashes (`--hash-frames`) et la ligne `DONE` sont identiques à un run
  sans `--break`.
- `--disasm-break N` affiche `N` instructions autour du point d'arrêt atteint
  (alignement arrière borné à 256 octets pour placer le PC d'arrêt au milieu
  de la fenêtre, repli sur un départ au point d'arrêt si aucun alignement
  valide n'est trouvé) ; le mode M/X/E est celui du CPU au moment de
  l'arrêt, et `--sym` fournit les annotations optionnelles. `N=0` n'affiche
  pas de désassemblage ; l'option exige au moins un `--break`.
- Avec `--recompiled`, si des breakpoints sont demandés, le projet est
  chargé/validé mais l'exécution utilise l'interpréteur de référence pour
  garantir un arrêt exact avant chaque instruction (un bloc recompilé peut
  couvrir plusieurs instructions sans repasser par la boucle CLI). Les
  hashes attendus sont ceux de l'exécution déterministe du jeu.

## 4. Limites

- Désassembleur **statique linéaire** : il ne suit pas les sauts pour le
  flux, ne distingue pas code et données et ne met pas à jour
  automatiquement E/M/X après `XCE`/`REP`/`SEP` ; le mode est fixé par les
  options (ou par l'état CPU au point d'arrêt pour `--disasm-break`).
- Les cibles indirectes (`JMP ($xxxx)`, `JML [$xxxx]`, tables indexées) sont
  affichées comme opérandes, sans lecture du pointeur ni annotation de
  symbole ; les symboles annotent le PC exact et les cibles directes de
  branches/sauts/appels/PER.
- Toutes les valeurs d'opcode étant officielles sur 65816, `.byte`
  correspond aux octets tronqués ou illisibles, pas à un opcode « secret ».
- `--break`/`--disasm-break`/`--sym` de `run` sont réservés à `--headless`
  (pas de breakpoints dans l'interface fenêtrée ni de watchpoints
  conditionnels/compteurs de passages) ; les adresses de breakpoint sont des
  adresses CPU 24 bits, contrôlées à chaque instruction exécutée.
- Les cartouches à mapping exotique restent lus via `Cartridge::rom_offset` ;
  une adresse de `disasm` non mappée est refusée tandis qu'un breakpoint
  24 bits syntaxiquement valide mais jamais exécuté termine simplement le run.

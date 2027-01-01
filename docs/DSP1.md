# DSP-1 HLE déterministe (M6-A1)

> Ce moteur sert de **repli sans firmware** et reste partiel. Avec un firmware
> fourni par l'utilisateur, la puce est émulée exactement : voir
> [DSP-FIRMWARE.md](DSP-FIRMWARE.md).

Ce document décrit le support **cœur uniquement** du coprocesseur DSP-1 dans
`sfcrecomp` : détection cartouche, mapping mémoire, protocole hôte à deux
registres, commandes mathématiques couvertes, limites et intégration aux save
states (introduit au format v2, format courant : v4).

Aucun firmware, aucune ROM commerciale et aucune table de données propriétaire
(par exemple `SinTable`/`DataRom` du uPD77C25) ne sont embarqués ni reproduits.
Les commandes couvertes sont calculées en arithmétique entière pure, de façon
déterministe et indépendante de la plateforme. Les commandes non couvertes
échouent explicitement (**fail-closed**) au lieu de renvoyer des valeurs
inventées.

## 1. Détection cartouche

### Par en-tête

Le champ `rom_type` du header SNES (`$FFD6`, ou `$7FD6` en LoROM) désigne la
famille DSP avec les valeurs `$03..=$05`. Ce header ne distingue pas DSP-1,
DSP-1A, DSP-1B, DSP-2, DSP-3 ou DSP-4 : les DSP-2/3/4 sont reconnus par le
titre interne, les autres cartouches sont traitées comme des DSP-1. Les mappings acceptés
par détection automatique sont LoROM et HiROM classiques (`map_mode` `$20` ou
`$21`, bit FastROM `$10` ignoré) :

```rust
let cart = Cartridge::from_bytes(bytes)?;
assert_eq!(cart.coprocessor, Coprocessor::Dsp1); // si header $03..$05 + LoROM/HiROM
```

`Coprocessor` vaut `None`, `Dsp1`, `Dsp2`, `Dsp3` ou `Dsp4`. Les cartouches sans en-tête DSP gardent
exactement le comportement antérieur (aucun port n'est intercepté).

### Surcharge explicite

Pour les ROMs synthétiques, les prototypes ou les révisions non distinguables
par header, l'API explicite permet de forcer ou retirer le coprocesseur :

```rust
let cart = Cartridge::from_bytes(bytes)?.with_coprocessor(Coprocessor::Dsp1);
// ou
cart.set_coprocessor(Coprocessor::None);
```

La surcharge doit être appliquée avant la création du `Bus`/`Snes` (le `Bus`
instancie le DSP à partir de `cart.coprocessor`).

## 2. Mappings mémoire exposés

`Cartridge::dsp1_mapping()` retourne un `Dsp1Mapping` (`board`, `data`,
`status`) et `Cartridge::dsp1_port(bank, addr)` un `Option<Dsp1Port>`
(`Data` ou `Status`). Les miroirs `$80+` sont acceptés (`bank & $7F`). Les
plages ci-dessous sont exposées publiquement :

| Variante (`Dsp1Board`) | Condition | Banques (+ miroirs) | DR (données) | SR (statut, lecture seule) |
|---|---|---|---|---|
| `LoRomSmall` | LoROM, ROM ≤ 1 Mio | `$20..=$3F` (`$A0..=$BF`) | `$8000..=$BFFF` | `$C000..=$FFFF` |
| `LoRomLarge` | LoROM, ROM > 1 Mio (prototype) | `$60..=$6F` (`$E0..=$EF`) | `$0000..=$3FFF` | `$4000..=$7FFF` |
| `HiRom` | HiROM ou ExHiROM | `$00..=$1F` (`$80..=$9F`) | `$6000..=$6FFF` | `$7000..=$7FFF` |

- La variante `LoRomLarge` est retenue pour les tailles ROM strictement
  supérieures à 1 Mio ; `LoRomSmall` sinon.
- Pour les mappings étendus (`ExLoROM`/`ExHiROM`), la surcharge explicite
  `Coprocessor::Dsp1` réutilise le profil LoROM/HiROM correspondant.
- Les mappings ROM/SRAM existants (`rom_offset`, `sram_size`, `sram_offset`)
  ne changent pas. La DRAM interne du uPD77C25 (256 mots) et sa Data ROM
  (1024 mots) ne sont pas mappées côté CPU.
- Le port DSP-1 est routé **avant** la ROM/SRAM du bus : dans les fenêtres
  DR/SR, une lecture/écriture ne touche jamais la ROM ni la SRAM. Hors de ces
  fenêtres, LoROM/HiROM/ExLoROM/ExHiROM fonctionnent comme avant.

## 3. Protocole hôte (ports DR/SR)

- **SR** (`Dsp1Port::Status`) : lecture seule. Le HLE étant instantané, le
  registre renvoie toujours `$80` (`DSP1_STATUS_READY` : bit 7 `RQM` = prêt,
  bits bas à 0). Une écriture sur SR est ignorée.
- **DR** (`Dsp1Port::Data`) : écritures et lectures octet par octet.
  1. Écrire l'octet de commande.
  2. Écrire les paramètres par mots de 16 bits, **octet bas d'abord** (LSB
     first), dans l'ordre de la commande.
  3. Lire les résultats par mots de 16 bits, **octet bas d'abord**. Après
     toutes les sorties attendues, la lecture suivante renvoie `$80`
     (sentinelle de fin). Une lecture DR hors phase de sortie renvoie `$80`.
- **Synchronisation** : toute écriture de `$80` sur DR en cours de collecte
  ou en erreur abandonne la transaction et remet le DSP en attente de
  commande (`Dsp1Phase::WaitingCommand`).

### Fail-closed

Le DSP entre en phase `Error` (`Dsp1Fault`) et ne produit plus que `$80` en
lecture DR jusqu'à une écriture de `$80` sur DR ou un reset machine :

- commande non couverte ;
- écriture DR pendant que des sorties n'ont pas été consommées
  (`Dsp1Phase::OutputReady`).

Pendant la phase `Error`, les octets écrits sur DR (hors `$80`) sont ignorés et
la faute d'origine est conservée. Une incohérence cartouche/bus (port DSP
détecté sans instance `Dsp1`) renvoie également `$80` et ignore les écritures.

## 4. Commandes couvertes

Liste canonique exposée par `dsp1::SUPPORTED_COMMANDS` et
`dsp1::command_spec(opcode)`. Les mots manipulés sont des `i16` en
complément à deux. Sauf mention contraire, les calculs intermédiaires sont en
32 bits et les dépassements éventuels sont ramenés au modulo 16 bits des
mots de sortie.

| Opcode | Nom | Entrées (mots 16 bits) | Sorties | Calcul |
|---|---|---|---|---|
| `$00` | `MULTIPLY` | `a, b` | `r` | `(a*b) >> 15`, troncature arithmétique vers −∞ |
| `$20` | `MULTIPLY+1` | `a, b` | `r` | `((a*b) >> 15) + 1` (i16) |
| `$10` | `INVERSE` | `coeff, exp` | `coeff', exp'` | inverse flottant normalisé, voir §5.2 |
| `$04` | `TRIANGLE` | `angle, rayon` | `y, x` | `(sin*rayon)>>15`, `(cos*rayon)>>15` |
| `$08` | `RADIUS` | `x, y, z` | `lo, hi` | `(x²+y²+z²)<<1` en 32 bits (mot bas, mot haut) |
| `$18` | `RANGE` | `x, y, z, r` | `d` | `(x²+y²+z²−r²) >> 15` |
| `$38` | `RANGE+1` | `x, y, z, r` | `d` | `((x²+y²+z²−r²) >> 15) + 1` |
| `$28` | `DISTANCE` | `x, y, z` | `d` | `floor(sqrt(x²+y²+z²))`, saturé à `32767` |
| `$0C` | `ROTATE` | `angle, x, y` | `x', y'` | rotation 2D, voir §5.3 |
| `$1C` | `POLAR` | `az, ay, ax, x, y, z` | `x', y', z'` | rotation 3D composée Z puis Y puis X |

Il n'existe pas d'opcode de division natif dans cet ensemble : la division
s'effectue via `INVERSE` suivi d'une multiplication. Les commandes non
couvertes (par exemple `$06` projection, commandes d'attitude/rasters,
opérations mémoire DRAM/Data ROM, lecture de version ou toute autre valeur
d'opcode) renvoient `Dsp1Error::UnsupportedCommand` côté API et déclenchent le
fail-closed côté protocole.

## 5. Formats et arrondis

### 5.1 Multiplication et trigonométrie

- `MULTIPLY` : produit `i32` puis décalage arithmétique `>> 15` (troncature
  vers −∞, y compris pour les produits négatifs). `MULTIPLY+1` ajoute 1 au
  résultat i16.
- `sin_cos_16(angle)` : angle 16 bits représentant un tour complet (`65536`
  unités, `$4000` = 90°). CORDIC entier à 16 itérations avec les constantes
  `atan(2^-i)` dérivées mathématiquement et un gain `K` mis à l'échelle
  `round(0.607252935 * 32768) = 19898`. Les quatre points cardinaux sont
  exacts : `sin(0)=0, cos(0)=32767`, `sin($4000)=32767, cos($4000)=0`,
  `sin(−$4000)=−32767`, `sin($8000)=0, cos($8000)=−32768`. Ailleurs,
  l'erreur typique est de l'ordre de quelques LSB (≤ ~3 LSB sur les tests de
  référence), avec les symétries attendues à l'arrondi près. Aucune table
  trigonométrique copyrightée n'est utilisée.
- `TRIANGLE` : chaque produit `sin*rayon` et `cos*rayon` est décalé `>> 15`
  indépendamment avant écriture des deux mots de sortie (`sin` puis `cos`).

### 5.2 Inverse flottant

`inverse_fixed(coeff, exp)` renvoie `(coeff', exp')` tel que
`coeff' * 2^exp' ≈ 1 / (coeff * 2^exp)` avec `|coeff'|` normalisé dans
`[0x4000, 0x7FFF]` :

- `coeff == 0` → convention documentée `(0x7FFF, 0x002F)` (indépendante de
  `exp`) ;
- `coeff == -32768` est borné en magnitude à `32767` avant normalisation ;
- la magnitude est décalée à gauche jusqu'à atteindre `>= 0x4000` en
  décrémentant `exp` ; la mantisse est ensuite calculée par division entière
  arrondie au plus proche (`(2^29 + c/2) / c`) et l'exposant final vaut
  `1 - exp_normalisé` ;
- le signe est conservé ; le cas exact `c == 0x4000` produit `±0x7FFF`/`-0x4000`
  selon le signe.

Cette implémentation n'utilise pas la table de graine du firmware ; elle est
déterministe et documentée par les tests unitaires.

### 5.3 Rotations

Les angles sont ceux de `sin_cos_16`. Chaque produit est décalé `>> 15`
**avant** les additions/soustractions, puis le résultat est tronqué en i16 :

- `ROTATE` : `x' = (y*sin)>>15 + (x*cos)>>15`,
  `y' = (y*cos)>>15 - (x*sin)>>15`.
- `POLAR` : rotation autour de Z de `(x, y)` par `az`, puis autour de Y de
  `(x, z)` par `ay`, puis autour de X de `(y, z)` par `ax`. Les produits sont
  décalés à chaque étape. Avec des angles nuls, `cos(0) = 0x7FFF` induit une
  perte d'environ 1 LSB par axe et par rotation (comportement couvert par les
  tests).

### 5.4 Radius, Range et Distance

- `RADIUS` calcule `x²+y²+z²` (i32, enveloppement modulo 2³²), multiplie par
  2 et renvoie les 16 bits bas puis les 16 bits hauts.
- `RANGE`/`RANGE+1` calculent `x²+y²+z²−r²` en i32 (enveloppement), décalent
  arithmétiquement `>> 15`, puis `RANGE+1` ajoute 1 en i16.
- `DISTANCE` calcule la somme des carrés en i64 non signé, prend la racine
  carrée entière exacte par plancher (algorithme binaire déterministe) et
  sature le résultat à `i16::MAX` (`32767`).

## 6. Reset et save states (format v2)

- `Bus::new` crée un `Dsp1` si et seulement si
  `cart.coprocessor == Coprocessor::Dsp1`.
- `Bus::reset_machine` réinitialise le protocole DSP (transaction abandonnée,
  faute effacée) en même temps que PPU/APU/CPU.
- `STATE_VERSION` passe de `1` à `2`. Le payload de la section bus ajoute :
  1. le discriminant `Coprocesseur` (`0` = aucun, `1` = DSP-1), vérifié contre
     la cartouche au chargement ;
  2. si présent, l'état protocole `Dsp1` : phase (`WaitingCommand`,
     `Collecting`, `OutputReady`, `Error`), commande, longueurs/positions et
     buffers d'entrée/sortie, type et argument de faute. Les longueurs, bornes
     et cohérences phase/faute sont validées au chargement ; toute valeur
     invalide est rejetée sans mutation de l'état courant.
- Les états v1 sont refusés avec une erreur de version explicite. Un état DSP
  chargé sur une cartouche sans DSP (ou inversement) est refusé (erreur
  « coprocesseur »). Le round-trip `save → load → save` est canonique, y
  compris au milieu d'une collecte d'entrées.

## 7. Tests synthétiques

Les tests CI n'utilisent aucune ROM commerciale :

- `dsp1::tests` : spécifications/commandes, valeurs exactes de multiplication,
  inverse, cardinales et CORDIC, radius/range/distance/rotations, protocole
  hôte DR/SR et sync `$80`, fail-closed, déterminisme et sérialisation DSP ;
- `cartridge::tests` : détection header `$03..$05` et matrice de rejet,
  surcharge explicite, mappings LoROM petit/grand et HiROM avec miroirs, non
  régression ExLoROM/ExHiROM et mappings ROM/SRAM existants ;
- `bus::tests` : accès CPU DR/SR sur cartouches DSP-1 synthétiques LoROM
  petit/grand et HiROM (miroirs inclus), statut prêt, sentinelle `$80`,
  reset, fail-closed, absence de ports DSP et miroirs LoROM inchangés sur
  cartouche sans DSP ;
- `state::tests` : bump v2 et rejet v1, round-trip au milieu d'une transaction
  DSP, poursuite identique des sorties, refus d'état incompatible sans
  mutation.

Les ROMs sans DSP-1 conservent les mêmes horloges, hashes et mappings qu'avant
M6-A1.

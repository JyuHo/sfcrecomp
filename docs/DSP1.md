# DSP-1 sans firmware

Sans firmware fourni par l'utilisateur, `sfcrecomp` émule le DSP-1 par une
réécriture de ses 32 commandes (`crates/sfcrecomp-core/src/dsp1.rs`). Ses
réponses sont identiques, bit pour bit, à celles d'un DSP-1B pour toutes les
commandes documentées. Avec un firmware, la puce elle-même est émulée : voir
[DSP-FIRMWARE.md](DSP-FIRMWARE.md).

Le dépôt ne contient ni le programme de la puce ni une copie de ses tables. Les
commandes suivent la documentation publique du DSP-1, et les détails d'arrondi
ont été établis en comparant les réponses à celles de la puce. Les tables de
sinus, de racines et d'inverses sont calculées à la compilation par leur formule.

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

La console écrit l'opcode, puis les entrées, puis lit les sorties, par mots de
16 bits, octet bas d'abord. Le registre de statut (SR) indique l'étape :

| SR | Étape |
|---|---|
| `$84` | attend un opcode (transfert de 8 bits) |
| `$80` | attend l'octet bas d'un mot |
| `$90` | attend l'octet haut d'un mot |

- Les opcodes à partir de `$40`, dont `$80`, sont ignorés.
- La puce ne distingue pas lectures et écritures : les deux font avancer le
  transfert. Lire DR pendant l'envoi fournit donc son contenu comme entrée.
- Après la dernière sortie, DR vaut `$80`.
- Le raster (`$0A`) enchaîne les lignes sans nouvelle commande. Il s'arrête quand
  la console remplace le quatrième mot d'une ligne par une autre valeur.

## 4. Commandes

| Opcode | Commande | Entrées | Sorties |
|---|---|---|---|
| `$00` / `$20` | produit 1.15 ; `$20` force le bit 0 à 1 | `a, b` | `a*b` |
| `$10` | inverse flottant | `mantisse, exposant` | `mantisse, exposant` |
| `$04` | sinus et cosinus | `angle, rayon` | `sin, cos` |
| `$08` | somme des carrés × 2 | `x, y, z` | `bas, haut` |
| `$18` / `$38` | écart à une sphère ; `$38` ajoute 1 | `x, y, z, r` | `d` |
| `$28` | norme d'un vecteur | `x, y, z` | `r` |
| `$0C` | rotation 2D | `angle, x, y` | `x, y` |
| `$1C` | rotation 3D | `az, ay, ax, x, y, z` | `x, y, z` |
| `$14` | rotation d'une attitude | `az, ax, ay, u, f, l` | `az, ax, ay` |
| `$01` / `$11` / `$21` | définit la matrice A / B / C | `échelle, az, ay, ax` | — |
| `$0D` / `$1D` / `$2D` | repère global vers objet | `x, y, z` | `f, l, u` |
| `$03` / `$13` / `$23` | repère objet vers global | `f, l, u` | `x, y, z` |
| `$0B` / `$1B` / `$2B` | produit scalaire avec l'axe avant | `x, y, z` | `s` |
| `$02` | place la caméra | `fx, fy, fz, lfe, les, aas, azs` | `vof, vva, cx, cy` |
| `$0A` | matrice Mode 7 par ligne | `ligne` | `a, b, c, d` (répété) |
| `$06` | projette un objet à l'écran | `x, y, z` | `h, v, échelle` |
| `$0E` | point au sol d'une position d'écran | `h, v` | `x, y` |
| `$0F` | test de la mémoire | `0` | `0` (réussi) |
| `$2F` | révision de la puce | `0` | `$0101` (DSP-1B) |
| `$1F` | lecture de la table interne | `0` | 1024 mots, tous nuls ici |

Les autres opcodes de `$00` à `$3F` sont des doublons. Ils sont exacts, sauf ceux
de la section suivante.

Un tour vaut 65536 unités d'angle. Deux défauts de la puce sont reproduits : les
bits bas d'un produit sont perdus pour une normalisation de 4 bits, et un
alignement de 11 bits emploie le facteur 1 au lieu de 16.

## 5. Limites

- **Durée des calculs** : les réponses sont immédiates. Un jeu qui attend la puce
  avance donc un peu plus vite : *Super Mario Kart* se décale parfois d'une image.
- **Doublons non documentés** : `$12`, `$22`, `$32`, `$16`, `$26`, `$36`, `$1E`,
  `$2E`, `$3E`, `$34`, `$31`, `$35`, `$39`, `$3D`, `$33`, `$1A`, `$2A` et `$3A`
  ont sur la puce des effets légèrement ou totalement différents. Ils sont
  traités ici comme leur commande d'origine.
- **`$0F`** n'efface pas les matrices ni la caméra, contrairement à la puce.
- Les erreurs propres au DSP-1 d'origine, corrigées sur le DSP-1B, ne sont pas
  reproduites.

## 6. Save states

Le format v5 enregistre la transaction en cours, les trois matrices et la
caméra. Les états v4 d'un jeu DSP-1 sans firmware sont refusés ; les autres
restent lisibles. Voir [SAVE-STATES.md](SAVE-STATES.md).

## 7. Validation (2027-01-02, locale)

- Calculs : 7,5 millions de réponses comparées à la puce (21 commandes, entrées
  aléatoires, petites et limites), aucune différence.
- Protocole : 2,9 millions d'accès aléatoires, statuts et données identiques.
- Jeux sans firmware, 600 images sans entrées : huit sur neuf identiques à
  MesenCE. Le neuvième, *Super Mario Kart (U)*, affiche les mêmes images (591
  sur 600), avec le décalage décrit plus haut.

En CI, `dsp1::tests` vérifie chaque commande contre des réponses relevées sur la
puce, le protocole, le raster et la reprise d'état.

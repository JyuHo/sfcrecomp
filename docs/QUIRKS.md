# Quirks de précision du cœur (M5-D)

Ce document décrit les quirks de précision audités et corrigés dans
`sfcrecomp-core` par rapport au comportement de référence de **MesenCE**, ainsi
que les points laissés hors périmètre ou connus comme approximatifs.

Les sémantiques implémentées sont réécrites en Rust à partir de sources
publiques de référence :

- MesenCE (`nesdev-org/MesenCE`), fichiers `SnesMemoryManager.cpp`,
  `InternalRegisters.cpp`, `SnesPpu.cpp`, `SnesControlManager.cpp`,
  `SnesDmaController.cpp`, `RegisterHandlerB.cpp`, `AluMulDiv.cpp` ;
- la spécification publique SNES/fullsnes (I/O map, open bus CPU/PPU/DMA,
  prelecture VRAM, accès CGRAM, compteurs H/V) ;
- les ROMs de test libres `snes-test-roms` (undisbeliever, licence zlib).

Aucun firmware, aucune ROM commerciale, aucun hash de ROM commerciale et
aucune table de données propriétaire ne sont embarqués ou versionnés.

## 1. Open bus CPU et registres I/O

### 1.1 Règle générale

- Une **écriture CPU** ne met **jamais** à jour l'open bus (MesenCE
  `SnesMemoryManager::Write` ne touche pas `_openBus`). C'était auparavant une
  divergence : `cpu_write` écrasait l'open bus avec la valeur écrite.
- Une **lecture CPU** hors handler A (`$4000-$4FFF` dans les banques basses,
  miroirs `$80-$BF` inclus) met à jour l'open bus avec la valeur lue : WRAM et
  miroirs, ROM, SRAM, PPU/B-bus, APU, ports WRAM. Les lectures des registres
  CPU/DMA (`$4016-$4017`, `$4200-$5FFF`) ne modifient pas l'open bus externe.
- Les lectures non mappées renvoient l'open bus courant sans le changer.

### 1.2 Bits inutilisés et registres en écriture seule

| Registre | Comportement corrigé / vérifié |
|---|---|
| `$4210` RDNMI | bit7 = flag NMI, **bit1 toujours à 1** (révision CPU), bits6-4 = open bus, bit0 = 0. Le bit1 était auparavant perdu quand le flag NMI valait 1. |
| `$4211` TIMEUP | bit7 = flag IRQ, bits6-0 = open bus ; acquittement différé tant que `need_irq != 0`. |
| `$4212` HVBJOY | bit7 = VBlank (`scanline >= première ligne VBlank`), bit6 = HBlank (0 pour H=1..274, 1 sinon), bits5-1 = open bus, bit0 = auto-joypad occupé. |
| `$4213` RDIO | renvoie la dernière valeur écrite dans WRIO (`$4201`). Valeur d'allumage WRIO = `$FF` (bit7 à 1), comme MesenCE. |
| `$4214-$4217` | résultats ALU lisibles intégralement, sans open bus ; lectures sans effet sur l'open bus externe. Une multiplication écrase désormais `RDDIV` (`$4214/15`) avec `WRMPYB` en octet bas et `0` en octet haut (fullsnes/MesenCE). |
| `$4016` | bits7-2 = open bus, bit1 = 0 (sauf retour périphérique), bit0 = donnée série. |
| `$4017` | bits7-5 = open bus, bits4-2 forcés à 1, bit1 = 0 (sauf retour multitap/périphérique), bit0 = donnée série. |
| `$2181-$2183` | registres d'adresse WRAM en **écriture seule** : les lectures renvoient l'open bus CPU (auparavant la valeur de WMADD était renvoyée). |
| `$4202-$4206`, `$4207-$420A` | registres en écriture seule : les lectures renvoient l'open bus (auparavant `$4207-$420A` renvoyaient HTIME/VTIME). |
| `$430B` / `$430F` | partagent le même octet (miroir) ; `$430C-$430E` sont ignorés en écriture et renvoient l'open bus en lecture. |

### 1.3 Open bus PPU1 / PPU2 et miroirs

Le PPU possède deux latches d'open bus internes, distincts de l'open bus CPU
externe, désormais sérialisés dans les save states (version 3) :

- **PPU1** (`ppu1_open_bus`) : mis à jour par chaque lecture de `$2134-$2136`
  (produit Mode 7 signé calculé à la lecture), `$2138` (OAMDATA), `$2139/$213A`
  (VRAMDATA) et `$213E` (STAT77). Il est renvoyé intégralement par les lectures
  des registres en écriture seule dont le décodage partiel
  `addr & $210F` correspond à `$2104-$2106` ou `$2108-$210A` (par exemple
  `$2104`, `$2114-$2116`, `$2118-$211A`, `$2124-$2126`, `$2128-$212A`,
  `$2184`, `$2304`, `$2F04`, hors plages APU/WRAM interceptées), et fournit
  STAT77 bit4.
- **PPU2** (`ppu2_open_bus`) : mis à jour par `$213B` (CGRAMDATA), `$213C/D`
  (OPHCT/OPVCT) et `$213F` (STAT78). Il fournit le bit7 de l'octet haut de
  `$213B`, les bits7-1 de l'octet haut de `$213C/D` et STAT78 bit5.
- Les adresses `$2000-$2FFF` (hors `$2140-$217F` APU et `$2180` WMDATA) sont
  routées vers le PPU comme dans `RegisterHandlerB` de MesenCE ; les accès aux
  miroirs de registres en écriture seule renvoient l'open bus PPU1 ou CPU selon
  le masque `addr & $210F`.
- `$213E` STAT77 : version PPU1 = 1, bits6/7 = overflow range/time, bit4 =
  PPU1 open bus, bits5/3-1 = 0 ; la valeur lue est mémorisée dans PPU1.
- `$213F` STAT78 : bit7 = trame impaire (`odd_frame`), bit6 = latch H/V actif,
  bit5 = PPU2 open bus, bit4 = région PAL, bits1-0 = version PPU2 (3) ; la
  valeur lue est mémorisée dans PPU2. Le bit6 n'est acquitté que si WRIO.7 est
  à 1 ; les sélecteurs bas/haut de `$213C/$213D` sont toujours remis à zéro.

### 1.4 DMA et HDMA

- `ReadDma` / `WriteDma` mettent à jour l'open bus avec la valeur lue/écrite,
  y compris en cas d'exclusion ou d'écriture ignorée (modèle MesenCE).
- Lecture via bus A d'un registre bus B (`$2100-$21FF` dans les banques
  basses) : open bus, sans effet de bord PPU/APU/WRAM.
- Lecture/écriture DMA des registres contrôleur (`$420B`, `$420C`,
  `$4300-$437F`) : open bus / écriture ignorée.
- Les lectures de tables HDMA (`InitHdmaChannels`,
  `ProcessHdmaChannels`) passent désormais par `ReadDma(..., forBusA=true)` :
  elles mettent à jour l'open bus et respectent l'exclusion des registres
  `$2100-$21FF`/contrôleur DMA (auparavant elles lisaient directement le bus
  sans mettre à jour l'open bus ni bloquer les registres bus B).
- Les chemins spéciaux `$2180 <-> WRAM` conservent leurs règles MesenCE
  (valeur invalide `$FF` et open bus `$FF` pour `$2180 -> WRAM` ; aucun
  transfert et open bus inchangé pour `WRAM -> $2180`).

## 2. Latches et registres PPU

### 2.1 `$2137` SLHV, `$4201.WRIO.7` et compteurs `$213C/$213D`

- `$2137` ne verrouille les compteurs H/V **que si `$4201.7` (WRIO.7) est à
  1**. La lecture renvoie l'open bus CPU externe et ne touche pas aux latches
  PPU1/PPU2.
- La retombée de WRIO.7 par écriture de `$4201` verrouille également les
  compteurs, avec la même condition de front (1 -> 0).
- La valeur H verrouillée est `GetCycle()` de MesenCE, et non le numéro de dot
  brut : conversion depuis `hClock` avec les dots 323 et 327 à 6 clocks master
  (`hClock <= 1292 : hClock >> 2`, `<= 1310 : (hClock - 2) >> 2`, sinon
  `(hClock - 4) >> 2`). La valeur V est la scanline courante.
- `$213C/$213D` renvoient l'octet bas complet puis l'octet haut limité à son
  bit0, complété par les bits7-1 de l'open bus PPU2 ; chaque registre a son
  propre sélecteur bas/haut. Un latch H/V ne remet pas les sélecteurs à zéro ;
  une lecture de `$213F` le fait.
- La valeur d'allumage de WRIO est `$FF` (bit7=1), ce qui permet le latch SLHV
  avant toute écriture de `$4201` (comportement utilisé par
  `inidisp_brightness_delay.sfc`, qui lit `$2137` sans écrire WRIO).

### 2.2 `$2138` OAMDATA et seuils VBlank

- La lecture `$2138` renvoie l'octet OAM, incrémente l'adresse OAM interne
  (`& $3FF`) et met à jour l'open bus PPU1.
- Les seuils `OAMDATA` et le reset d'adresse OAM sur écriture `$2100` en forced
  blank utilisent la **première ligne de VBlank de la trame** (225 sans
  overscan, 240 avec overscan), et non plus des constantes 225/240 :
  - `$2100` en forced blank ne réinitialise l'adresse OAM que sur cette ligne ;
  - la copie haute table OAMDATA pendant le rendu (`!forced_blank &&
    scanline < vblank_start`) reste donc active jusqu'à la ligne 239 en
    overscan.
- `$2102/$2103` mettent à jour l'adresse OAM interne ; l'adresse utilisée
  pendant le rendu reste l'index d'évaluation/de fetch (`hClock <= 1020` ou
  `oamTimeIndex`), comme MesenCE. L'écriture `$2104` conserve son
  comportement de latch paire/impaire et de copie de la table haute.

### 2.3 `$2139/$213A` VRAM, prélecture et `$2115/$2116/$2117`

- **Prélecture** : le buffer de lecture VRAM est rechargé depuis l'adresse
  courante :
  1. après toute écriture de `$2116` ou `$2117` (prefetch après changement
     d'adresse) ;
  2. **avant** l'incrément d'adresse lors d'une lecture `$2139` (si
     `VMAIN.7=0`) ou `$213A` (si `VMAIN.7=1`).
- Hors fenêtre d'accès VRAM (rendu actif sans forced blank), le prefetch
  recharge `0` (MesenCE `UpdateVramReadBuffer`).
- Les écritures `$2118/$2119` incrémentent l'adresse mais **ne modifient pas**
  le buffer de prélecture (auparavant `vram_inc` rechargeait le buffer et
  écrasait le résultat après incrément).
- L'adresse VRAM est sur 15 bits : le bit7 écrit dans `$2117` est ignoré et
  l'incrément boucle de `$7FFF` à `$0000`. Les modes d'incrément 1/32/128,
  l'incrément sur second registre (`VMAIN.7`) et les remappages 2/4/8 bits
  (`VMAIN.2-3`) restent ceux de MesenCE.
- Les lectures mettent à jour l'open bus PPU1 avec l'octet renvoyé.

### 2.4 `$2121/$2122/$213B` CGRAM

- L'écriture `$2121` fixe CGADD et remet le flip-flop à zéro ; `$2122` alterne
  octet bas (complet) et octet haut (masque `& $7F`) puis incrémente CGADD
  modulo 256. Une lecture `$213B` partage le même flip-flop que l'écriture
  (`CgramAddressLatch`) : une écriture basse suivie d'une lecture `$213B` est
  interprétée comme une lecture haute.
- **Lecture `$213B`** : le premier accès renvoie l'octet bas complet (sans
  injection d'open bus, ce qui était auparavant faux) ; le second renvoie les
  7 bits hauts et le bit7 de l'open bus **PPU2** (et non l'open bus CPU
  externe). Chaque accès met à jour l'open bus PPU2. CGADD n'est incrémenté
  qu'après le second accès.
- La fenêtre d'accès CGRAM (`can_access_cgram`) suit MesenCE : VBlank,
  scanline 0, forced blank, ou `hClock < 88` / `>= 1096`. Hors fenêtre, la
  lecture/écriture utilise l'adresse CGRAM interne du PPU.

## 3. Save states : version 3

Les deux latches d'open bus internes du PPU (`ppu1_open_bus`,
`ppu2_open_bus`) sont désormais nécessaires à la reprise exacte des lectures
`$213B/$213C/$213D/$213E/$213F` et des miroirs. Ils sont sérialisés dans la
section PPU des save states.

- `STATE_VERSION` passe de **2 à 3**.
- Les états v1 et v2 sont refusés explicitement (message de version).
- Les tests de round-trip vérifient la conservation des open bus PPU1/PPU2,
  du latch H/V, des sélecteurs de compteurs, du flip-flop CGRAM et du buffer
  VRAM, y compris au milieu d'une transaction (`save -> load -> save`
  canonique).
- La session principale doit reporter ce bump dans `docs/SAVE-STATES.md`
  (hors périmètre de cette tranche).

## 4. Points hors périmètre / limites connues

Ces points restent conformes au comportement actuel et sont documentés plutôt
que devinés :

- **Timing ALU mul/div (`$4202-$4206`, `$4214-$4217`)** : le cœur calcule le
  résultat immédiatement à l'écriture (modèle M2). Les compteurs de cycles
  internes (8 cycles CPU pour la multiplication, 16 pour la division), le
  blocage des écritures pendant l'opération et les valeurs intermédiaires lues
  avant la fin ne sont pas simulés. Les valeurs finales, le cas diviseur nul
  (`RDDIV=$FFFF`, `RDMPY=dividende`) et l'écrasement de `RDDIV` par une
  multiplication sont alignés.
- **Adresse CGRAM interne pendant le rendu** : `InternalCgramAddress` n'est pas
  mise à jour à chaque échantillon de pixel BG/sprite ; les accès `$2122` /
  `$213B` hors fenêtre d'accès CGRAM utilisent l'adresse interne approchée
  existante (0/backdrop) plutôt que la dernière couleur réellement lue.
- **SuperScope / lightgun** : la requête de latch de position est appliquée
  immédiatement par l'API `set_superscope_state` au lieu d'être planifiée au
  dot/front externe comme `SetLocationLatchRequest` de MesenCE ; le latch
  logiciel `$2137` et la retombée `$4201.7` sont, eux, couverts.
- **Open bus sans décroissance** : l'open bus conserve la dernière valeur
  indéfiniment (pas de décroissance/High-Z liée à un câble XBOO ou à une
  longue série d'adresses non mappées) ; comportement par défaut de MesenCE
  sans matériel externe.
- **Cheats Game Genie** : un remplacement de lecture Game Genie s'applique
  avant la mise à jour de l'open bus et apparaît donc comme la valeur lue dans
  l'open bus, alors que MesenCE applique le cheat après avoir mémorisé la
  valeur matérielle. Le module `cheats` reste hors périmètre de cette tranche.
- **Valeurs d'allumage de registres non liés** : `reset_machine` remet encore
  à zéro les registres DMA (`$43xx`), les opérandes ALU (`WRMPYA`, dividende)
  et les timers H/V (`HTIME`/`VTIME`) au lieu des valeurs d'allumage
  documentées par MesenCE (`$FF`, `$FFFF`, `$1FF`). WRIO fait exception
  (`$FF`) car son bit7 conditionne le latch SLHV.
- **Overclock / lignes VBlank étendues** : les réglages d'overclock de
  MesenCE ne sont pas modélisés ; la première ligne de VBlank reste 225
  (240 en overscan), ce qui correspond aux réglages de référence utilisés
  pour les validations.
- **Reset soft vs power-on** : `reset_machine` réinitialise WRIO à `$FF`
  (valeur d'allumage) ; `SnesConsole::Reset` de MesenCE conserve la dernière
  valeur de `IoPortOutput`. Le démarrage à froid est identique.

## 5. Tests synthétiques ajoutés

- `ppu::tests` :
  - `ppu_cgram_read_shared_latch_and_openbus` (CGRAM bas/haut, open bus PPU2,
    flip-flop partagé, fenêtre d'accès) ;
  - `ppu_oam_read_ppu1_openbus_and_mirrors` (OAM read, table haute, miroirs
    `addr & $210F`, STAT77/PPU1) ;
  - `ppu_counters_stat78_latch_and_openbus` (OPHCT/OPVCT, open bus PPU2,
    STAT78 bit7-5/PAL/version, acquittement conditionnel WRIO.7, toggles) ;
  - `ppu_vram_prefetch_before_increment_and_no_prefetch_on_write` (prélecture
    VMADD, lectures basses/hautes, incrément sur second registre, écritures
    sans prefetch, masque 15 bits, wrap, accès hors VBlank) ;
  - `ppu_oam_threshold_uses_vblank_start_and_overscan` (seuils 225/240 et
    copie haute OAMDATA en overscan).
- `bus::tests` :
  - `open_bus_cpu_writes_and_read_handler_rules` ;
  - `open_bus_unused_io_bits_and_write_only_registers` ($4210/11/12/13,
    $4016/17, $2181-83, $4202-0A, $4214-17, `RDDIV` après multiplication) ;
  - `dma_registers_mirrors_and_open_bus` ($430B/F, $430C-E) ;
  - `dma_hdma_read_write_open_bus_and_bus_a_exclusions` (ReadDma/WriteDma,
    transfert DMA réel, lectures de tables HDMA) ;
  - `open_bus_ppu_internal_mirrors_and_latch_registers` (routes bus, open bus
    PPU1/PPU2, MPY Mode 7, STAT77/78) ;
  - `slhv_latch_only_when_wrio7_and_uses_get_cycle` (WRIO.7, GetCycle au dot
    324, retombée `$4201`, lecture des compteurs) ;
  - `cgram_oam_vram_ports_through_bus` (accès ports CPU CGRAM/VRAM).
- `state::tests` :
  - `state_version_3_rejects_v2_and_roundtrips_dsp1_protocol` (bump v3, rejet
    v1/v2) ;
  - `state_roundtrip_preserves_ppu_open_bus_latches_and_cgram_flipflop`.

## 6. Validation locale

Validations exécutées localement avec des ROMs non versionnées :

- `cargo fmt --all --check` ;
- `cargo clippy --workspace --all-targets --locked -- -D warnings` ;
- `cargo test --workspace --locked` ;
- **16/16 ROMs locales** (300 frames, vidéo + audio PCM, comparaison au
  digest baseline avant changements) : identiques ;
- **F-Zero (Europe)** et **Aladdin (U) FR** : 1 200 frames, vidéo + audio PCM
  identiques au baseline (768 670 et 639 671 échantillons stéréo) ;
- **29/29 ROMs `snes-test-roms`** (120 frames, vidéo + audio) : identiques au
  baseline, y compris `inidisp_brightness_delay.sfc` qui valide le latch SLHV
  avec WRIO.7 à 1 dès l'allumage.

Les digests/hashes mesurés localement ne sont pas versionnés dans le dépôt.

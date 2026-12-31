# Save states déterministes (M5-D)

Le cœur Rust (`sfcrecomp-core`) expose des instantanés complets et
déterministes de la machine SNES :

```rust
let snapshot: Vec<u8> = snes.save_state()?;
// ... plus tard, sur une Snes construite avec la même cartouche ...
snes.load_state(&snapshot)?;
```

- `Snes::save_state() -> Result<Vec<u8>, String>`
- `Snes::load_state(&[u8]) -> Result<(), String>`

L'API ne dépend d'aucune bibliothèque externe et n'ajoute aucune dépendance
au cœur. Le CLI, le frontend, l'UI de sauvegarde et le rewind sont hors
périmètre de cette tranche (voir « Limites »).

## Format binaire

### En-tête (22 octets)

| Offset | Taille | Contenu |
|---|---|---|
| 0 | 8 | Magie ASCII `SFCSTATE` |
| 8 | 2 | Version du format (`u16` LE), actuellement `STATE_VERSION = 1` |
| 10 | 4 | Longueur du payload en octets (`u32` LE) |
| 14 | 8 | Checksum FNV-1a 64 du payload (`u64` LE) |
| 22 | N | Payload (little-endian, ordre canonique) |

Toutes les valeurs multi-octets du payload sont en little-endian. Les
booléens sont encodés sur un octet (`0` ou `1`) et relus strictement (toute
autre valeur est refusée). Les entiers signés utilisent la représentation
complément à deux de leur largeur.

### Payload

L'ordre des sections est fixe pour une version donnée :

1. **Région machine** (`u8` : `0` = NTSC, `1` = PAL).
2. **CPU 65816** : `pc`, `s`, `p`, `a`, `x`, `y`, `dbr`, `d`, `pbr`, `e`
   (0/1), `halt` (`0` Running, `1` WaitingInterrupt, `2` Stopped), `cycles`
   (`u64`). La trace de debug `Cpu::trace` n'est pas sérialisée.
3. **Bus, PPU et APU** :
   - **Identité de cartouche** : FNV-1a 64 des octets ROM, longueur ROM
     (`u64`), mapping (`u8` : 0 LoROM, 1 HiROM, 2 ExLoROM, 3 ExHiROM), offset
     d'en-tête (`u32`), checksum (`u16`), version (`u8`), région cartouche
     (`u8`). La ROM elle-même n'est **pas** recopiée dans le snapshot.
   - **SRAM** : longueur (`u32`) + octets. La longueur doit correspondre à
     `cart.sram_size()`.
   - **PPU** : région, VRAM 64 Kio (`32768 × u16`), CGRAM (256 × `u16`), OAM
     (544 octets), tous les registres `$2100-$2133` et latches, compteurs et
     statuts (`vblank`, `field`, `slhv`, `ophct/opvct`, overflows), pipeline
     BG (`layer_data` 4 × 33 `TileData`, offsets et bornes de fetch), pipeline
     sprites (`current_sprite`, index/compteurs d'évaluation, buffers
     priorité/couleur/palette), framebuffer courant et `fb_backup`
     (`FB_MAX_BYTES` chacun, dimensionnés pour le widescreen maximal),
     dimensions (`width`, `height`, `visible_lines`, `row_offset`), indicateurs
     hi-res/entrelacé/mosaic, `sprite_row`, état de ligne
     (`line_prepared`, `line_drawn`, `mosaic_counter`, `line_v`),
     `crop_auto_black`, `widescreen_requested`, `WidescreenConfig` complet
     (clés et champs avec discriminants stables) et `frame_margin`.
   - **APU / SPC700 / S-DSP** : ARAM 64 Kio, ports `in_port`/`out_port` et
     leurs files d'écritures différées (CPU→APU avec échéance de cycle,
     APU→CPU), registres de contrôle/test/DSP, drapeaux mémoire plate et
     `aux`, 3 timers SPC (rate, étages, cible, sortie), vitesses interne/externe,
     drapeaux d'écriture et d'activation des timers, registres SPC
     (`pc/a/x/y/sp/psw/halted/cycles`), état du moniteur IPL (machine à états
     discrète + champs `mon_*`), et S-DSP complet : registres internes et
     externes, 8 voix (enveloppe, état ADSR, adresse/offset BRR, compteurs,
     `sample_buffer[12]`), LFSR de bruit, compteur/step et buffers de
     pipeline, adresses d'échantillons, key-on/off, écho (buffers, pointeur,
     longueur, offset, historique, enable), et échantillons stéréo en attente
     dans `Dsp::audio`.
   - **WRAM** : 128 Kio, `sram_dirty`, `open_bus`.
   - **DMA / HDMA** : `dma_regs[128]`, `dma_active`, `hdma_enable`, `memsel`,
     `wrio`, `wmadd`, multiplicateur/dividende et résultats (`mul_a`, `mul_b`,
     `div_dividend`, `div_divisor`, `rddiv`, `rdmpy`), timers H/V (`htime`,
     `vtime`), 8 canaux HDMA complets (repeat, compteur de lignes, adresse et
     banque de table, taille de transfert, indirect, banque indirecte),
     `hdma_init_due`/`hdma_init_position`, drapeaux pending, délai de
     démarrage DMA et `dma_clock_counter`.
   - **Contrôleurs** : joypads bruts 1/2, `joypad_enable`, données
     auto-joypad, état du strobe et de la lecture série, périphériques de port
     (`InputDevice` : standard, multitap, souris, Super Scope), masks/shifts
     multitap, états souris et Super Scope complets (boutons, deltas,
     compteurs, latches).
   - **Interruptions et horloge** : NMI/IRQ (drapeaux, compteurs, verrou),
     `wai_over`, région bus, `master_cycles`, `frames`, `v_line`, `h_dot`,
     `dot_phase`, état refresh DRAM, `odd_frame`, `vblank`, géométrie de trame
     (lignes totales/visibles/début VBlank), timing d'accès CPU
     (`cycle_cost`, `access_advanced`, `cpu_speed`, `cpu_i_flag`), `cpu_pbr`,
     `record_hashes` et `frame_hashes` (longueur + valeurs `u64`).

Un snapshot typique pèse environ **3,2 Mo** (dont ~2,8 Mio pour les deux
framebuffers dimensionnés au widescreen maximal), plus les échantillons audio
en attente et l'éventuel historique `frame_hashes`.

## Validation et chargement transactionnel

`load_state` refuse explicitement, avec un message en français :

- magie incorrecte, version inconnue, en-tête tronqué ;
- taille de payload incohérente (troncature ou octets excédentaires) ;
- checksum FNV-1a 64 invalide ;
- région machine, région PPU ou région bus différente de la machine cible ;
- cartouche différente (empreinte ROM, taille, mapping, en-tête, checksum,
  version ou région) ;
- taille de SRAM différente de celle de la cartouche ;
- booléen hors `{0, 1}`, discriminant d'énumération inconnu (`HaltState`,
  `IplMonState`, `InputDevice`, `WidescreenConfig`, etc.) ;
- bornes incohérentes (géométrie de trame, dimensions PPU, `frame_margin`,
  longueur de `line_drawn`, ports APU, longueurs de vecteurs) ;
- payload tronqué ou avec octets résiduels.

Tout le payload est décodé et validé dans des objets temporaires (`Cpu`,
`BusState`, nouveau `Ppu`/`Apu`) avant de modifier la machine. En cas
d'erreur, l'état courant reste strictement intact (chargement transactionnel).
La cartouche (`Bus::cart`) et le backend recompilé (`Snes::recompiled`) ne
sont jamais remplacés.

## Ce qui n'est pas sérialisé

- **ROM** : seule l'identité de la cartouche est stockée. Le snapshot n'est
  valable que pour la même cartouche (mêmes octets ROM et métadonnées) ; une
  ROM modifiée ou une autre cartouche est refusée au chargement.
- **Backend recompilé** (`Snes::recompiled`) : il reste attaché après
  `load_state` et continue de s'exécuter sur l'état CPU/bus restauré. Le code
  recompilé n'est pas dans le snapshot ; le repli interpréteur donne les mêmes
  frames et le même audio pour un état restauré (vérifié par test).
- **Trace CPU** (`Cpu::trace`) : outil de debug, remis à `None` au chargement.
- **Configuration externe** : résolution de fenêtre, audio de sortie, mappings
  de touches, chemins de ROM/BIOS etc. ne font pas partie du cœur.

## Limites et points ouverts

- Pas de compression ni de déduplication : chaque slot occupe ~3,2 Mo.
- Compatibilité stricte par version : toute modification du layout doit
  incrémenter `STATE_VERSION` ; aucun migrateur de versions n'existe.
- Aucun câblage CLI/frontend dans cette tranche : sauvegarde/chargement de
  slots, raccourcis, UI, rewind et avance frame par frame restent à intégrer
  côté session dev au-dessus de `Snes::save_state`/`Snes::load_state`.
- La SRAM reste également gérée séparément par l'API existante
  (`load_sram`/`sram`/`take_sram_dirty`) ; le snapshot en contient une copie
  complète et restaure le drapeau `sram_dirty`.
- Les échantillons audio déjà produits mais non vidés (`Dsp::audio`) sont
  restaurés tels quels : un consommateur qui vide le tampon après chargement
  recevra donc le report exact de l'état sauvegardé.

## Tests

Les tests unitaires de `crates/sfcrecomp-core/src/state.rs` couvrent :

- rejet des en-têtes invalides (magie, version, taille, checksum, troncature,
  octet excédentaire) ;
- erreurs sémantiques avec checksum recalculé valide et vérification que
  l'état courant reste inchangé ;
- rejet d'une autre cartouche ou d'une autre région sans mutation ;
- scène synthétique riche (CPU en boucle + NMI, PPU BG/OBJ/color math,
  HDMA par ligne, APU/SPC700 avec S-DSP voix BRR + bruit + écho + timers,
  SRAM, entrées joypad variables) : sauvegarde frame N → M frames →
  restauration → rejeu M frames ⇒ hashes de frame, flux audio et snapshot
  final strictement identiques ; `save → load → save` canonique ;
- rejeu depuis un point **en pleine ligne visible** (pipeline PPU/HDMA et
  curseurs S-DSP en cours) ⇒ mêmes hashes, même audio, même état final ;
- backend recompilé factice toujours attaché et appelé après `load_state`,
  avec hashes/audio identiques à l'interpréteur seul ;
- aller-retour des états `WAI` (halt) et des périphériques souris/Super Scope.

Voir `docs/TESTING.md` pour les gates générales du dépôt.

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
au cœur. Elle est intégrée au CLI (`--save-state`/`--load-state`) et au
frontend (slots, rewind, pause/avance frame — voir « Intégration CLI et
frontend »).

## Format binaire

### En-tête (22 octets)

| Offset | Taille | Contenu |
|---|---|---|
| 0 | 8 | Magie ASCII `SFCSTATE` |
| 8 | 2 | Version du format (`u16` LE), actuellement `STATE_VERSION = 6` |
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
     (`u64`), mapping (`u8` : 0 LoROM, 1 HiROM, 2 ExLoROM, 3 ExHiROM,
     4 LoROM Satellaview, 5 SA-1), offset
     d'en-tête (`u32`), checksum (`u16`), version (`u8`), région cartouche
     (`u8`). La ROM elle-même n'est **pas** recopiée dans le snapshot.
   - **Coprocesseur (v2, v4, v5, v6)** : discriminant `Coprocessor` (`u8` : `0` aucun,
     `1` à `4` pour DSP-1 à DSP-4, `5` pour SA-1), comparé à `cart.coprocessor` au chargement ;
     s'il y en a un, moteur (`u8`, v4 : `0` absent, `1` HLE, `2` µPD77C25,
     `3` SA-1).
     Moteur µPD77C25 : RAM, pile, registres et cycles. Moteur HLE
     (`Dsp1`, v5) : phase, commande, registre de données, entrées, sorties et
     position, matrices et caméra ; la cohérence du transfert est validée.
     Moteur SA-1 (v6) : second 65816, horloges, registres et I-RAM ; la BW-RAM est
     la SRAM de la cartouche.
   - **SRAM** : longueur (`u32`) + octets. La longueur doit correspondre à
     `cart.sram_size()`.
   - **Open bus PPU (v3)** : latches internes PPU1/PPU2, sérialisés avec la
     section PPU (voir `docs/QUIRKS.md`).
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

- magie incorrecte, version inconnue (v1 et v2 sont refusées ; v3
  reste lisible, sauf pour une cartouche à coprocesseur), en-tête tronqué ;
- taille de payload incohérente (troncature ou octets excédentaires) ;
- checksum FNV-1a 64 invalide ;
- région machine, région PPU ou région bus différente de la machine cible ;
- cartouche différente (empreinte ROM, taille, mapping, en-tête, checksum,
  version ou région) ou **coprocesseur différent** (état DSP-1 chargé sur une
  cartouche sans DSP, ou inversement) ;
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

## Intégration CLI et frontend

### CLI headless et fenêtré

```sh
# Sauvegarde après 120 frames
sfcrecomp run --headless --frames 120 --save-state avant_boss.state rom.sfc

# Reprise : exécute 60 frames depuis l'état sauvegardé
sfcrecomp run --headless --frames 60 --load-state avant_boss.state --hash-frames rom.sfc
```

- `--load-state FILE` charge le snapshot après `reset()` (et court-circuite le
  chargement du `.srm` : la copie SRAM du snapshot fait foi). Dans le mode
  headless, `--frames N` compte les frames **exécutées depuis l'état chargé**
  (`bus.frames` restauré + N) et `--hash-frames` repart d'une liste vide pour
  n'émettre que les hashes du run courant.
- `--save-state FILE` écrit un snapshot à la fin de l'exécution (les dossiers
  parents sont créés ; le CLI headless crée le fichier de façon atomique côté
  GUI pour les slots).
- Lors d'une reprise avec `--bso`/`--widescreen` (CLI headless et
  `Frontend::run_with_state`), la configuration widescreen courante est
  réappliquée après `load_state` : le snapshot restaure l'état PPU mais ne
  fige pas le mode 4:3/16:9 ni la largeur du `.bso` (test CLI
  `run_options_cli::load_state_reapplies_widescreen_and_bso`). Dans le
  frontend, le chargement `F9` et le rembobinage `F4` conservent également la
  configuration widescreen/sprites de la session courante.
- En mode fenêtré, `--load-state` est chargé après le reset par
  `Frontend::run_with_state` et `--save-state` est écrit à la sortie.
- Un fichier corrompu, tronqué, d'une autre ROM ou d'une autre région est
  refusé avec `sfcrecomp: chargement état …` et un code de sortie non nul,
  sans exécuter de frame.

### Frontend : slots, rewind, pause et avance frame

- **Slots** : touches `1` à `5` pour choisir le slot courant (affiché par un
  toast), `F5` pour sauvegarder, `F9` pour charger. Fichiers :
  `<config>/states/<stem_rom>-<hash>/slot1.state` … `slot5.state` (dossier
  config utilisateur, à côté de `settings.conf`). Écriture atomique
  (`.slotN.tmp` + rename), erreurs affichées en toast sans quitter le jeu.
- **Rewind** : maintenir `F4` rembobine dans un tampon circulaire de
  snapshots : un toutes les 12 frames, sur 10 s par défaut (aucun, 10 ou 30 s
  dans les réglages ; `SFCRECOMP_REWIND_SLOTS` et `SFCRECOMP_REWIND_INTERVAL`
  gardent la priorité, `SFCRECOMP_REWIND_SLOTS=0` désactive). Seul le dernier
  snapshot est gardé entier (~3,3 Mo), les autres sous forme de différences :
  ~2 Mo pour 30 s sur six jeux essayés, plafonnés à 192 Mo. Chaque
  pas restaure un snapshot et vide la file audio du frontend pour éviter un
  mélange avec l'audio d'avant le rembobinage. Le tampon est vidé au
  chargement d'un slot.
- **Pause / avance frame** : `F8` met en pause/reprend ; `F7` met en pause et
  avance d'exactement une frame (pression suivante = frame suivante). Une
  pastille `PAUSE — F7 : frame suivante, F8 : reprendre` est affichée en haut
  de l'image. `Échap` quitte toujours.
- Les raccourcis sont rappelés dans l'overlay `F1`, onglet `Raccourcis`.
- Le snapshot contient l'état du cœur mais pas la configuration frontend
  (filtre, aspect, audio) : celle-ci reste pilotée par `settings.conf`.

## Limites et points ouverts

- Pas de compression ni de déduplication : chaque slot occupe ~3,2 Mo.
  Toute modification du layout doit incrémenter `STATE_VERSION`. Sans
  coprocesseur, les v3 à v5 sont relues, leur payload étant identique ; la v4
  l'est aussi avec un firmware DSP, et la v5 avec tout DSP. Il n'existe pas de migrateur général.
- Un vrai backend recompilé (`run --recompiled`) produit en fin de frame un
  état octet pour octet identique à l'interpréteur, vérifié en CI par
  `recompiled_inputs_match_interpreter_at_frame_boundaries` (`--save-state`).
  La reprise (`--load-state`) avec un vrai backend n'est pas encore testée en
  CI (backend factice dans `state::tests`).
- La SRAM reste également gérée séparément par l'API existante
  (`load_sram`/`sram`/`take_sram_dirty`) ; le snapshot en contient une copie
  complète et restaure le drapeau `sram_dirty`.
- Les échantillons audio déjà produits mais non vidés (`Dsp::audio`) sont
  restaurés tels quels : un consommateur qui vide le tampon après chargement
  recevra donc le report exact de l'état sauvegardé ; le frontend vide en
  plus sa propre file SDL (`audio_pending`) au chargement/rembobinage.

## Tests

Les tests unitaires de `crates/sfcrecomp-core/src/state.rs` couvrent :

- rejet des en-têtes invalides (magie, version — v1/v2 refusées —, taille,
  checksum, troncature, octet excédentaire) ;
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
- aller-retour des états `WAI` (halt) et des périphériques souris/Super Scope ;
- **v4 / µPD77C25** : `state_roundtrips_nec_dsp_and_refuses_engine_mismatch`
  (reprise au milieu d'une transaction, refus si le firmware manque) ;
- **v6 / SA-1** : `sa1::tests::save_state_resumes_identically` et
  `sa1::tests::invalid_state_is_rejected` ;
- **v5 / DSP-1 HLE** :
  `state_reads_v3_rejects_v2_and_roundtrips_dsp1_protocol`
  (lecture v3 à v5 sans coprocesseur, refus v1/v2, round-trip `save → load → save` canonique au milieu
  d'une collecte DSP-1, sorties identiques après reprise, refus d'un état
  DSP-1 sur cartouche sans coprocesseur sans mutation) ;
- **v3 / open bus PPU** :
  `state_roundtrip_preserves_ppu_open_bus_latches_and_cgram_flipflop`.

Voir `docs/TESTING.md` pour les gates générales du dépôt.

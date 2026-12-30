# ADR 0003 — État de la machine et save states

- **Statut** : accepté (M0, 2026-12-30)
- **Portée** : `sfcrecomp-core`, save states, rewind, tests

## Contexte

Save states, rewind, rejeu déterministe et tests différentiels exigent de
pouvoir capturer et restaurer l'intégralité de l'état matériel. Si l'état est
dispersé dans des globales du C généré, des threads ou des buffers du frontend,
la fonctionnalité devient impossible ou fragile.

## Décision

1. **Un seul propriétaire : le struct `Snes`.**
   - `Snes` contient : cartouche (ROM + métadonnées), WRAM, registres I/O,
     `CpuState` (`#[repr(C)]`, partagé avec le C généré), état PPU complet,
     état APU complet (SPC700, ARAM, DSP), timers, contrôleurs, compteurs de
     cycles et file d'événements.
   - Aucun état mutable dans des `static`/globals du C généré ni dans le
     frontend. Les buffers de présentation (texture SDL, ring buffer audio)
     sont hors état et ne sont pas sérialisés.
2. **Sérialisation : `serde` + `postcard`.**
   - Format binaire compact, déterministe, sans allocation superflue ; adapté
     aux snapshots fréquents (rewind).
   - Interdit dans l'état sérialisé : `HashMap`/`HashSet` (ordre non
     déterministe), pointeurs, `usize` comme type de données sérialisé
     (utiliser `u32`/`u64`), flottants (sauf si un composant matériel en
     introduit un, ce qui n'est pas prévu).
   - Les tableaux de taille fixe (`[u8; N]`) et `Vec` à contenu déterministe
     sont autorisés.
3. **Enveloppe versionnée** (fichier de save state) :
   - magic `b"SFCS"` (4 octets), `format_version: u32`, `core_version: u32`
     (version de `sfcrecomp`), `rom_sha256: [u8; 32]`, `region: u8`,
     puis payload `postcard` de `SnesState`.
   - Au chargement : refus explicite (erreur, pas de chargement silencieux) si
     magic, version ou hash ROM diffèrent. Un save state n'est pas compatible
     entre versions du cœur tant que `format_version` n'est pas stable.
4. **SRAM persistante séparée.** La sauvegarde batterie (`.srm`) est écrite
   dans un fichier à côté de la ROM ou dans le dossier de sauvegarde ; elle ne
   fait pas partie des save states (mais la SRAM courante fait partie de
   `SnesState`, car un save state doit restaurer son contenu).
5. **Rewind (M5)** : snapshots périodiques de `SnesState` en RAM (intervalle et
   profondeur configurables), pas de journal d'événements.

## Conséquences

- Les tests peuvent faire des snapshots à tout moment et comparer des états.
- Ajouter un champ à l'état impose d'incrémenter `format_version` (politique à
  tenir dans le code : `const SAVE_FORMAT_VERSION`).
- Les performances de sérialisation seront mesurées en M5 ; `postcard` devrait
  suffire pour des snapshots de quelques centaines de Ko.

## Alternatives écartées

- **Sérialisation manuelle par composant** : plus de contrôle mais coût de
  maintenance élevé. `serde` + `postcard` choisi pour M1–M4 ; réévaluable.
- **Snapshot par fork/mémoire virtuelle** : non portable (Windows) et contraire
  au déterminisme. Écarté.

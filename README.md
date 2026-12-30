# sfcrecomp

Recompilateur expérimental SNES (65816 → C11 portable) avec cœur matériel en Rust
(PPU, bus, APU) et frontend SDL3. Cible : Linux et Windows.

## Principes

- **Exactitude d'abord, performance ensuite** : chaque étape est validée face à un
  émulateur de référence (Mesen2).
- **Interpréteur d'abord** : l'interpréteur 65816/SPC700 sert d'oracle, de filet de
  sécurité pour la recompilation (code en RAM, sauts indirects) et de chemin de repli.
- **Une seule source de vérité pour l'état** : CPU, PPU, APU et mémoires vivent dans
  des structs sérialisables (save states, déterminisme, tests).
- **Frontière C/Rust aux accès bus** : le C généré ne contient que le CPU et appelle
  le runtime Rust via une API C stable ; aucun appel FFI par dot.
- **Aucune ROM ni code généré dans le dépôt** : la CI n'utilise que des ROMs
  homebrew/tests libres.

## Statut

**M0 et M1 terminés (2026-12-30)** — jalon actif : **M2** (PPU Rust, synchro
dot-level, frontend SDL3). Voir [docs/ROADMAP.md](docs/ROADMAP.md).

## Structure

```
crates/sfcrecomp-core/   Cœur matériel Rust (cartouche, bus, 65816, PPU, APU)
crates/sfcrecomp-cli/    Binaire `sfcrecomp` (clap) : run / recompile / test
docs/ROADMAP.md          Jalons M0–M6, critères de sortie, risques
docs/TESTING.md          Stratégie de tests, ROMs libres, harnais Mesen2
docs/adr/                Décisions d'architecture (ADR 0001–0005)
scripts/fetch-test-roms.sh   Télécharge les ROMs de test libres (tests/roms/, ignoré)
tools/run-mesen-harness.sh   Harnais de hashes de frames via Mesen2 headless
```

## Démarrage

```sh
cargo test --workspace          # tests unitaires (aucune ROM requise)

# Interpréteur 65816 validé sur SingleStepTests (512 fichiers, ~2,6 Go)
./scripts/fetch-test-roms.sh --cpu-tests=full
SFCRECOMP_RUN_CPU_TESTS=1 cargo test -p sfcrecomp-core --release \
  --test single_step_65816 -- --nocapture

# ROMs de test libres (snes-test-roms) + harnais Mesen2
./scripts/fetch-test-roms.sh
./tools/run-mesen-harness.sh tests/roms/snes-test-roms/inidisp_brightness_delay.sfc 10

# Exécution headless (M1)
cargo run --release -p sfcrecomp-cli -- run --headless --frames 60 rom.sfc
```

Le harnais Mesen2 exige MesenCE 2.2.1 (binaire local `~/Applications/Mesen2/Mesen`,
surchargeable par `MESEN_BIN`) et un fichier `~/.config/MesenCE/settings.json`
existant — détails dans [docs/TESTING.md](docs/TESTING.md).

## Documentation

- [Roadmap](docs/ROADMAP.md)
- [Tests et validation](docs/TESTING.md)
- ADR : [frontière Rust/C](docs/adr/0001-frontiere-rust-c-et-abi.md),
  [temps et synchro](docs/adr/0002-modele-temporel-et-synchronisation.md),
  [état et save states](docs/adr/0003-etat-et-save-states.md),
  [génération de C](docs/adr/0004-generation-de-c.md),
  [licence et zéro ROM](docs/adr/0005-licence-et-regle-zero-rom.md)

## Licence

MIT — voir [LICENSE](LICENSE).

# sfcrecomp

Recompilateur expérimental SNES (65816 → C11 portable) avec cœur matériel en Rust
(PPU, bus, APU) et frontend SDL3. Cible : Linux et Windows.

## Principes

- **Exactitude d'abord, performance ensuite** : chaque étape est validée face à un
  émulateur de référence (ares / Mesen2).
- **Interpréteur d'abord** : l'interpréteur 65816/SPC700 sert d'oracle, de filet de
  sécurité pour la recompilation (code en RAM, sauts indirects) et de chemin de repli.
- **Une seule source de vérité pour l'état** : CPU, PPU, APU et mémoires vivent dans
  des structs sérialisables (save states, déterminisme, tests).
- **Frontière C/Rust aux accès bus** : le C généré ne contient que le CPU et appelle
  le runtime Rust via une API C stable ; aucun appel FFI par dot.
- **Aucune ROM ni code généré dans le dépôt** : la CI n'utilise que des ROMs
  homebrew/tests libres.

## Statut

Le projet est en phase de conception — voir [docs/ROADMAP.md](docs/ROADMAP.md).

## Licence

À définir (choix de l'auteur).

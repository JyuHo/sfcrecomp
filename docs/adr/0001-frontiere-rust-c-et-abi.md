# ADR 0001 — Frontière Rust / C et ABI

- **Statut** : accepté (M0, 2026-12-30)
- **Portée** : architecture du runtime, du C généré et du frontend

## Contexte

`sfcrecomp` mélange trois mondes : un cœur matériel en Rust (bus, PPU, APU,
timers, état), du code 65816 recompilé en C11 (jalon M4) et un frontend SDL3.
Il faut définir précisément qui possède quoi et où se trouve la frontière, sous
peine de bugs d'ABI, de doubles sources de vérité ou d'appels FFI trop fréquents.

## Décision

1. **Le binaire final est un exécutable Rust.** Le frontend SDL3, le bus, la
   mémoire, la cartouche, la synchro, le PPU, l'APU et les timers vivent dans
   `sfcrecomp-core` (Rust).
2. **Le C généré ne contient que le code 65816 traduit** (fonctions de blocs et
   table de dispatch). Il est compilé en objets/archive statique par le crate
   `cc` (GCC, Clang, MSVC) et lié dans le binaire Rust. Le C généré n'inclut
   jamais SDL et ne contient aucune logique PPU/APU/mémoire.
3. **Une seule source de vérité** : la structure `Snes` en Rust possède tout
   l'état matériel. Les registres du CPU sont un struct `#[repr(C)]` (`CpuState`)
   intégré à `Snes` et passé explicitement aux fonctions C générées ; aucun
   global mutable dans le C généré.
4. **La frontière est aux accès bus et aux points de synchro**, jamais par dot
   ni par instruction pour le PPU/APU : le C appelle des fonctions runtime
   (`sfc_bus_read8`, `sfc_bus_write8`, `sfc_sync`, `sfc_take_interrupt`, …).
   Le PPU et l'APU sont avancés par le runtime Rust.
5. **ABI C stable et explicite** :
   - fonctions exportées par Rust en `extern "C"` avec types à taille fixe
     (`uint8_t`, `uint16_t`, `uint32_t`, `uint64_t`), aucune structure Rust non
     `#[repr(C)]` exposée ;
   - en-tête C généré avec `cbindgen` (jalon M4), versionné avec le protocole
     (`SFC_RUNTIME_ABI_VERSION`) et vérifié à la compilation ;
   - **aucun dépliage de panique à travers la frontière** : `panic = "abort"`
     en profil release ; les points d'entrée `extern "C"` ne paniquent pas
     (erreurs converties en codes de retour) ;
   - `catch_unwind` interdit en release (`panic = "abort"`), pas de
     `longjmp`/exceptions C++ à travers la frontière.
6. **SDL3** est utilisé via un crate Rust (`sdl3-sys`/`sdl3`, à évaluer en M0/M2),
   avec `libSDL3` fournie par le système sous Linux et liée/empaquetée sous
   Windows. La version minimale cible est SDL 3.2 ; le build local dispose de
   3.4.22.

## Conséquences

- Un seul gestionnaire d'événements et une seule boucle principale (Rust).
- Le debug et les save states n'ont qu'un seul propriétaire : le struct `Snes`.
- Le C généré reste simple à compiler, tester et lire ; il est portable
  GCC/Clang/MSVC sans dépendance externe.
- Coût d'un appel C→Rust aux accès bus : acceptable, et optimisable plus tard
  (inlining LTO, fonctions de lecture/écriture spécialisées par zone, budget
  par bloc) sans changer la frontière.

## Alternatives écartées

- **Cœur C + main C + staticlib Rust** : duplique la boucle et le build, et
  éloigne SDL3 du cœur. Écarté.
- **PPU en C aussi** : contraire à l'objectif (PPU en Rust) et ferait perdre la
  propriété unique de l'état.
- **Appel Rust par dot/instruction** : trop coûteux et fragile. Écarté.

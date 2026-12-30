# ADR 0004 — Génération de code C

- **Statut** : accepté (M0, 2026-12-30)
- **Portée** : crate `sfcrecomp-recomp` (M4) et runtime C généré

## Contexte

Le recompilateur doit produire du C lisible, rapide, portable Linux/Windows
(GCC, Clang, MSVC) et **sémantiquement sûr** : le code généré émule un CPU
dont le comportement dépend de débordements, de troncatures et de masques
explicites, précisément ce que les optimiseurs C exploitent pour « casser » les
émulateurs écrits naïvement.

Contraintes propres au 65816 : largeur d'instruction variable selon M/X, sauts
indirects, `RTS`/`RTL`, code copié en WRAM, code auto-modifiant, données mêlées
au code.

## Décision

1. **Cible : C11 strict, portable, sans extension GNU obligatoire.**
   - Interdit dans le code généré : `computed goto` (`&&label`), `__attribute__`,
     `__builtin_*`, VLA, `longjmp`. MSVC doit compiler le même code.
   - Dispatch : appels directs entre blocs connus + `switch` sur le PC pour les
     points d'entrée dynamiques ; tout PC inconnu passe par le relais
     interpréteur Rust.
2. **Recompilation hybride, assumée.**
   - Analyse statique (M4) : graphe de flot par banque, propagation des modes
     M/X, cibles directes `JSR`/`JMP`/`JML`, retours `RTS`/`RTL` simulés, tables
     de saut reconnues.
   - Les blocs découverts deviennent des fonctions C ; **tout le reste** (code
     en WRAM, auto-modifiant, cible indirecte non résolue) s'exécute dans
     l'interpréteur jusqu'à retomber sur une entrée recompilée. Ce n'est pas un
     échec, c'est le fonctionnement nominal.
3. **Structure du code généré.**
   - Un fichier `.c` + `.h` par banque (unités de traduction raisonnables),
     plus un `manifest.json` (banque, adresse 65816 → nom de fonction, cycles
     statiques, correspondance ligne C ↔ adresse ROM).
   - Les commentaires indiquent l'adresse ROM de chaque instruction traduite.
   - Chaque fonction de bloc reçoit `CpuState *` et un pointeur de contexte
     runtime opaque ; elle retourne une raison de sortie (tomber dans le bloc
     suivant, saut vers une cible, `RTS`, `BRK`, interruption, PC inconnu).
4. **Règles anti-UB obligatoires** (vérifiées par revue et par UBSan en CI) :
   - entiers non signés à taille fixe (`uint8_t`, `uint16_t`, `uint32_t`,
     `uint64_t`) pour toute l'arithmétique émulée ; jamais de débordement
     signé ;
   - troncatures et extensions explicites par masques et casts ;
   - décalages toujours < largeur du type, jamais de décalage négatif ;
   - pas de cast de pointeur non aligné : lecture/écriture multi-octets par
     composition d'octets ou `memcpy` ;
   - pas de violation du strict aliasing (pas de `uint8_t *` vers `uint16_t *`) ;
   - aucune lecture de mémoire non initialisée ;
   - pas de `volatile` pour la synchro : tout passe par les appels runtime.
5. **Compilation** :
   - compilation par `cc` depuis `build.rs` (ou crate dédiée) avec
     `-std=c11 -Wall -Wextra` (GCC/Clang) et `/std:c11 /W4` (MSVC) ;
   - en CI : UBSan (`-fsanitize=undefined -fno-sanitize-recover=all`) sur le
     corpus de tests libres ;
   - pas de dépendance entre l'ordre de compilation des unités et la sémantique.

## Conséquences

- Le même C doit passer GCC, Clang et MSVC : la CI Windows (MSVC) est
  obligatoire dès M4, et un test de compilation croisée est ajouté au dépôt.
- Léger surcoût mémoire/compile : découpage par banque et fonctions de blocs
  plutôt que fonctions géantes.
- Le manifeste sert aussi au debug (M5) : symboles, breakpoints, mapping
  ROM → code C.

## Alternatives écartées

- **Threaded code avec `computed goto`** : rapide sous GCC/Clang mais
  incompatible MSVC et contraire à la portabilité. Écarté.
- **JIT en mémoire** : contredit l'objectif « génère du C » et complique
  Windows (W^X). Écarté.
- **Recompilation 100 % statique sans interpréteur** : impossible sur 65816
  en général. Écarté.

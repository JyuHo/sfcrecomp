# ADR 0005 — Licence MIT et règle « zéro ROM dans le dépôt »

- **Statut** : accepté (M0, 2026-12-30)
- **Portée** : tout le dépôt et la CI

## Contexte

Le projet manipule des ROMs SNES (dont des jeux commerciaux et des traductions
non officielles) et produit du code C dérivé de ces ROMs. La légalité et la
reproductibilité de la CI imposent des règles claires.

## Décision

1. **Licence du code : MIT** (voir `LICENSE`), Copyright 2026 JyuHo.
2. **Le dépôt ne contient jamais** :
   - de ROM SNES commerciale, traduite, pirate ou prototype, sous quelque
     forme que ce soit (pas même encodée ou en fixture) ;
   - de code C généré à partir d'une ROM commerciale ;
   - de firmware de coprocesseur (DSP-1, SuperFX, etc.) ;
   - d'image de BIOS.
3. **ROMs de test libres uniquement en CI** : scripts téléchargeant des ROMs
   homebrew/tests sous licence libre (voir `docs/TESTING.md`), avec URL et
   SHA-256 épinglées, stockées dans `tests/roms/` (ignoré par git).
4. **ROMs locales** : les ROMs de l'utilisateur (ex. `/home/gamer/ROMs/snes/`)
   restent sur sa machine, dans un dossier ignoré par git ; les tests qui en
   dépendent sont ignorés en CI et lisent un chemin configurable
   (`SFCRECOMP_ROM_DIR`).
5. **Outils externes** : Mesen2 (GPLv3) est utilisé comme oracle de référence
   sous forme de binaire externe installé localement ; il n'est ni lié, ni
   distribué, ni copié dans le dépôt. Aucun code GPL n'est inclus dans
   sfcrecomp (licence MIT).
6. **Sorties générées** : le projet C produit par `sfcrecomp recompile` va dans
   un répertoire de sortie ignoré (`build/`, `out/`, `generated/`).

## Conséquences

- La CI est reproductible et publiable sans risque juridique.
- Chaque contributeur qui veut tester sur des jeux commerciaux fournit ses
  propres ROMs localement.
- Toute PR contenant une ROM ou un dump est refusée.

## Alternatives écartées

- **Licence MIT OR Apache-2.0** : inutilement plus lourde pour un projet solo ;
  MIT seul suffit (choix de l'auteur).
- **Fixtures ROM commitées** : risque légal même pour des homebrews si la
  licence n'est pas explicite ; le téléchargement épinglé par SHA-256 est plus
  propre.

# Performance et banc d'essai headless (`sfcrecomp bench`)

*Outil de mesure livré le 2027-01-01 (chantier performance M5-D).*

Le banc d'essai exécute une ROM en mode headless (sans vidéo, audio ni
attente temps réel) et mesure le débit réel de l'émulation/interprétation ou
du backend recompilé. Il ne modifie pas la ROM, n'écrit ni SRAM ni save state
et n'émet pas de hashes : c'est un outil de **mesure**, pas une gate de
correction (utiliser `run --headless --hash-frames` et les tests pour cela).

## Utilisation

```sh
# Interpréteur (300 frames mesurées, 30 de chauffe par défaut)
sfcrecomp bench rom.sfc

# Backend recompilé (projet produit par sfcrecomp recompile)
sfcrecomp bench --recompiled /chemin/projet_c11 --frames 600 --warmup 60 rom.sfc

# Profil widescreen 16:9 + BSO explicite
sfcrecomp bench --widescreen --bso rom.bso --frames 300 rom.sfc

# Sortie JSON sur une seule ligne (scripts, comparaisons)
sfcrecomp bench --frames 300 --json rom.sfc
```

Options :

| Option | Défaut | Rôle |
|---|---|---|
| `--frames N` | 300 | frames mesurées (`N >= 1`) |
| `--warmup M` | 30 | frames de chauffe non mesurées |
| `--recompiled DIR` | — | attache le projet C11 (`attach_recompiled`) ; sinon interpréteur |
| `--widescreen` | non | active l'extension horizontale 16:9 du PPU |
| `--bso FILE` | découverte | fichier `.bso` de réglages widescreen |
| `--patch FILE` / `--no-patch` | découverte | patch IPS/BPS appliqué en mémoire |
| `--json` | non | sortie JSON Lines (une ligne) |

## Métriques

- **Temps total** : durée murale des `N` frames mesurées (chauffe exclue).
- **Débit (fps)** : `N / temps_total`.
- **Ratio temps réel** : `fps × période_de_trame_région` (NTSC :
  `357 366 / 21 477 270 s`, PAL : `425 566 / 21 281 370 s`). `1.00×` = vitesse
  console d'origine ; `> 1×` = émulation plus rapide que le temps réel.
- **Par frame** : moyenne (`temps_total / N`), médiane `p50`, `p95`, minimum et
  maximum, mesurés entre deux frontières de trame (VBlank).
- **JSON** : champs `rom`, `backend` (`interpreter`/`recompiled`),
  `widescreen`, `region` (`ntsc`/`pal`), `frames`, `warmup`, `elapsed_s`,
  `fps`, `realtime_ratio`, `ms_per_frame`, `ms_p50`, `ms_p95`, `ms_min`,
  `ms_max`.

La chauffe absorbe l'initialisation CPU/PPU/APU, le chargement du projet
recompilé et les premiers accès mémoire ; elle ne masque pas un ralentissement
structurel (mesurer assez de frames, ex. ≥ 300).

## Méthodologie de comparaison

1. Mesurer sur la même machine, sans charge parallèle, avec le même binaire
   release (`cargo build --release -p sfcrecomp-cli --locked`).
2. Faire au moins 3 passages et retenir la médiane des `fps` / `ms_per_frame`
   (les mesures murales varient selon l'ordonnanceur et le CPU).
3. Comparer interpréteur et recompilé avec les mêmes options (`--widescreen`,
   `--bso`, patch) et le même nombre de frames ; le gain dépend du jeu et de
   la part de repli interpréteur (WRAM/sauts indirects).
4. Pour le rendu 16:9, comparer `--widescreen` à l'identique sans widescreen
   sur la même scène ; le test cœur `widescreen_perf_budget_synthetic` fournit
   en plus un garde-fou CI indicatif (large 48 ≈ 1,4×, large 128 ≈ 1,9× le
   rendu natif en debug).
5. La compilation C (temps et options) se règle via `SFCRECOMP_CC` et
   `SFCRECOMP_JOBS` (max 4 par défaut) ; le banc ne mesure que l'exécution.

Aucun résultat de ROM commerciale ni hash n'est versionné dans le dépôt : les
mesures locales restent hors dépôt (`/tmp`, `~/Projets/sfcrecomp-local/`).

## Limites actuelles

- Mesure murale non déterministe (pas un test de régression strict) ; en CI,
  seuls les champs de sortie et les erreurs d'arguments sont testés
  (`crates/sfcrecomp-cli/tests/bench_cli.rs`).
- Pas encore de profilage par fonction (flamegraph/perf), ni de compteurs
  internes par étage (CPU/PPU/APU/DMA) exposés dans `bench`.
- Le regroupement de blocs C et les options d'optimisation avancées restent
  des pistes d'optimisation ; `bench` fournit la mesure avant/après.
- La GUI affiche son propre compteur IPS (`F2`), distinct du banc headless.

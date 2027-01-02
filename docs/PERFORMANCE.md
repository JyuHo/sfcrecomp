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

## Chemins rapides (2027-01-02)

Le profilage plaçait environ 65 % du temps dans le PPU, et très peu dans le
CPU : recompiler le 65816 ne pouvait donc presque rien gagner seul. Trois
mécanismes évitent désormais le travail dot par dot, sans changer la sortie :

- **PPU en retard contrôlé** (`Bus::sync_ppu`, `Ppu::render_span`) : le PPU ne
  rattrape l'horloge qu'avant un accès à ses registres, en fin de ligne ou pour
  une save state. Entre deux accès ses registres sont constants, et la portion
  de ligne se dessine d'un bloc. `render_pixel` reste la référence, et sert
  encore pour la double largeur (modes 5/6, pseudo hi-res) et les politiques
  16:9 `Crop`, `CropAuto` et `Disable`. Un fournisseur de tuiles monde impose
  le rendu dot par dot.
- **Horloge par blocs** (`Bus::advance_quiet`) : sans événement proche (refresh
  DRAM, HDMA, IRQ, fin de ligne), un accès CPU avance l'horloge en une fois.
- **Réveil de l'APU** (`Bus::run_apu`) : l'APU n'est consulté que lorsque sa
  prochaine instruction est due, ou après une écriture du CPU dans ses ports.

S'y ajoutent le LTO complet et une seule unité de génération de code en
release. Mesuré sur quatre jeux (médiane de trois passages) : ×2,0 à ×2,5 pour
l'interpréteur, ×2,0 à ×2,7 pour le recompilé, qui garde 1 à 16 % d'avance.

Deux tests aléatoires comparent ces chemins à leur version lente :
`rendu_par_portions_identique_au_rendu_par_dot` et
`avance_par_bloc_identique_au_pas_a_pas`. Toute optimisation doit aussi être
comparée au binaire précédent sur des ROMs locales (hash de chaque image, WAV,
save state finale), avec `SFCRECOMP_NO_SRAM=1` : sinon le `.srm` écrit par une
exécution modifie la suivante et crée de faux écarts.

## Limites actuelles

- Mesure murale non déterministe (pas un test de régression strict) ; en CI,
  seuls les champs de sortie et les erreurs d'arguments sont testés
  (`crates/sfcrecomp-cli/tests/bench_cli.rs`).
- Pas encore de profilage par fonction (flamegraph/perf), ni de compteurs
  internes par étage (CPU/PPU/APU/DMA) exposés dans `bench`.
- Le regroupement de blocs C et l'accès direct à la ROM et à la WRAM depuis le C
  restent des pistes d'optimisation ; `bench` fournit la mesure avant/après.
- La GUI affiche son propre compteur IPS (`F2`), distinct du banc headless.

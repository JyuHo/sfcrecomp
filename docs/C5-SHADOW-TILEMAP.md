# Plan C5 — shadow tilemap monde (BG streamés)

*Préparation de tranche — 2027-01-01. Aucune modification du PPU ni du cœur
dans cette note ; C4 est clos dans la fenêtre `[48,207]` (voir
[PROFIL-2D-PILOTE.md](PROFIL-2D-PILOTE.md)).*

## Objectif

Étendre la scène 2D *Aladdin* hors de la fenêtre de scroll `[48,207]` sans
rebouclage ni contenu inventé. Aujourd'hui le PPU échantillonne les cartes
64×32 streamées par le jeu et refuse les colonnes hors carte
(`wide_column_in_map`) : hors fenêtre, la marge retombe sur le backdrop. Le
jeu remplit ces cartes en anneau à partir de la carte de blocs
(`$7F:F000`) et des métatiles ; les colonnes encore visibles sont écrasées
quand la caméra avance.

Le prototype C5 doit conserver une **carte monde** (shadow) des couches
streamées, alimentée par les écritures réelles du jeu, et permettre au rendu
wide de lire les colonnes visibles même hors de l'anneau natif. Il reste un
prototype R&D isolé : pas de patch ROM, pas d'engagement de couverture de
tous les niveaux, repli fail-closed sinon.

## Critères de sortie

- **4:3 bit-identique** : marge 0 et fonctionnalité coupée ⇒ mêmes hashes et
  mêmes pixels qu'aujourd'hui, aucune écriture gameplay/WRAM nouvelle.
- **Wide déterministe** : hors `[48,207]` (ex. état frame 2740, `$19E5=378`),
  marges peuplées depuis la shadow tilemap, centre 256×224 inchangé, aucun
  rebouclage de colonne ; deux exécutions identiques (frame + WRAM/VRAM).
- **Fail-closed** : si une tuile monde est absente/invalide, la couche
  affiche le backdrop comme aujourd'hui ; jamais de tuile d'une autre zone.
- **Sauvegardes/rejeu** : la shadow est un cache de présentation dérivable
  de l'état du jeu ; elle est reconstruite au chargement d'état/changement
  de niveau et ne modifie pas les hashes d'état.
- **Budget** : coût par frame borné (pas de recopie complète de la carte à
  chaque frame) ; test headless dédié et mesure de temps.
- **Portes/kill-switch** : fonctionnalité `shadow_tilemap` séparée, porte de
  scène existante (`bg_mode`, `$19E5`), `SFCRECOMP_WS_SHADOW_TILEMAP=0`.

## Modèle de données envisagé

- Clé monde par couche et coordonnée de tuile `(layer, tx, ty)` ; valeur =
  mot de tilemap 16 bits effectivement écrit par le jeu (tuile, palette,
  priorité, flips), plus un bit de validité. Les dimensions maximales du
  niveau (32×3 écrans à 8 px = 1024×96 tuiles ; jusqu'à 13×8 écrans) donnent
  ~200 Ko par couche au pire : allocation bornée hors WRAM (cache C dédié),
  jamais dans les sauvegardes du jeu.
- Deux couches concernées : terrain (BG1) et décor/parallaxe (BG2), avec la
  périodicité propre du backdrop (512 px pour les niveaux à bandes décrites
  dans les notes locales de *Aladdin*).
- Source de vérité : les routines de dessin du jeu (`LayerDrawColumn`,
  `LayerDrawRow`, `LayerQueueColumn`, `EdgeStep*`, `TileChangesApply`,
  remplissages de niveau) — le jeu reste l'oracle pour les métatiles, les
  flips d'écran et les modifications de tuiles. Un vérificateur de parité
  peut comparer la shadow à une reconstruction depuis la carte de blocs
  (`$7F:F000`) et les banques de métatiles.

## Étapes proposées

1. **Capture seule (sans rendu)** : hooks sur les écritures de tuiles
   (`LayersFill`/`LayersSetup`, `LayerDrawColumn`/`LayerDrawRow`,
   `LayerQueueColumn`, `EdgeStep*`, `TileChangesApply`) pour remplir et
   invalider la shadow ; instrument local (hors dépôt) qui vérifie que la
   shadow coïncide avec la carte native dans la fenêtre `[48,207]` et reste
   cohérente hors fenêtre après les déplacements/destructions de tuiles.
   Aucun changement visuel, tests 4:3/natifs inchangés.
2. **Pont de présentation** : deux options à comparer sur un niveau :
   - **A (hooks seuls, sans cœur)** : reprojeter les 64 colonnes visibles
     depuis la shadow dans l'anneau VRAM avant le rendu, en gérant les deux
     écrans 32×32 et le rebouclage 64 tuiles ; mesurer le coût par frame et
     les conflits avec les écritures natives du jeu.
   - **B (extension PPU optionnelle, à cadrer séparément)** : fournir au PPU
     un fournisseur de tuile monde pour les couches streamées, avec repli
     sur l'anneau/backdrop à miss ; `marge=0` garde le chemin natif
     bit-identique. Toute modification `crates/sfcrecomp-core/src/{ppu,
     widescreen}.rs` devra être spécifiée et validée dans une tranche
     dédiée (hors périmètre actuel).
   Retenir A seulement si le coût et la stabilité sont démontrés ; sinon
   spécifier B avec API minimale et tests synthétiques.
3. **Gate et scène élargie** : activer le rendu shadow uniquement quand la
   scène est reconnue (mode/zone/état) et que la tilemap native est dans une
   zone streamée ; kill-switch et fallback backdrop. Rejouer les scènes
   frames 2481..2580 (référence) puis hors fenêtre (ex. 2740, scroll 378),
   et vérifier 0 diff au centre, 0 rebouclage, déterminisme, sauvegarde/
   rechargement.
4. **Nettoyage/documentation** : profil local hors dépôt uniquement (aucune
   ROM/hash/asset commercial versionné), tests et procédure dans
   `docs/PROFIL-2D-PILOTE.md` / la présente note ; ne pas promouvoir C5 en
   couverture générale sans passe multi-niveaux.

## Risques et points à vérifier

- Les écritures de tuiles ne sont pas les seules sources de changement :
  animations de tuiles/CHR, palettes, changements de scène et cartes
  gelées (`kind81`) doivent invalider la shadow correctement.
- L'anneau 64×32 repose sur le bit d'écran et les flips de `LayerSetup` :
  toute reprojection doit reproduire exactement la sémantique VRAM SNES.
- Le cache doit être déterministe et remis à zéro aux chargements/états
  sauvegardés ; ne jamais lire de données hors niveau courant.
- Coût CPU/C par frame à mesurer (headless) avant toute activation par
  défaut ; toute option non prouvée reste coupée.

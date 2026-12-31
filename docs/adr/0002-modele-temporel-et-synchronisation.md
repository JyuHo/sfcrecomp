# ADR 0002 — Modèle temporel et synchronisation

- **Statut** : accepté (M0, 2026-12-30)
- **Portée** : cœur `sfcrecomp-core`, futur runtime C généré

## Contexte

La précision d'une SNES dépend du timing relatif du 65816, du PPU, de l'APU,
des DMA/HDMA, des timers et des interruptions (effets mid-scanline, HDMA,
handshake CPU↔APU). Il faut un modèle de temps unique, déterministe, compatible
avec l'interpréteur (M1–M3) puis avec le code C généré (M4).

## Décision

1. **Unité de temps canonique : le cycle master.**
   - NTSC : 21 477 270 Hz ; PAL : 21 281 370 Hz (`Region::master_clock_hz`, valeurs
     alignées sur MesenCE 2.2.1).
   - Le PPU avance d'une dot tous les 4 cycles master ; le CPU 65816 et l'APU
     sont exprimés en cycles master (conversion exacte depuis leurs cycles
     bus/horloge respectifs, documentée dans le code de chaque composant).
2. **Tout le cœur est en lockstep, mono-thread et déterministe.**
   - Aucun thread séparé pour l'APU ou le PPU.
   - Le DSP produit ses échantillons à 32 040 Hz (32 micro-étapes par cycle
     SPC à 1 025 280 Hz) ; le rééchantillonnage (32 040 → 48 000 Hz) et la
     sortie SDL3 se font dans le frontend, **hors** de l'état déterministe.
3. **Rattrapage paresseux (« catch-up ») avec jalons exacts.**
   - Le CPU est la source d'avancement : quand il a consommé `N` cycles, le
     runtime avance PPU/APU/timers/DMA de `N` cycles master, dans l'ordre
     chronologique des événements.
   - Avant toute lecture/écriture d'un registre PPU (ou APU), le composant
     concerné est rattrapé **à la dot exacte** de l'accès : les effets
     mid-scanline et HDMA tombent naturellement au bon endroit.
4. **Interruptions aux frontières d'instructions.**
   - NMI/IRQ sont échantillonnées et prises à une frontière d'instruction (ou
     de bloc), jamais au milieu d'une instruction.
   - `WAI` avance le temps jusqu'à la prochaine interruption ; `STP` fige le CPU.
   - **V1 (interpréteur et première génération C)** : le runtime est appelé
     après chaque instruction avec son nombre de cycles ; il met à jour le PPU,
     l'APU et les lignes d'interruption.
   - **Optimisation prévue (M4/M5)** : le runtime fournit une échéance
     (`next_event_cycle`) et les blocs générés s'exécutent jusqu'à cette
     échéance ; le résultat observable doit rester identique, ce que les hashes
     de frames/audio vérifient.
5. **Le harnais de comparaison est le juge.** Toute divergence de timing
   observable (frame, audio, trace) avec Mesen2 est un bug de sfcrecomp.

## Conséquences

- Le déterminisme est garanti par construction : même ROM + mêmes entrées =
  même suite de cycles, même état, mêmes hashes.
- Les save states capturent l'état complet, y compris les compteurs de cycles
  et les événements en attente (pas de « temps réel » caché).
- Les performances initiales sont limitées par la synchro par instruction ;
  l'optimisation par échéance est planifiée, pas anticipée.

## Alternatives écartées

- **Thread APU séparé + FIFO** : non déterministe, casse les tests et les save
  states. Écarté.
- **Synchro par scanline uniquement** : insuffisant pour les effets
  mid-scanline, HDMA et les lectures de registres PPU. Écarté.
- **Temps en nanosecondes flottantes** : sources d'arrondis et de divergences.
  Écarté au profit des cycles master entiers (u64).

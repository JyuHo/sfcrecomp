# Interface graphique sfcrecomp (option A — UI maison SDL3)

*Proposition validée et MVP UI-1 en cours d'implémentation — 2026-12-31.*

## Choix technique

**Option A retenue** : UI immédiate écrite en Rust, rendue avec SDL3 chargé
dynamiquement comme le reste du frontend (aucune dépendance SDL à la
compilation, aucun toolkit C++/webview). La même fenêtre sert de bibliothèque,
de page de réglages et de session de jeu ; le rendu pourra basculer plus tard
de `SDL_Renderer` vers `SDL_GPU` (Vulkan Linux/Windows, D3D12 Windows, Metal
macOS) derrière une abstraction interne sans réécrire les écrans.

## Utilisation (UI-1)

```sh
# Ouvre la bibliothèque et enregistre les dossiers dans library.conf
./target/release/sfcrecomp library /home/gamer/ROMs/snes_goodsnes

# Relance sans argument : réutilise les dossiers enregistrés
./target/release/sfcrecomp library
```

Contrôles :
- flèches : naviguer dans la grille / les réglages ;
- `Entrée` ou double-clic : lancer la ROM sélectionnée (patch `.bps`/`.ips`
  et `.bso` découverts automatiquement) ;
- `Tab` : filtre `TOUS`/`USA`/`EUROPE`/`JAPON`/`AUTRES`/`FAVORIS` ;
- taper du texte : recherche (événements texte SDL3, Backspace pour effacer) ;
- `F` : favori ; `T` : tri A-Z / taille ; `S` ou clic « Réglages » : page
  Réglages globaux (mêmes réglages que l'overlay `F1` : résolution interne,
  filtre, aspect, fenêtre, plein écran, IPS) ;
- `Échap` : efface la recherche si elle est non vide, sinon quitte ; en jeu,
  `Échap` revient à la bibliothèque (la fermeture de fenêtre quitte
  l'application) ;
- manette : croix directionnelle, `A`/`Start` valider, `B` retour ;
- `F11` : bascule plein écran.

La bibliothèque est virtualisée (scan récursif `.sfc`/`.smc`, index en
mémoire, rendu des seules cartes visibles) pour rester fluide avec les 11 337
ROMs GoodSNES extraites. Les empreintes CRC32/SHA-1/SHA-256 ne sont pas
calculées au scan (traitement différé) ; le panneau détails lit l'en-tête de la
ROM sélectionnée. Aucune jaquette ni hash commercial n'est embarqué.

## Configuration

- `library.conf` (à côté de `settings.conf` dans le dossier config
  utilisateur : `~/.config/sfcrecomp/`, `%APPDATA%\sfcrecomp\`,
  `~/Library/Application Support/sfcrecomp/`) :
  - `dir=<chemin>` : dossiers de bibliothèque ;
  - `fav=<chemin>` : favoris.
- Les réglages vidéo globaux restent dans `settings.conf` ; les profils `.bso`
  sont découverts à côté des ROMs (`<rom>.bso`) et appliqués au lancement.
- `SFCRECOMP_UI_FRAMES=N` : arrêt automatique après N rafraîchissements (smoke
  tests SDL `dummy`).

## Architecture

- `crates/sfcrecomp-frontend/src/library.rs` : état de la bibliothèque, scan,
  filtres/recherche, rendu immédiat (rects + police bitmap existante),
  événements SDL3 (texte, souris, clavier, manette), lancement de jeu avec
  patch/BSO/SRAM, retour à la bibliothèque.
- `Frontend` existant réutilisé : fenêtre, renderer, réglages, audio, entrées,
  boucle de jeu ; ajout des symboles optionnels `SDL_StartTextInput`/
  `SDL_StopTextInput` et du drapeau `window_close` (fermeture fenêtre ≠ Échap).
- CLI : sous-commande `sfcrecomp library [DIRS]…`.

## Découpage prévu

| Phase | Contenu | État |
|---|---|---|
| UI-1 MVP | Fenêtre SDL3, bibliothèque virtualisée, scan/import dossier, recherche/filtres/tri/favoris, réglages globaux, lancement de jeu, souris/clavier/manette | ✅ MVP initial |
| UI-2 | Étendre les réglages par jeu (`.bso`/couches BG/sprites), patchs/DAT et SRAM dans la fiche, modes d'image avancés | à faire |
| UI-3 | Assistant Recompilation (thread, progression/log, lancement backend recompilé), diagnostics, DAT local | à faire |
| UI-4 | Finition HiDPI, icônes, retours visuels, packaging Linux/Windows/macOS (SDL3 embarqué), tests manuels | à faire |

## Limites UI-1 actuelles

- Pas encore de sélecteur de dossier natif SDL3 (`SDL_ShowOpenFileDialog`) :
  ajout des dossiers par la CLI `library DIR` (les dossiers sont persistés).
- Pas de lancement du backend recompilé depuis l'UI (l'interpréteur est
  utilisé ; l'assistant viendra en UI-3).
- Pas de jaquettes, de tri par date ni de section « Récents » persistée.
- Les réglages par jeu restent portés par les fichiers `.bso` ; l'éditeur
  graphique par couche/sprites/fenêtres viendra en UI-2 avec A5/A2.
- HiDPI : mise à l'échelle globale par facteur entier ; finitions en UI-4.

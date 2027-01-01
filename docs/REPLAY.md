# Replays déterministes

*M5-D — 2027-01-01. Un replay enregistre les entrées des deux manettes
standard frame par frame, avec un état initial optionnel, pour rejouer une
session à l'identique sans réenregistrer les entrées.*

Aucun replay, hash ou asset de ROM commerciale n'est versionné dans le dépôt
(les essais locaux restent hors dépôt, dans `/tmp` ou
`~/Projets/sfcrecomp-local/`).

## Format `.replay`

Format binaire little-endian (`crates/sfcrecomp-core/src/replay.rs`) :

| Offset | Taille | Contenu |
|---|---|---|
| 0 | 8 | magie ASCII `SFCRPLY1` |
| 8 | 4 | version (`1`) |
| 12 | 8 | FNV-1a 64 de la ROM (`Cartridge::rom`, sans header copier, patch appliqué) |
| 20 | 8 | taille de la ROM en octets |
| 28 | 4 | drapeaux : bit 0 = état initial présent |
| 32 | 4 | taille de l'état initial (0 si absent) |
| 36 | N | snapshot opaque `Snes::save_state` (optionnel) |
| 36+N | 4 | nombre de frames `N` |
| 40+N | 4×N | couples `(joypad1, joypad2)` u16 LE pour chaque frame |

Le parseur est strict : magie/version/drapeaux vérifiés, longueur d'état
plafonnée à 64 Mio avant allocation, nombre de frames cohérent avec la taille
du fichier, aucun octet excédentaire. L'écriture passe par un fichier
temporaire puis renommage. Les entrées sont au format interne SNES
(`B,Y,Select,Start,Up,Down,Left,Right,A,X,L,R`), normalisées (haut+bas et
gauche+droite impossibles).

Le replay ne contient **ni ROM, ni `.bso`/mode d'aspect, ni codes de triche** :
ces éléments de session doivent être identiques entre l'enregistrement et la
lecture pour obtenir les mêmes frames/hashes. Un état initial est nécessaire
pour une session enregistrée en cours de jeu ; sans état initial le replay part
du reset.

## Ligne de commande (headless)

```sh
# Enregistre 600 frames avec un script d'entrées
sfcrecomp run --headless --frames 600 --hash-frames \
  --input "none:60 start:2 right:120 left:60" \
  --replay-save /tmp/partie.replay rom.sfc

# Rejoue le replay : nombre de frames déduit du fichier, hashes identiques
sfcrecomp run --headless --hash-frames --replay-load /tmp/partie.replay rom.sfc

# Enregistrement depuis un état sauvegardé (l'état est embarqué dans le replay)
sfcrecomp run --headless --frames 120 --load-state /tmp/start.state \
  --input "b:20 none:100" --replay-save /tmp/reprise.replay rom.sfc
sfcrecomp run --headless --hash-frames --replay-load /tmp/reprise.replay rom.sfc
```

Règles CLI :

- `--replay-load` est incompatible avec `--input`/`--input-file`,
  `--load-state` et `--replay-save` ;
- sans `--frames`, `--replay-load` joue exactement le nombre de frames du
  replay ; avec `--frames N`, il en joue `N` (tronqué ou complété par des
  entrées neutres au-delà du replay) ;
- la ROM est vérifiée (empreinte + taille) avant exécution ; un replay d'une
  autre ROM ou corrompu échoue explicitement ;
- `--replay-load` restaure l'état initial s'il existe puis réapplique le
  `.bso`/`--widescreen` courants (comme `--load-state`). Les codes de triche
  actifs de la session restent appliqués.

La sortie `HASH ...` d'un `--replay-load --hash-frames` est identique à celle
du run enregistré (vérifié par `crates/sfcrecomp-cli/tests/replay_cli.rs`).

## Frontend GUI (F10 / F12)

- **F10** : démarre l'enregistrement au frame courant (état de la machine
  capturé par `save_state`, toast `Replay : enregistrement (frame N)`). Un
  second `F10` arrête et écrit le fichier dans
  `<config>/replays/<stem>-<hash>/replay_<frame>.replay` (toast avec le chemin
  et le nombre de frames). L'enregistrement n'est possible qu'avec deux
  manettes standard (pas de souris/SuperScope/multitap).
- **F12** : rejoue le dernier replay enregistré dans la session (état initial
  restauré, `.bso`/aspect réappliqués, audio/rewind vidés) ; les entrées
  clavier/manettes sont ignorées pendant la lecture ; à la fin, toast
  `Replay terminé (N frames)`. Un `F12` pendant la lecture l'arrête.
  `F9`/rembobinage `F4`/chargement d'état arrêtent la lecture et
  l'enregistrement en cours.
- Les raccourcis sont rappelés dans l'overlay F1 (onglet `Raccourcis`).
- Pendant la lecture, les boutons souris/SuperScope ne sont pas simulés
  (limite : manettes standard uniquement, comme à l'enregistrement).
- Variables de développement/capture : `SFCRECOMP_UI_REPLAY_LOAD=/chemin.replay`
  lance directement la lecture d'un fichier au démarrage du frontend ;
  `SFCRECOMP_UI_REPLAY_SAVE=/chemin.replay` démarre un enregistrement
  automatique au lancement et l'écrit à la fin de la session (`--frames N`
  permet des captures courtes hors SDL réel).

## Limites actuelles

- Replays limités aux deux manettes standard (pas de souris, SuperScope,
  multitap, ni états de périphériques exotiques) ;
- pas de lecture graphique d'un fichier `.replay` arbitraire depuis la
  bibliothèque (le dernier replay GUI est en mémoire ; la CLI headless lit
  n'importe quel fichier) ;
- pas de vérification automatique de hashes dans le fichier replay (utiliser
  `--replay-load --hash-frames` en headless ou comparer les captures) ;
- la déterminisme dépend de la configuration de session (`.bso`, aspect,
  codes de triche, version du cœur/backend).

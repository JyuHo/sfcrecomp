# Codes de triche (Game Genie / Pro Action Replay)

*M5-D — 2027-01-01. Aucune liste de codes commerciaux n'est embarquée dans le
dépôt : l'utilisateur fournit ses propres codes via `--cheat`,
`--cheat-file` ou un fichier `<rom>.cheats` à côté de la ROM.*

## Formats acceptés

Un code est un octet de données associé à une adresse CPU 24 bits. Deux
formats SNES sont reconnus :

| Format | Syntaxe | Préfixe | Effet |
|---|---|---|---|
| **Pro Action Replay** | `AAAAAAVV` (8 chiffres hex) | `par:`, `pro:`, `actionreplay:` | écrit l'octet `VV` à l'adresse 24 bits `AAAAAA` au début de chaque trame |
| **Game Genie** | `XXXX-XXXX` (8 symboles hex) | `gg:`, `gamegenie:` | remplace la valeur **lue** par le CPU à l'adresse 24 bits décodée |

Règles de lecture d'un code :

- espaces, tirets et soulignés internes sont tolérés (`DF47-E76D`,
  `135C 7B85`, `par: 7E-00-10-63`) ;
- **sans préfixe** : la présence d'un tiret/espace/underscore sélectionne
  Game Genie, sinon Pro Action Replay (`7E001063` est un code PAR) ; en cas
  d'ambiguïté, utilisez `gg:` ou `par:` ;
- la casse est ignorée ;
- dans `--cheat` et les fichiers, `,` et `+` séparent plusieurs codes sur une
  même ligne/spec (`--cheat "par:7E001063, gg:135C-7B85"`) ;
- un code invalide (longueur, caractère, préfixe inconnu) est refusé avec un
  message explicite ; plafond de 256 codes par session, doublons exacts
  ignorés.

### Décodage Game Genie

Les 8 symboles sont d'abord convertis en nibbles via l'alphabet
`DF4709156BC8A23E` (l'indice du symbole dans cette chaîne est sa valeur
hexadécimale). Les deux premiers nibbles donnent l'octet de remplacement, les
six suivants une adresse 24 bits brouillée, remise dans l'ordre par :

```text
adresse = ((a & 0x003C00) << 10) | ((a & 0x00003C) << 14)
        | ((a & 0xF00000) >>  8) | ((a & 0x000003) << 10)
        | ((a & 0x00C000) >>  6) | ((a & 0x0F0000) >> 12)
        | ((a & 0x0003C0) >>  6)
```

Vecteurs de référence utilisés par les tests unitaires : `135C-7B85` →
`valeur $6E @ adresse $ED7CA6`, `DF47-E76D` → `$01 @ $C0233E`,
`00CE-6D69` → `$44 @ $1A6F2`. Exemple synthétique pour un octet `$42` lu à
`$80:8000` : `046D-4DDD`.

## Sémantique d'application

- **Pro Action Replay** : les écritures PAR actives sont appliquées par le bus
  (`Bus::apply_par_cheats`) au début de chaque trame (scanline 0), après le
  reset et immédiatement après `load_state`. Une valeur réécrite par le jeu en
  cours de trame réapparaît à la trame suivante. Chaque code écrit un octet ;
  pour un mot 16 bits, fournir deux codes sur `adresse` et `adresse+1`.
- **Game Genie** : la lecture CPU (interpréteur ou backend recompilé, DMA/HDMA
  compris, qui passent tous par `Bus::read_byte`) à l'adresse 24 bits exacte
  renvoie l'octet du code sans modifier la ROM ni la cartouche. Les miroirs
  d'adresse ne sont pas interceptés (adresse exacte) ; si plusieurs codes
  visent la même adresse, le dernier saisi gagne.
- **Reset, save states, rewind** : les codes sont une configuration de session,
  non sérialisée dans les snapshots ; ils survivent au reset (comme les
  périphériques et le `.bso`), restent actifs après `load_state` (les écritures
  PAR sont réappliquées immédiatement) et sont conservés par F9/rembobinage
  dans le frontend.
- **Déterminisme** : aucun coût de cycle émulé, aucune dépendance au temps
  réel ; les hashes ne changent que si un code modifie effectivement une
  lecture/écriture du jeu.

## Utilisation

Ligne de commande (headless ou fenêtré) :

```sh
# Codes explicites (répétables, ou séparés par , / +)
sfcrecomp run --headless --frames 120 --hash-frames \
  --cheat par:7E001063 --cheat gg:135C-7B85 rom.sfc

# Fichier de codes (# et % pour les commentaires)
sfcrecomp run rom.sfc --cheat-file mes_triches.cheats
```

Fichier `mes_triches.cheats` :

```text
# Commentaire
par:7E001063
gg:135C-7B85  % commentaire en fin de ligne
par:7E00107F, par:7E001163
```

La fiche du jeu, onglet **Triches**, modifie `<rom>.cheats` ligne par ligne et
garde le reste du fichier. Un code désactivé commence par `#off `, et le
commentaire en fin de ligne lui sert de nom :

```text
7E001063 # Vies illimitées
#off 135C-7B85 # Saut haut
```

Découverte automatique : si aucun `--cheat` n'est fourni, un fichier
`<rom>.cheats` à côté de la ROM est chargé (comme `<rom>.bso` et les patches).
Le lancement d'un jeu depuis la bibliothèque charge toujours `<rom>.cheats`
s'il existe. Les codes actifs sont listés au démarrage (stdout headless,
stderr fenêtré) avec leur type, adresse et valeur décodées.

## Limites actuelles

- Les codes ne se changent pas pendant la partie (menu `F1`).
- Pas de codes Game Boy/Genesis (formats SNES uniquement), pas de code
  « compare byte » Game Genie, pas de PAR 16/24 bits composite automatique.
- Les écritures PAR passent par le bus CPU (une adresse non mappée ou en
  lecture seule est sans effet) ; une adresse I/O est acceptée mais
  déconseillée.
- Aucun catalogue de codes n'est fourni ni recherché en ligne.

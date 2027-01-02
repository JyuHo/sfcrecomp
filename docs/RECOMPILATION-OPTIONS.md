# Recompilation à options : 16:9 actif, mods et variantes

*Conception, 2027-01-02. Rien de ce document n'est encore développé, sauf les
briques listées au §2.*

## 1. Objectif

Au moment de recompiler un jeu, l'utilisateur choisit ce qu'il veut obtenir :
le jeu d'origine, le jeu en 16:9 actif, avec des mods, avec des améliorations.
Chaque combinaison produit une **variante** : un projet C distinct, nommé, que
l'on peut lancer, comparer ou supprimer sans toucher aux autres.

**16:9 actif** veut dire que les côtés de l'image font partie du jeu : décor
réel, ennemis et objets présents, affichage de score à sa place. Ce n'est ni
une image étirée, ni un décor répété.

## 2. Briques déjà livrées

| Brique | Rôle ici | Document |
|---|---|---|
| Overrides JSON ancrés, portes de scène, coupe-circuits | support des règles générées et des mods de code | [OVERRIDES.md](OVERRIDES.md) |
| PPU élargi et `.bso` | affichage des marges | [REGLAGES-BSO.md](REGLAGES-BSO.md) |
| Fournisseur de tuiles monde | décor absent de la VRAM | [C5-SHADOW-TILEMAP.md](C5-SHADOW-TILEMAP.md) |
| `scan-camera`, trace PPU | recherche des variables de défilement | [OUTILS-AUTEUR.md](OUTILS-AUTEUR.md) |
| Replays et scripts d'entrées | scénarios d'observation et de contrôle | [REPLAY.md](REPLAY.md) |
| Patchs IPS/BPS | traductions et modifications existantes | [OVERRIDES.md](OVERRIDES.md) |
| Patterns P1 à P16 | règles de sûreté | [PATTERNS-WIDESCREEN.md](PATTERNS-WIDESCREEN.md) |

## 3. Options proposées à l'utilisateur

| Option | Effet | Modifie la partie |
|---|---|---|
| Image d'origine | 4:3, sortie identique à l'interpréteur | non |
| 16:9 simple | réglages `.bso`, sans toucher au code du jeu | non |
| 16:9 actif | règles générées par l'analyse du §4 | possible, signalé |
| Patch | IPS ou BPS appliqué avant l'analyse | selon le patch |
| Mods | un ou plusieurs paquets du §5 | selon le mod |
| Réduction des ralentissements | processeur du jeu accéléré dans les zones prouvées sûres | oui |
| Triches permanentes | codes intégrés à la variante | oui |

La liste est ouverte : une option est un module qui déclare ce qu'elle exige,
ce qu'elle modifie et avec quoi elle est incompatible. Son remplacé, textures
redessinées et textes libres sont des candidats pour plus tard.

## 4. Analyse automatique du 16:9 actif

> **Mise à jour (2027-01-02).** Un prototype précise cette voie et l'a validée sur
> quatre jeux : [ALGORITHME-16-9-ACTIF.md](ALGORITHME-16-9-ACTIF.md). Le décor
> vient de deux machines jumelles ; pour les objets, les tests de naissance, de
> survie et de dessin sont élargis ensemble. Si elle est retenue, ses étapes E1 à
> E6 remplacent R3 à R6.

[RECHERCHE-WIDESCREEN-16-9.md](RECHERCHE-WIDESCREEN-16-9.md) conclut qu'aucune
méthode universelle fiable n'existe. L'algorithme ne cherche donc pas à deviner :
il **propose des règles, les vérifie une par une et garde seulement celles qui
passent**. Une scène non prouvée reste en 4:3.

1. **Observer.** Jouer dans l'interpréteur les scénarios disponibles (replays de
   l'utilisateur, scripts) et relever, avec l'adresse de l'instruction
   responsable : défilement des plans, écritures en VRAM et en OAM, HDMA,
   comparaisons portant sur une position.
2. **Découper en scènes.** Regrouper les images par mode PPU, disposition des
   plans et variables d'état stables. Chaque scène a sa porte d'activation.
3. **Reconnaître les rôles.**
   - caméra : variables corrélées au défilement (extension de `scan-camera`) ;
   - décor : routine qui écrit une colonne de tuiles quand la caméra avance, et
     table du niveau qu'elle lit ;
   - objets : tests « hors écran » sur la position relative à la caméra, et
     neuvième bit de position en OAM ;
   - affichage fixe : plan ou bande de lignes qui ne suit pas la caméra.
4. **Proposer des règles.** Élargir le streaming du décor, les distances
   d'apparition et de disparition, l'émission des sprites ; ancrer l'affichage
   fixe. Chaque règle a son coupe-circuit.
5. **Vérifier chaque règle, puis l'ensemble.**
   - marge nulle : sortie identique bit à bit à l'original ;
   - règles d'affichage seul : 256 pixels centraux et état du jeu inchangés ;
   - **contrôle par défilement** : ce qui est montré dans une marge doit
     correspondre au décor affiché au centre quand la caméra arrive à cet
     endroit. L'original sert ainsi de référence pour le 16:9, sans jugement
     humain sur le décor ;
   - règles qui changent la partie (apparition des ennemis) : bornées, annoncées
     à l'utilisateur et désactivables.
6. **Rendre compte.** Par scène : complet, partiel ou 4:3, avec la raison.

**Limites connues.** Une scène jamais observée n'est pas traitée. Les niveaux
d'un seul écran n'ont rien à montrer sur les côtés. Les plans de 32 tuiles, les
effets HDMA propres à un jeu et le décor animé peuvent demander un profil écrit
à la main. Les scènes Mode 7 et les jeux à défilement horizontal sont la
première cible.

## 5. Mods

Un mod est un dossier ou une archive avec un `mod.json` : nom, auteur, version,
jeux visés (empreinte de la ROM de l'utilisateur), dépendances,
incompatibilités, et au choix un patch, un profil d'overrides, un `.bso` ou du C.

- **Ordre** : patch, puis analyse, puis 16:9, puis mods dans l'ordre choisi.
- **Conflits** : deux mods qui modifient la même ancre ou les mêmes octets sont
  refusés avec le nom des deux mods, jamais fusionnés en silence.
- **Sécurité** : un mod contenant du C s'exécute avec les droits de
  l'utilisateur. Il exige une confirmation explicite ; les mods déclaratifs sont
  la voie normale.
- **Droits** : un mod publié ne contient ni ROM, ni donnée extraite d'un jeu
  commercial. Aucun n'est versionné dans ce dépôt.

## 6. Variantes

Le manifeste d'une variante enregistre les options, l'empreinte de la ROM et
celles des mods : mêmes entrées, même C généré. Les save states portent
l'identité de la variante et sont refusés ailleurs si l'option change l'état du
jeu. La sauvegarde de cartouche reste commune, sauf si un mod demande la sienne.

## 7. Étapes

| Étape | Contenu | Terminé quand |
|---|---|---|
| R1 | Variantes : options dans le manifeste, choix avant recompilation, comparaison | deux variantes du même jeu coexistent et se lancent depuis l'interface |
| R2 | Paquets de mods, ordre, conflits | deux mods compatibles s'activent, deux incompatibles sont refusés clairement |
| R3 | Observation et découpage en scènes | rapport des rôles reconnus, exact sur une ROM synthétique de test |
| R4 | 16:9 actif : décor et affichage fixe, contrôle par défilement | une ROM libre et trois jeux locaux à défilement validés |
| R5 | 16:9 actif : objets et apparitions | mêmes jeux, sans objet qui surgit ou disparaît dans les marges |
| R6 | Campagne sur la ludothèque locale | taux de scènes complètes, partielles et 4:3 publié sans donnée de jeu |

## 8. Export « Désassembler »

Option séparée, sans recompilation, pour étudier ou modifier un jeu :

- D1 : un `.asm` par banque avec étiquettes, un fichier de symboles à compléter,
  les zones non reconnues en `.bin`. **Terminé quand** l'ensemble se réassemble
  en une ROM identique à l'original.
- D2 : tuiles et palettes non compressées en `.png` et `.pal`, échantillons
  `.brr`. Les données compressées demandent un module par format.

Les symboles complétés servent aussi au reste : `symbols.json` et ancres
d'overrides lisibles. Les fichiers exportés contiennent le code et les données
du jeu ; ils restent chez l'utilisateur, hors du dépôt.

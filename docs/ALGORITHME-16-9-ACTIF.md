# Algorithme du 16:9 actif : élargir les décisions du jeu

*Proposition, 2027-01-02. Remplace la version « copies éclaireuses » du même
jour. Validée par un prototype hors dépôt sur quatre jeux ; rien n'est encore
intégré au cœur ni à l'interface. Complète le §4 de
[RECOMPILATION-OPTIONS.md](RECOMPILATION-OPTIONS.md).*

## 1. Réponses courtes

| Question | Réponse |
|---|---|
| Les réglages BSO suffisent-ils ? | Pour le décor déjà parcouru, presque toujours. Pas pour le décor à venir, ni pour les ennemis et objets |
| Faut-il redessiner les sprites ? | Non. Le jeu les crée et les dessine lui-même, plus loin |
| Faut-il patcher la ROM ? | Non. Quelques instructions sont ajustées pendant l'exécution, d'après un profil par jeu |
| La partie reste-t-elle identique ? | **Non.** Les ennemis naissent plus tôt, donc agissent plus tôt. C'est le but : l'écran large devient l'écran du jeu |
| 21:9 et 32:9 ? | 16:9 et 21:9 testés. 32:9 non testé avec cette méthode |

## 2. Pourquoi abandonner les copies pour les objets

La première version affichait dans les marges les sprites d'une copie dont la
caméra était décalée. L'image était plus large, mais les objets naissaient
toujours au bord des 256 pixels d'origine, puis apparaissaient d'un coup dans la
marge. Il faut changer la décision de naissance dans la vraie partie.

Le décor, lui, peut venir d'une autre machine : il ne change pas la partie.

## 3. Objets : trois tests à élargir ensemble

| Test | Rôle | Si on l'oublie |
|---|---|---|
| Naissance | créer l'objet quand il approche de l'écran | rien n'apparaît plus tôt |
| Survie | supprimer l'objet trop éloigné | il naît et disparaît aussitôt |
| Dessin | envoyer ses sprites, charger ses graphismes | il existe mais reste invisible ou brouillé |

Trois formes de naissance ont été rencontrées :

1. **Par colonne.** Le niveau est découpé en colonnes de 16 ou 32 pixels ; le jeu
   lit la colonne située juste après le bord. On ajoute la marge, arrondie à la
   colonne supérieure. Les boucles qui parcourent toute la largeur doivent aussi
   compter plus de colonnes.
2. **Par fenêtre.** Chaque objet de la liste est comparé aux deux bords.
3. **Au bord de la caméra.** Le jeu crée l'ennemi à « caméra + constante » : c'est
   la constante qu'il faut repousser.

La survie et le dessin suivent presque toujours le même motif : « position −
caméra + marge, comparée à une étendue ». On ajoute L à la marge et 2 L à
l'étendue, L étant la largeur ajoutée de chaque côté. La référence peut être le
bord gauche ou le centre de la caméra.

Les ajustements doivent être actifs **avant le chargement du niveau**. Activés en
cours de route, ils sautent les colonnes déjà dépassées.

Trois précautions, relevées aussi par d'autres projets (§11) :

- **Une colonne de plus.** Avec la marge exacte, l'objet naît sur la dernière
  colonne visible. Il faut ajouter au moins une colonne.
- **Comparaison non signée.** Une position négative devient un très grand nombre.
  Élargir la limite de droite ne suffit donc pas : le côté gauche a besoin de son
  propre ajustement.
- **Objets de progression.** Boss, verrous de caméra et déclencheurs passent
  parfois par la même liste que les ennemis. Eux doivent garder leur distance
  d'origine, sinon le niveau avance trop tôt. Pas encore traité par le prototype.

## 4. Décor : deux machines jumelles

Deux machines jouent la même partie que l'originale, avec les mêmes entrées et
les mêmes ajustements d'objets. Seul leur chargeur de décor lit une caméra
décalée, à gauche pour l'une, à droite pour l'autre. Leur mémoire vidéo fournit
les tuiles des marges ; l'image est rendue en une fois par la vraie machine.

- **Position précédente.** Beaucoup de chargeurs comparent la caméra à sa
  position de l'image d'avant. Il faut décaler les deux lectures, sinon des
  colonnes manquent.
- **Tous les plans.** Un même code sert souvent à deux plans, avec une base
  différente : chaque plan doit être décalé.
- **Montée progressive.** Le décalage augmente au plus d'une colonne par image,
  et seulement quand le chargeur du jeu tourne.
- **Bord de niveau.** À gauche du niveau, la vue se décentre et la largeur
  manquante passe à droite.
- **Dérive.** Si la caméra d'une jumelle s'écarte de l'originale, une remplaçante
  repart de l'état réel, monte hors écran, puis prend sa place.

## 5. Trouver les décisions

1. **Naissances tardives.** Relever les sprites qui apparaissent pour la première
   fois à l'ancien bord.
2. **Branchements.** Garder ceux qui sont pris juste avant ces naissances et
   rarement ailleurs.
3. **Création.** Pour une table d'objets connue, noter l'instruction qui active
   chaque case et le chemin qui y mène. C'est l'indice le plus direct.
4. **Dessin.** Suivre le transfert vers la mémoire des sprites jusqu'aux
   instructions qui écrivent les positions.
5. **Motifs.** Chercher autour de la caméra les tests de distance du §3.

6. **Balayage de la ROM.** Le test de distance a une signature propre : lire une
   position, soustraire une variable, ajouter une marge, comparer à une étendue
   proche de 256. La variable la plus souvent soustraite est une bonne candidate
   pour la caméra.

Mesure du balayage sur 376 cartouches américaines, versions multiples comprises :

| | Étendue proche de l'écran | Témoin (valeurs sans rapport) |
|---|---|---|
| Occurrences | 531 | 9 |
| Cartouches avec au moins 1 test | 139 (37 %) | 4 |
| Cartouches avec au moins 3 tests | 52 (14 %) | 1 |

La forme est donc commune à des jeux sans lien entre eux, mais les adresses ne le
sont pas. Le balayage ne reconnaît que l'écriture la plus simple : deux des quatre
jeux réussis ne donnent rien. Une absence ne prouve donc rien, et les mesures en
cours d'exécution restent nécessaires.

Ces outils désignent le bon endroit. **Le choix final a demandé une lecture du
code**, pour chaque jeu. L'automatiser est l'étape suivante : les mêmes motifs
reviennent, mais quatre jeux ne suffisent pas à garantir la règle.

## 6. Contrôles

La recherche aveugle a produit plusieurs faux succès. Un réglage n'est retenu que
s'il passe aussi ces contrôles :

- le héros suit la même trajectoire au début de la partie ;
- aucun sprite ne reste collé à l'ancien bord pendant le défilement ;
- les images sont regardées, pas seulement mesurées.

## 7. Mesures du prototype

Quatre jeux commerciaux locaux, un niveau chacun, commandes automatiques, 15 à
25 secondes depuis le début du niveau. « Ancien bord » compte les objets qui
apparaissent encore à la limite des 256 pixels.

| Jeu, en 21:9 | Original : bord large / marge / ancien bord | Ajusté : bord large / marge / ancien bord |
|---|---:|---:|
| A (colonnes de 32 px) | 1 / 10 / 3 (autre extrait) | 20 / 2 / 0 |
| B (colonnes de 32 px) | 0 / 0 / 2 | 3 / 0 / 0 |
| C (fenêtre) | 0 / 1 / 7 | 10 / 0 / 3 |
| D (colonnes de 32 px et bord de caméra) | 0 / 1 / 5 | 2 / 1 / 2 |

Pour C, les trois cas restants semblent être des projectiles du joueur. Pour D,
les deux restants sont sous l'image, donc invisibles. Les mêmes jeux ont été
essayés en 16:9. Le retour vers la gauche a été essayé sur A, B et D.

Contrôles du §6 : C et D gardent la trajectoire du héros et n'ont aucun sprite
figé. Pour B, la trajectoire est identique pendant 330 images, puis prend environ
une image d'avance ; la cause probable, un ralentissement placé ailleurs, n'est
pas prouvée.

**Réserves.** Peu d'objets par extrait, un seul niveau, aucune partie jouée par
une personne. Après un ajustement, la partie diverge : les deux colonnes ne
comptent pas exactement les mêmes objets.

## 8. Coût

Une jumelle coûte environ 3 ms par image avec l'interpréteur, sur la machine de
développement. Les deux peuvent tourner en parallèle. Les copies de sprites,
11 à 15 ms par côté dans le prototype, ne servent plus dans trois des quatre
jeux, et presque plus dans le quatrième.

## 9. Limites

- **Ralentissements** : plus d'objets vivants demandent plus de calcul au jeu. À
  compenser par le processeur accéléré, déjà prévu comme option.
- **Nombre de cases** : la table d'objets et les 128 sprites restent ceux
  d'origine.
- **Coordonnées d'écran** : si l'ennemi est placé par rapport à l'écran, il naît
  plus tôt mais à l'ancien bord. Il faut aussi repousser sa position.
- **Chargeurs de lignes** : en défilement vertical, certains jeux ne remplissent
  que l'ancienne largeur. Non résolu.
- **Salles d'un écran et mode 7** : rien à gagner, ou extension PPU existante.
- **Bord droit du niveau** : à traiter.
- **Jeux sans profil** : décor large par le BSO, objets d'origine.

Les profils de jeux commerciaux contiennent des adresses propres à ces jeux : ils
restent hors du dépôt. L'analyse doit donc les produire sur la machine de
l'utilisateur.

## 10. Affichage tête haute

Le score, la vie et le temps sont recalés sans modifier le jeu : seuls changent
les pixels du plan et la position horizontale des sprites concernés.

- **Repérage.** Lignes dont le plan ne défile pas, et sprites immobiles pendant
  presque toutes les images. Ils sont regroupés en blocs voisins.
- **Placement centré (option).** Tous les blocs gardent leur écart d'origine, au milieu de
  l'image large.
- **Placement aux bords (par défaut).** Les blocs de gauche et de droite rejoignent les bords ;
  les blocs du centre, les barres larges et les messages restent au milieu.
- **Largeur d'origine.** Image identique avec ou sans recalage (vérifié sur deux
  jeux, 237 images chacun).

Limites : le repérage utilise tout l'extrait, futur compris ; dans le produit, il
sera rangé dans le profil. Une barre d'un seul tenant ne doit pas être coupée. Il
faut aussi savoir reconnaître menus, introductions et mode 7, à laisser centrés.

## 11. Projets comparables

Documentation publique lue le 2 janvier 2027. Aucun code n'a été repris : le
moteur snesrecomp est sous PolyForm Noncommercial, incompatible avec notre MIT.

- [snesrecomp, notes sur l'écran large](https://github.com/RetroPortingToolKit/snesrecomp/blob/HEAD/docs/WIDESCREEN_PATTERNS.md) :
  décrit les mêmes trois tests, et conclut que les formes se transfèrent d'un jeu
  à l'autre mais pas les adresses.
- [DKC3Recomp, guide de l'écran large](https://github.com/elliotttate/DKC3Recomp/blob/HEAD/docs/WIDESCREEN_GUIDE.md) :
  recense chaque soustraction de la caméra ; marge noire quand la source n'est pas
  prouvée.
- [BreathOfFire2SNESRecomp](https://github.com/rages4calm/BreathOfFire2SNESRecomp/blob/HEAD/docs/WIDESCREEN.md) :
  compare à chaque image la source des marges à la partie d'origine.

Dans les projets lus, les marges sont reconstruites jeu par jeu, souvent depuis la
carte du niveau. Nos jumelles évitent de comprendre ce format, au prix du calcul
de deux machines.

Idées à reprendre, réécrites par nous : contrôle des marges à chaque image avec
repli, deux passes pour les objets de progression, interrupteur par réglage.

## 12. Étapes proposées

| Étape | Contenu | Terminé quand |
|---|---|---|
| E1 | Ajustement d'instructions par profil, désactivé par défaut | sans profil, image et mémoire identiques bit à bit |
| E2 | Jumelles en parallèle, montée, vue décentrée | ROM synthétique : marges identiques à un rendu large de référence |
| E3 | Reconnaissance automatique des motifs du §3 et du chargeur | les quatre profils écrits à la main sont retrouvés |
| E4 | Contrôles du §6, marges vérifiées à chaque image, objets de progression à leur distance d'origine, replis | aucun sprite fantôme ni colonne manquante sur ces jeux |
| E5 | Interface : « 16:9 actif », largeur, placement de l'affichage, résultat attendu | choix possible avant de recompiler |
| E6 | Campagne locale, puis 32:9 | taux de réussite publié sans donnée de jeu |

L'ajustement agit sur l'exécution d'une instruction : il faudra le même effet
dans le code recompilé, vérifié par comparaison avec l'interpréteur.

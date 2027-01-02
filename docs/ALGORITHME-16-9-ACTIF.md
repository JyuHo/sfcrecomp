# Algorithme du 16:9 actif : les copies éclaireuses

*Proposition, 2027-01-02. Validée par un prototype hors dépôt ; rien n'est
encore intégré au cœur ni à l'interface. Remplace, si elle est retenue, la
méthode par règles générées du §4 de
[RECOMPILATION-OPTIONS.md](RECOMPILATION-OPTIONS.md).*

## 1. Réponses courtes

| Question | Réponse |
|---|---|
| Les réglages BSO suffisent-ils ? | Pour le décor déjà parcouru, presque toujours. Pas pour le décor à venir, ni pour les ennemis et objets |
| Faut-il redessiner les sprites ? | Non. Le jeu les dessine lui-même, dans une copie dont la caméra est décalée |
| Faut-il patcher la ROM ? | Non. Il faut un petit profil par jeu (adresses de variables), trouvé automatiquement |
| 21:9 et 32:9 ? | Même méthode. 21:9 réaliste ; 32:9 possible sur une partie des jeux |

## 2. Principe

À chaque image, la machine est copiée deux fois en mémoire. Dans chaque copie,
la caméra du jeu est décalée vers la gauche ou vers la droite, puis le jeu
tourne deux ou trois images. Il charge alors lui-même le décor et place
lui-même ses objets. On prend la bande latérale de l'image obtenue, puis on
jette la copie.

La partie jouée n'est jamais modifiée : ni sa mémoire, ni ses 256 pixels
centraux, ni ses sauvegardes. C'est la différence avec un élargissement des
tests d'apparition, qui réveille les ennemis plus tôt et change la partie.

## 3. Analyse, une fois par jeu

1. **Candidats.** Relever les mots de la WRAM égaux au défilement à une
   constante près (formats entiers et sous-pixel), ainsi que ceux égaux à la
   vitesse de défilement.
2. **Intervention.** Décaler chaque candidat dans une copie et regarder ce qui
   se passe. Une corrélation ne suffit pas : beaucoup de candidats ne sont que
   des copies du défilement, sans effet sur le jeu.
3. **Deux groupes.** Retenir un groupe de variables pour les objets et un autre
   pour le décor ; ce ne sont pas toujours les mêmes.
4. **Durée de la copie.** Deux images, ou trois pour les moteurs à 30 images/s.
5. **Scènes variées.** Tester aussi une caméra immobile : certains jeux changent
   de comportement quand elle se bloque.

Le résultat est un profil d'adresses, sans code ni donnée du jeu.

## 4. Composition d'une image

- **Continuité.** Le défilement de la copie est forcé, ligne par ligne, à celui
  de l'original plus le décalage. La jointure est exacte, parallaxe et HDMA
  compris.
- **Mémoire de marge.** Un jeu charge souvent une seule colonne par image. Les
  colonnes obtenues par les copies sont conservées ; une copie plus longue avance
  de 8 pixels par image, de temps en temps, pour remplir la réserve.
- **Affichage fixe.** Un sprite resté à la même place dans la copie, ou un plan
  qui ne suit pas la caméra, n'est pas répété dans la marge.
- **Bord de niveau.** Quand la caméra est proche de 0, la marge gauche n'a rien à
  montrer. La vue se décentre : la largeur manquante passe à droite.
- **Confiance.** Chaque colonne annoncée dans la marge est comparée au vrai décor
  quand la caméra y arrive. Par plan et par côté, on garde la meilleure source :
  copie, BSO, ou rien.
- **Garde-fou.** Une copie peut se bloquer ; le nombre d'instructions est borné
  et la marge revient alors au BSO ou au 4:3.

## 5. Mesures du prototype

Quarante jeux commerciaux locaux, commandes automatiques. Vingt-six ont donné
une scène mesurable ; les autres étaient surtout dans un menu, un titre ou une
carte. Mesures sur 6 secondes en 21:9 (96 pixels par côté), une scène par jeu.

| Mesure | BSO seul | Copies |
|---|---:|---:|
| Tuiles justes, côté du décor à venir (25 scènes) | 79 % | 90 % |
| Scènes à 95 % ou plus, même côté | 10 | 15 |
| Tuiles justes, côté déjà parcouru (23 scènes) | 97 % | 97 % |

Sprites retrouvés à la bonne place dans la zone commune aux deux images, sur 25
scènes contenant des sprites :

| Sprites retrouvés | Scènes |
|---|---:|
| 90 % ou plus | 10 |
| 50 à 89 % | 6 |
| 3 à 49 % | 3 |
| presque aucun | 6 |

La recherche des variables prend de quelques secondes à une minute par jeu.

**Réserves.** Une seule scène par jeu. Le choix de la source par plan utilise la
suite de la séquence, et il est évalué sur cette même séquence : les chiffres
sont un peu favorables. Les tuiles sont comparées par leur numéro, pas par leur
dessin : des motifs parasites restent visibles sur une scène pourtant bien
notée. L'inspection visuelle reste nécessaire.

## 6. Coût

Un fil de calcul par côté, en plus du jeu. Mesures sur la machine de
développement, interpréteur, hors charge : environ 4 ms par image, 3 ms sans
rendu. Une copie de deux ou trois images demande donc 7 à 10 ms, pour 16,7 ms
disponibles. Le chargement d'un save state complet, 5 à 7 ms, doit être remplacé
par une copie mémoire directe sans les tampons d'image. Le code recompilé
réduira encore ce coût.

## 7. Limites

- **Jeux sans prise** : objets en coordonnées d'écran (jeux de tir) ou variables
  non trouvées. Repli : décor large seul, sprites d'origine.
- **Ennemis en attente** : dans la marge, un ennemi que l'original n'a pas encore
  réveillé reste à sa position de départ, puis s'anime en arrivant à l'écran.
- **32:9** : 220 pixels par côté. Certains jeux dupliquent le héros ou ne
  chargent pas assez loin. À réserver aux jeux vérifiés.
- **Mode 7** : garder l'extension PPU existante.
- **Salles d'un écran** : rien à montrer, l'image reste en 4:3.
- **Bord droit du niveau**, plans fixes au contenu jamais affiché, décor animé :
  à traiter.

## 8. Étapes proposées

| Étape | Contenu | Terminé quand |
|---|---|---|
| E1 | Copie rapide de la machine, rendu par côté en parallèle | partie identique bit à bit avec et sans copies ; 60 images/s tenues |
| E2 | Profil, composition, mémoire de marge, garde-fou | ROM synthétique : marges identiques à un rendu large de référence |
| E3 | Analyse automatique et rapport par scène | trois jeux locaux validés en 16:9 puis 21:9 |
| E4 | Confiance en jeu, vue décentrée, replis | aucun motif parasite visible sur ces trois jeux |
| E5 | Interface : « 16:9 actif », largeur, résultat attendu pour ce jeu | choix possible avant de recompiler et en jouant |
| E6 | Campagne locale, puis 32:9 | taux de réussite publié sans donnée de jeu |

La méthode agit au niveau de la machine : elle vaut pour l'interpréteur comme
pour le code recompilé.

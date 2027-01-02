# Réglages BSO (bsnes-hd) — guide illustré

*Chaque clé du fichier `.bso`, son effet dans sfcrecomp et un exemple
« désactivé / activé » côte à côte — 2027-01-01.*

Un fichier `.bso` (format bsnes-hd) est une suite de paires **lettre +
nombre** : `w1s0W48…`. Il est découvert automatiquement à côté de la ROM
(`<rom>.bso`, puis `<rom>.sfc.bso`) ou imposé par `--bso <fichier>` ; en
headless il faut aussi `--widescreen` (en GUI, format d'écran `16:9 Actif`).
Toutes les clés sont **sans effet en 4:3 (marge 0)**.

Les schémas ci-dessous sont des **illustrations synthétiques** (aucune
capture de ROM commerciale) : bleu/vert = scène étendue, bandes sombres =
marges laissées en backdrop, cadre bleu = zone native 256 px.

![Schéma général : 4:3 natif et wide W=48](img/bso/schema.svg)

> **Éditeur intégré** : dans la bibliothèque, touche `E` ou clic sur la ligne
> `BSO Widescreen` de la fiche pour ouvrir l'éditeur graphique (aperçu du
> `.bso` canonique, écriture près de la ROM). Voir
> [UI.md](UI.md#fenêtre-1--bibliothèque-et-inspecteur-c11).

## Tableau de référence rapide

| Clé | Rôle | Défaut | Valeurs |
|---|---|---|---|
| `w` | Mode d'extension | `2` (Mode 7) | `0` aucune, `1` toutes scènes, `2` Mode 7 |
| `W` | Largeur / ratio | `48` | `≤ 200` colonnes par côté ; `> 200` ratio `WWWH` (`1609` = 16:9, `201` = 2:1, `2109` = 21:9) |
| `s` | Sprites dans les marges | `0` (safe) | `0` safe, `1` unsafe, `2` clip |
| `b`/`B`/`c`/`C` | Politique BG1 / BG2 / BG3 / BG4 | `2` | `0` off, `1` on, `2` auto H+V, `3` auto H, `10` crop, `11` cropAuto, `20` disable, `1000+N` (y ≥ N), `2000+N` (y < N) |
| `i` | Fenêtres dans les marges | `1` (outside) | `0` none, `1` outside, `2` outside&always, `3` all |
| `I` | x de repli des fenêtres ignorées | `128` | `0..255` (`> 255` → `128`) |
| `S` | Stretch des fenêtres | `0` | `2` actif (`f(x)=2x−128`), toute autre valeur = off |
| `o` | Overscan (calcul de marge / affichage) | `0` | `0`/`1` |
| `p` | PAR 8:7 (calcul de marge / affichage) | `0` | `0`/`1` |
| `m` | Marqueur de debug des marges | `0` | `0` off, `1..10` lignes, `11..20` assombrir (alpha 1..10) |

Le format canonique produit par l'éditeur est
`w s W S i I o p b B c C m`, par exemple le profil *Aladdin* :
`w1s0W48S0i1I128o0p0b3B3c0C0m0`.

![Les 13 clés du format canonique .bso](img/bso/bso-syntaxe.svg)

---

## `w` — mode d'extension

- `0` : désactive le widescreen (même si la ROM est lancée avec
  `--widescreen`).
- `2` (défaut bsnes-hd) : les scènes **Mode 7** sont étendues (y compris
  les trames mixtes où le jeu change de mode BG par HDMA : les lignes non
  Mode 7 de la trame suivent alors `b`/`B`/`c`/`C`) ; une trame 2D non-Mode 7
  (menus, écrans fixes) garde ses marges en backdrop et ses sprites clipés.
- `1` : toutes les scènes sont étendues ; les couches 0–6 suivent alors
  `b`/`B`/`c`/`C` et les sprites `s` (en Mode 7, `bg[]` est ignoré : toujours
  étendu).

![w0 / w2 / w1 : scène Mode 7 et scène 2D](img/bso/w-mode.svg)

| Désactivé / Mode 7 seul | Activé toutes scènes |
|---|---|
| `w0s0W48b3B3c0C0i1I128S0o0p0m0` — rien n'est étendu (4:3). | `w1s0W48b3B3c0C0i1I128S0o0p0m0` — scène 2D étendue (BG1/BG2 auto H, HUD BG3 natif). |
| `w2s0W48b3B3c0C0i1I128S0o0p0m0` — Mode 7 étendu, scène 2D en 4:3. | Même chose avec `w2` sur une scène Mode 7 : tout est étendu. |

**Exemple concret** : *Aladdin* (scène 2D BG 64 tuiles) exige `w1`.

### Cas des scènes mixtes (ex. *F-Zero* en course)

Certains jeux changent de mode d'affichage pendant la trame (HDMA) : sur
*F-Zero*, la piste en bas est en Mode 7 mais la bande « HUD / ciel / ville »
en haut est rendue par des couches BG d'un autre mode (Mode 1). La trame est
reconnue comme **trame Mode 7 mixte** : en `w2`, les lignes non-Mode 7 de
cette trame suivent les politiques `b`/`B`/`c`/`C` (avec `BG1`/`BG2` non
désactivés, par ex. `b1B1`), donc la bande haute est étendue elle aussi. Les
trames 2D non-Mode 7 (menus de sélection, écrans fixes) ne sont **pas**
étendues en `w2` : elles restent au centre 256×224 avec marges backdrop et
sprites clipés. En `w1`, les menus seraient étendus eux aussi (cadre SELECT
et véhicules dupliqués dans les marges).

![w2 + b1B1 : course étendue et menus natifs ; w1 étend aussi les menus](img/bso/w-scenes-mixtes.svg)

| Recommandé (`w2` + `b1B1`) | `w1` (toutes scènes) |
|---|---|
| `w2s0W1609S0i0I0o1p1b1B1c2C3m0` — course/titre en 16:9, coins hauts remplis ; menus natifs (marges backdrop). | `w1s0W1609S0i0I0o1p1b1B1c2C3m0` — course remplie, mais menus aussi étendus (cadre/véhicules dupliqués). |

Pour *F-Zero* (Europe `[b1]`), la recette testée en course, en virage, sur
l'écran titre et les menus est donc simplement :

```text
w2s0W1609S0i0I0o1p1b1B1c2C3m0
```

Le centre 256×224 reste identique au 4:3 (0 pixel de différence) et aucune
ligne de marge entièrement noire n'apparaît en course ou en virage. En mode
`w2`, les cartes 64 tuiles **statiques** des lignes non-Mode 7 d'une trame
Mode 7 mixte rebouclent comme le matériel (évite un rectangle noir quand le
défilement dépasse la carte) ; les scènes 2D streamées en `w1` restent
fail-closed hors carte (voir [PATTERNS-WIDESCREEN.md](PATTERNS-WIDESCREEN.md)).

---

## `W` — largeur et ratio

- `W ≤ 200` : nombre de **colonnes ajoutées par côté** (arrondi au multiple de
  8 inférieur ; `+0,5` avant troncature si `o` ou `p` est actif). `W=0` ou
  marge nulle → rendu natif.
- `W > 200` : ratio décimal `WWWH` où `W/100` est le numérateur et `W%100` le
  dénominateur (`1609` = 16:9, `201` = 2:1, `2109` = 21:9). La largeur est
  calculée depuis une hauteur de référence de 216 (`o0`) ou 224 (`o1`)
  lignes, corrigée du PAR 8:7 si `p1`, puis convertie en marge (multiple de
  8, plafond 128 colonnes → 512×224 max en basse résolution).

![W=0, W=48, W=64, W=128](img/bso/W-largeur.svg)

| Désactivé (`W=0`) | Activé (`W=48`, défaut 16:9) |
|---|---|
| `w1s0W0b3B3c0C0…` → sortie **256×224**, aucune marge. | `w1s0W48b3B3c0C0…` → sortie **352×224** : centre 256 px + 48 px de chaque côté. |

Autres exemples : `W64` → **384×224**, `W96` → **448×224**, `W128` →
**512×224** (maximum). Le **centre 256×224 reste strictement identique** ;
seules les marges changent de largeur. Pour un ratio, préférer `W1609` + `o1`
+ `p1` (→ marge 48, 352×224) ; voir aussi [`o`/`p`](#o--p--overscan-et-par-87).

---

## `s` — sprites dans les marges

- `0` **safe** (défaut) : un sprite à cheval sur la bordure native 256 px peut
  déborder dans la marge ; un sprite entièrement en marge n'est pas rendu.
- `1` **unsafe** : tous les sprites OAM sont rendus, y compris entièrement en
  marge.
- `2` **clip** : tous les sprites sont coupés aux bords de la zone native.

![s0 safe / s1 unsafe / s2 clip](img/bso/s-sprites.svg)

| Désactivé (`s0`, safe) | Activé (`s1`, unsafe) |
|---|---|
| `w1s0W48b3B3c0C0…` — sprite A (à cheval) déborde à droite ; sprite B (100 % en marge) invisible. | `w1s1W48b3B3c0C0…` — sprite A déborde et sprite B est rendu en marge. |
| `w1s0W48b3B3c0C0…` | `w1s2W48b3B3c0C0…` — sprite A est **coupé** net au bord natif, sprite B reste absent. |

Note : le format BSO n'a pas de valeur « aucun sprite » ; `s2` est le
comportement de découpe aux bords natifs. Les X OAM sont sur 9 bits
(zone visible `-48..+303` pour `W48`).

---

## `b` / `B` / `c` / `C` — politiques des couches BG

Une clé par couche : `b` = BG1, `B` = BG2, `c` = BG3, `C` = BG4. En `w1` sur
les modes 0–6 (en Mode 7, `bg[]` est ignoré : toujours étendu).

| Valeur | Nom | Effet |
|---:|---|---|
| `0` | off | la couche n'est pas étendue dans les marges |
| `1` | on | étendue en permanence (même à scroll nul) |
| `2` | auto H+V | étendue sauf si tuiles 8×8 avec `hscroll = 0` **et** `vscroll = 0` (HUD/écran fixe) |
| `3` | auto H | étendue sauf si tuiles 8×8 avec `hscroll = 0` |
| `10` | crop | pas étendue et retire les 8 px extrêmes gauche/droite de la couche dans le centre |
| `11` | cropAuto | comme `crop`, mais retire seulement les pixels noirs des zones de crop (et la suite de noirs amorcée à gauche) |
| `20` | disable | retire complètement la couche, y compris dans le centre (ex. HUD superposé) |
| `1000+N` | afterLine | étendue uniquement pour les lignes `y ≥ N` (bas de l'écran) |
| `2000+N` | beforeLine | étendue uniquement pour les lignes `y < N` (haut de l'écran) |

![b3 auto H vs b1 on, c0 off vs c20 disable](img/bso/bg-politiques.svg)

| Situation | Désactivé / natif | Activé / étendu |
|---|---|---|
| BG 64 tuiles, `hscroll = 0` | `b3B3` (auto H) : BG1/BG2 restent natifs, marges = backdrop. | `b1B1` (on) : BG1/BG2 étendus même à scroll nul (à réserver aux couches prévues pour ça). |
| BG 64 tuiles, `hscroll ≠ 0` | `b0B0` (off) : aucune extension, marges = backdrop. | `b3B3` (auto H) : extension dans les marges, HUD/écrans fixes protégés. |
| HUD BG3 32×32 | `c0` (off) : HUD dans le centre natif, jamais dans les marges. | `c20` (disable) : HUD retiré **aussi du centre** (à n'utiliser que si la couche est un overlay à supprimer). |
| Bords noirs d'une couche | `b1` : la couche étendue inclut ses 8 px de bord. | `b10` : couche non étendue + 8 px extrêmes retirés ; `b11` : seuls les pixels noirs de ces zones sont retirés. |
| Split vertical | `b1` : extension sur toute la hauteur. | `b1200` : extension seulement à partir de la ligne 200 ; `b2200` : seulement avant la ligne 200. |

![Valeurs BG : Off, On, Auto H+V, Crop, CropAuto, Disable](img/bso/bg-valeurs.svg)

![AfterLine(N) et BeforeLine(N) : extension limitée en bas ou en haut](img/bso/bg-lignes.svg)

**Exemple profil 2D BG 64 tuiles** :
`w1s0W48S0i1I128o0p0b3B3c0C0m0` → BG1/BG2 en `auto H` (étendues quand la
caméra défile), BG3 (HUD) et BG4 laissées natives (`0`).

**Exemple de seuils par ligne** : `b1040` (AfterLine 40) étend BG1 seulement
pour `y ≥ 40`, `b2040` (BeforeLine 40) seulement pour `y < 40` ; l'éditeur
graphique cycle aussi les seuils standard 40/80/120/160/200 (après ligne /
avant ligne) et conserve toute valeur personnalisée tant qu'on ne modifie
pas la ligne.

---

## `i` — fenêtres dans les marges (ignore-window)

Dans le **centre** 256 px, les fenêtres (BG, OBJ, color math) restent
toujours natives. `i` contrôle leur évaluation sur les **pixels des marges**
uniquement :

- `0` **none** : aucun masque ignoré ; en marge, la fenêtre est évaluée comme
  le pixel natif le plus proche (bord 0/255, ou `S2` si actif).
- `1` **outside** (défaut) : les masques de logique `outside` (CGWSEL = 2)
  sont ignorés dans les marges (évalués au repli `I`).
- `2` **outside&always** : ignore aussi les masques `always` (CGWSEL = 0).
- `3` **all** : tous les masques fenêtre sont ignorés dans les marges.

![i0 none / i1 outside / i2 outside&always / i3 all](img/bso/i-fenetres.svg)

| Désactivé (`i0`, aucun ignore) | Activé (`i1`, outside ignoré) |
|---|---|
| `w1s0W48…i0I128…` — le masque « outside » s'applique aussi aux marges (ici assombries en dehors de la fenêtre). | `w1s0W48…i1I128…` — le centre garde la fenêtre native, mais les marges ignorent le masque « outside » (plus d'assombrissement en marge). |
| Même scène avec un masque `always` : `i1` ne l'ignore pas. | `i2` (outside&always) l'ignore aussi ; `i3` ignore tous les types de masques. |

Sans fenêtre active dans la scène (ex. scène *Aladdin* profil C4), `i`/`I`/`S`
sont sans effet mesurable.

---

## `I` — coordonnée x de repli

Quand une fenêtre est **ignorée dans les marges** (selon `i`), elle est
évaluée en un point de référence `x = I` dans la zone native, au lieu du
pixel virtuel de marge. `I` vaut `0..255` (`> 255` → `128`), défaut `128`
(centre de l'écran).

![I=40 vs I=128 pour une fenêtre native [96..160]](img/bso/I-S-fenetres.svg)

| Désactivé / repli éloigné (`I=40`) | Activé / repli centre (`I=128`, défaut) |
|---|---|
| `w1…i1I40…` — une marge ignorée est évaluée à `x=40`, **hors** de la fenêtre `[96..160]` : le masque est donc considéré comme actif/non-actif selon ce point. | `w1…i1I128…` — la marge est évaluée au centre `x=128`, **dans** la fenêtre : le comportement correspond à l'intérieur de la fenêtre. |

À régler selon la fenêtre que le jeu utilise : `I=128` convient aux fenêtres
centrées ; mettre `I` dans la zone où le jeu applique normalement l'effet
souhaité si la fenêtre est décalée.

---

## `S` — stretch windowing (`S2`)

`S2` active la transformation des bornes de fenêtre `f(x) = 2x − 128` :
une fenêtre native `[L, R]` devient `[2L−128, 2R−128]` dans l'espace virtuel
élargi. Cela permet à un patch de jeu d'étirer ses fenêtres sur la largeur
wide ; sans adaptation côté jeu, la fenêtre peut être décalée.

![S0 natif vs S2 fenêtre étirée](img/bso/I-S-fenetres.svg)

| Désactivé (`S0`) | Activé (`S2`) |
|---|---|
| `w1s0W48…S0…` — fenêtre native `[96..160]` (64 px de large, centrée). | `w1s0W48…S2…` — la même fenêtre `[96..160]` devient `[64..192]` (128 px, centrée et deux fois plus large). |

Toute valeur autre que `2` désactive le stretch. En 4:3 (marge 0), les bornes
restent natives.

---

## `o` / `p` — overscan et PAR 8:7

- `o` **overscan** : `1` = 224 lignes actives affichées (pas de recadrage),
  `0` = 216 lignes affichées (4 lignes recadrées en haut et en bas, défaut
  bsnes-hd). Entre dans le calcul de marge des ratios `W > 200` (et dans
  l'arrondi `+0,5` des largeurs non multiples de 8).
- `p` **PAR 8:7** : `1` = correction d'aspect des pixels SNES (8:7), `0` =
  pixels carrés. Entre aussi dans le calcul des ratios `W > 200`.

![o0/o1 × p0/p1 pour W1609](img/bso/o-p-overscan-par.svg)

Exemple concret pour `W1609` (ratio 16:9) :

| `o` | `p` | Marge calculée | Largeur affichée |
|---:|---:|---:|---:|
| `0` | `0` | 64 | 384×224 |
| `1` | `0` | 72 | 400×224 |
| `0` | `1` | 40 | 336×224 |
| `1` | `1` | **48** | **352×224** (16:9 SnesLab, défaut recommandé) |

| Désactivé (`o0` / `p0`) | Activé (`o1` / `p1`) |
|---|---|
| `w1W1609o0p0…` → marge 64, 384 px de large. | `w1W1609o1p1…` → marge 48, 352 px de large (16:9). |
| `w1W1609o0p0…` → 384 px. | `w1W1609o0p1…` → 336 px (PAR pris en compte). |

**Effet dans sfcrecomp** :

- dans le **calcul de marge** (tableau ci-dessus, et arrondi des valeurs
  `W ≤ 200` : ex. `W52` → marge 48 sans `o`/`p`, 56 avec `o1` ou `p1`) ;
- à l'**affichage** (frontend SDL3, quand un `.bso` est chargé) :
  `o=0` recadre 4 lignes en haut et 4 en bas de la zone active (216 lignes
  visibles au lieu de 224 ; 231 au lieu de 239 si le jeu active `SETINI.2`),
  `o=1` conserve toutes les lignes actives ; `p=1` applique le PAR 8:7
  (étirement horizontal) au ratio affiché, `p=0` laisse des pixels carrés.
  En mode `16:9`, l'image remplit le canvas si son ratio est à moins de 2,5 %
  du 16:9 (arrondi au multiple de 8 colonnes) et ajoute sinon des bandes
  centrées pour respecter le ratio demandé (ex. `W2109` = 21:9) ; en mode
  `4:3`, l'image est ajustée dans le cadre 4:3 ; en mode `NATIF`, les pixels
  sont toujours carrés (`p` ignoré). Sans `.bso`, le cadrage historique est
  conservé ;
- le **framebuffer headless** (`--dump-frame`, hashes, comparaisons pixel à
  pixel) n'est jamais recadré par `o`/`p` : seules les dimensions calculées
  depuis `W` changent, donc les hashes 4:3 restent bit-identiques.

![Effet d'affichage de o et p : canvas 16:9, bandes latérales, cadre 4:3](img/bso/affichage-o-p.svg)

---

## `m` — marqueur de debug des marges

Sert à visualiser les marges pendant la mise au point d'un profil ; ne pas
laisser actif pour un rendu final.

- `0` : off.
- `1..10` : **lignes** pointillées aux colonnes adjacentes à la zone native
  (`marge−1` et `marge+256`), alternance toutes les 4 lignes ; la valeur est
  l'alpha `1..10`.
- `11..20` : **assombrit toutes les marges** ; l'alpha est `valeur − 10`
  (`11` = alpha 1 … `20` = alpha 10).
- Mélange : `(canal × alpha + b) / (alpha + 1)` avec `b = 0` ou `255` pour les
  lignes, `b = 0` pour l'assombrissement. Jamais appliqué en 4:3, ni en mode
  `w2` hors scène Mode 7.

![m0 off / m5 lignes / m15 assombri](img/bso/m-marqueur.svg)

![Variation de l'alpha du marqueur : m1, m10, m11, m20](img/bso/marqueur-alphas.svg)

| Désactivé (`m0`) | Activé (`m5` lignes) | Activé (`m15` assombri) |
|---|---|---|
| `w1s0W48…m0` — rendu normal. | `w1s0W48…m5` — lignes pointillées aux frontières du centre. | `w1s0W48…m15` — marges assombries (alpha 5), centre inchangé. |

---

## `%` — commentaires et syntaxe

- Un `%` bascule l'état « commentaire » jusqu'au `%` suivant : tout ce qui
  est entre deux `%` est ignoré (utile pour annoter un fichier `.bso` :
  `% profil Aladdin % w1s0W48…`).
- L'ordre des clés est libre ; une lettre inconnue est ignorée avec un
  avertissement en CLI (parité bsnes-hd). Un nombre sans lettre est ignoré.
- Le parseur accepte aussi les espaces et les `:` entre lettre et nombre
  (`w : 1 W : 48`), comme les fichiers bsnes-hd.

Exemple complet commenté :

```text
% Profil 2D BG 64 tuiles (Aladdin, scene souk) %
% w1 = toutes scenes, BG1/BG2 auto H, BG3 HUD natif %
w1s0W48S0i1I128o0p0b3B3c0C0m0
```

Profil *Aladdin* : `w1s0W48...o0p0...` (pixels carrés, 216 lignes) ; pour
un remplissage 16:9 sans bandes, utiliser `W1609 o1 p1` (même marge 48,
352×224) ou `p1`/`o1` selon le rendu voulu.

Pour tester un fichier :

```sh
sfcrecomp run --widescreen --bso mon_profil.bso rom.sfc
```

ou dans la bibliothèque : sélectionner la ROM → `E` (onglet Écran large) → régler
les lignes aux flèches → `Entrée` pour écrire le `.bso` canonique. Voir aussi
[PATTERNS-WIDESCREEN.md](PATTERNS-WIDESCREEN.md) pour les patterns P1–P16 et
[OUTILS-AUTEUR.md](OUTILS-AUTEUR.md) pour les scripts d'entrées et captures.

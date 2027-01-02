# Coprocesseurs NEC DSP-1/2/3/4

Les cartouches DSP embarquent un NEC µPD77C25 ; seul le firmware change d'une
puce à l'autre. sfcrecomp propose deux moteurs :

| Moteur | Condition | Précision | Puces |
|---|---|---|---|
| µPD77C25 (`necdsp.rs`) | firmware fourni par l'utilisateur | exécute le vrai programme | DSP-1/1B, DSP-2, DSP-3, DSP-4 |
| HLE ([DSP1.md](DSP1.md)) | aucun firmware | calculs identiques au DSP-1B, réponses immédiates | DSP-1 seulement |

Les jeux DSP-1 (*Super Mario Kart*, *Pilotwings*…) fonctionnent donc sans
firmware ; les jeux DSP-2/3/4 en exigent un. Le programme affiche le moteur
retenu au lancement.

## Installer les firmwares

Aucun firmware n'est fourni, téléchargé ni versionné. Déposer ses propres dumps
(non compressés) dans :

- `SFCRECOMP_FIRMWARE_DIR` si la variable est définie ;
- sinon `firmware/` à côté de `settings.conf`, soit
  `~/.config/sfcrecomp/firmware/` sous Linux.

Format : fichier combiné de 8192 octets (2048 instructions de 24 bits puis 1024
mots de 16 bits, little-endian), extension `.rom` ou `.bin`. Le nom est comparé
sans casse ni ponctuation et doit commencer par `dsp1b`, `dsp1`, `dsp2`, `dsp3`
ou `dsp4` : `dsp1b.rom` et `DSP1 B (World).bin` conviennent. Le DSP-1B est
préféré au DSP-1, dont il corrige des erreurs. Un fichier de mauvaise taille est
signalé et ignoré.

## Détection

Le header indique « DSP » sans préciser lequel. Le titre interne distingue
DSP-2 (*Dungeon Master*), DSP-3 (*SD Gundam GX*) et DSP-4 (*Top Gear 3000*,
*The Planet's Champ TG3000*) ; les autres cartouches utilisent un DSP-1. Les
ports DR/SR sont décrits dans [DSP1.md](DSP1.md#2-mappings-mémoire-exposés).

## Exécution

- Une instruction par cycle à 7,6 MHz. La puce est rattrapée à chaque accès de
  la console, à partir de l'horloge master : résultat déterministe, identique
  pour l'interpréteur et le recompilé.
- L'attente de l'hôte (`JRQM` sur elle-même) est sautée d'un coup, ce qui est
  strictement équivalent.
- La liaison série et le DMA de la puce ne sont pas câblés sur ces cartouches et
  ne sont pas émulés.

## Save states

Le save state enregistre le moteur et l'état complet de la puce, sans le
firmware. Un état créé avec firmware exige un firmware au chargement, et
inversement.

## Validation (2027-01-02, locale)

Images identiques à MesenCE sur 600 frames sans entrées pour 11 jeux sur 11 :
neuf DSP-1, *Dungeon Master* (DSP-2) et *Top Gear 3000* (DSP-4). Quatre d'entre
eux, avec entrées manette, sont identiques entre interpréteur et recompilé
(vidéo, audio, état final). Le DSP-3 n'a pas été essayé, faute de firmware.

En CI, `necdsp::tests` et `state::tests` emploient un petit programme
synthétique, sans contenu propriétaire.

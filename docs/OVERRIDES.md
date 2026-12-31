# Overrides et hooks par jeu (M5-C2)

*Framework d'overrides déclaratifs sur le C généré — 2026-12-31.*

Le recompilateur produit du C11 par blocs (`bank_XX_N.c`, `dispatch.c`). Pour
adapter un jeu au widescreen (élargissement des culls/spawns, bit 9 de l'OAM,
fenêtres HDMA, HUD, etc.) sans modifier la ROM ni le cœur, un **profil
d'overrides JSON** injecte des règles C sur le texte généré. Les règles sont
liées à la ROM, au codegen et à l'ABI, journalisées par des marqueurs, et
peuvent être coupées à l'exécution sans recompiler.

## Utilisation

```sh
# Découverte automatique : <rom>.overrides.json ou <rom.sfc>.overrides.json
sfcrecomp recompile rom.sfc -o build/game

# Profil explicite, ou désactivation de la découverte
sfcrecomp recompile --overrides profil.json rom.sfc -o build/game
sfcrecomp recompile --no-overrides rom.sfc -o build/game
```

La compilation échoue proprement (fail-loud) si le profil ne correspond pas à
la ROM, si une ancre est absente ou ambiguë, si le format/codegen/ABI diffère,
ou si une règle cible un fichier hors du projet. Le manifeste
(`manifest.json`) enregistre un résumé du profil (`profile_id`,
`profile_sha256`, versions, fonctionnalités, règles appliquées) et le runtime
refuse un projet dont la bibliothèque n'exporte pas le support d'overrides.

## Format du profil

Exemple (les ancres réelles sont dans `bank_XX_N.c` généré, jamais dans le
dépôt) :

```json
{
  "format_version": 1,
  "codegen_version": 1,
  "abi_version": 3,
  "id": "mon-jeu-wide",
  "description": "exemple de profil",
  "rom": {
    "fnv1a64": "0123456789abcdef",
    "len": 524288,
    "sha256": "…64 chiffres hex…"
  },
  "features": ["cull", "spawn", "oam"],
  "helpers": "static uint16_t ws_cull_limit(uint16_t base) { return (uint16_t)(base + sfc_ws_extra()); }",
  "rules": [
    {
      "id": "cull-droite",
      "feature": "cull",
      "kind": "replace",
      "file": "bank_00_0.c",
      "anchor": "    sfc_exec_readop(cpu, rt, SFC_OP_CMP, SFC_MODE_IMM);",
      "replacement": "sfc_exec_readop(cpu, rt, SFC_OP_CMP, SFC_MODE_IMM);\nif (sfc_ws_extra() >= 8u) { cpu->a = (uint16_t)(cpu->a + sfc_ws_extra()); }"
    }
  ]
}
```

- `rom.fnv1a64` (obligatoire, 16 hex) et `rom.len` / `rom.sha256`
  (optionnels) portent sur la **ROM interne** : sans en-tête copier de 512
  octets, après application éventuelle d'un patch IPS/BPS. Le hash FNV est
  celui du manifeste (`rom_fnv1a64`).
- `format_version` = 1, `codegen_version` = 1, `abi_version` = 3 (constantes
  `FORMAT_VERSION`, `CODEGEN_VERSION`, `ABI_VERSION`). Toute divergence est
  refusée.
- `features` : au plus 32 noms uniques `[A-Za-z0-9_.-]` ; chaque règle
  référence une fonctionnalité. Les noms doivent produire des variables
  d'environnement distinctes (`a-b` et `a_b` entrent en collision → refus).
- `helpers` : code C optionnel inséré dans `sfc_overrides.h` (avant les
  banks) pour factoriser les hooks ; il ne doit pas contenir de marqueur
  réservé.
- `rules` : au moins une règle ; `id` unique ; `file` est un nom simple de
  fichier `.c` à la racine du projet.
  - `insert_before` / `insert_after` : insère `code` autour de l'ancre
    (l'ancre doit apparaître **exactement une fois** dans le fichier).
  - `replace` : remplace l'ancre par `replacement` si la fonctionnalité est
    active, et conserve **le texte d'origine dans la branche `else`** (repli
    natif exact quand le hook est coupé).
- L'ancre est un motif texte exact du C généré (commentaire d'instruction
  `/* 008021: 29 And Imm */` + ligne d'appel) ; il peut être multiligne. Les
  commentaires d'instruction du codegen sont stables pour `codegen_version`
  donnée.

## Portes de scène (`gates`)

Un profil peut conditionner une fonctionnalité à l'état du jeu (WRAM ou mode BG
du PPU), évalué **côté runtime Rust** une fois par frame — sans lecture bus
depuis le C (donc sans consommer de cycles ni synchroniser le PPU, P16).
Une fonctionnalité avec porte est **fail-closed** : elle reste coupée tant que
toutes les conditions ne sont pas vraies.

```json
"features": ["cull"],
"gates": [
  {
    "feature": "cull",
    "all": [
      { "kind": "wram8", "addr": "7E0010", "op": "eq", "value": 2 },
      { "kind": "bg_mode", "op": "eq", "value": 1 }
    ]
  }
]
```

- `all` : liste non vide de conditions combinées en ET ; une seule porte par
  fonctionnalité (les fonctionnalités sans porte restent pilotées par les
  kill-switches env).
- Conditions disponibles :
  - `{ "kind": "wram8", "addr": "7E0010", "op": "eq|ne|lt|le|gt|ge", "value": u8 }` ;
  - `{ "kind": "wram16", "addr": "7E2000", "op": "...", "value": u16 }`
    (little-endian) ;
  - `{ "kind": "bg_mode", "op": "...", "value": 0..7 }` (compare `BGMODE & 7` ;
    l'alias historique `bgmode` reste accepté à la lecture, la sérialisation
    utilise `bg_mode`).
- `addr` accepte `7E0010`, `$7E:0010`, `0x7E0010` (banques `$7E`/`$7F`,
  couvrant les 128 Ko de WRAM) ou un offset hexadécimal 4 chiffres
  (`0010` = `$7E:0010`). Une adresse hors bornes, un `wram16` à cheval sur la
  fin, un mode BG > 7, une porte vide ou dupliquée, ou une fonctionnalité
  inconnue font échouer la validation du profil (fail-loud).
- Priorité runtime : `mask = base_env_mask` puis, pour chaque porte fausse,
  le bit de sa fonctionnalité est effacé. Un kill-switch
  `SFCRECOMP_WS_<FEATURE>=0` (ou `SFCRECOMP_WS=0`) reste donc prioritaire :
  il coupe la fonctionnalité même si la porte est vraie.
- Les portes sont recopiées dans `manifest.json` (`overrides.gates`) ; le
  runtime les compile au chargement (erreur explicite si le manifeste est
  incohérent) et réévalue le masque au premier pas compilé de chaque frame.
  Un changement de scène/mode est donc pris en compte à la frame suivante.
- Limite actuelle : conditions sur WRAM 8/16 bits et mode BG uniquement ; pas
  encore de conditions sur registres PPU (HOFS/TM/HDMA) ni de portes par
  ligne de scanline.

## Mécanique d'injection et garanties

Chaque règle produit un bloc encadré :

```c
    /* SFC_OVERRIDE_BEGIN:mon-jeu-wide:cull-droite */
    if (sfc_override_feature(0u)) {
        /* code ou replacement, indenté */
    }
    /* SFC_OVERRIDE_END:mon-jeu-wide:cull-droite */
```

- **Idempotence** : réappliquer le même profil sur un projet déjà traité
  détecte les marqueurs `BEGIN`/`END` et ne réécrit rien
  (`already_applied = true`). Des marqueurs incohérents (début sans fin) ou
  un autre profil déjà présent dans le projet → erreur, jamais de mélange
  silencieux.
- **Validation transactionnelle** : toutes les règles et l'en-tête sont
  calculés en mémoire avant écriture ; une erreur laisse le projet intact.
  Les écritures sont atomiques (fichier temporaire + remplacement).
- **Versionné** : le manifeste et `sfc_generated.h`
  (`SFC_CODEGEN_VERSION`) exposent la version du codegen ; le runtime vérifie
  `format_version`, `abi_version`, `codegen_version` et l'ABI exportée.
- **Marge 0 bit-identique** : les helpers `sfc_ws_extra()` et
  `sfc_override_feature(bit)` sont disponibles dans chaque snippet. Avec
  `SFCRECOMP_WS_MARGIN=0` (défaut), `sfc_ws_extra()` vaut 0 ; un hook écrit
  comme `if (sfc_ws_extra() >= 8u) { … }` ou via une expression qui se réduit
  à la constante native laisse le comportement 4:3 strictement inchangé. Un
  `replace` dont la branche `else` est l'ancre d'origine garantit le repli
  natif même feature active mais marge nulle.
- **Kill-switches runtime (P14)** : `sfc_set_override_flags(mask)` est appelé
  par le runtime au chargement. Variables reconnues (valeurs `0`, `false`,
  `off`, `no`, `disabled` désactivent) :
  - `SFCRECOMP_WS=0` ou `SFCRECOMP_OVERRIDES=0` : coupe tous les hooks ;
  - `SFCRECOMP_WS_<FEATURE>=0` : coupe une fonctionnalité (nom normalisé en
    majuscules, caractères non alphanumériques → `_`, ex. `spawn-test` →
    `SFCRECOMP_WS_SPAWN_TEST`).
- **Marge horizontale** : `sfc_set_wide_margin(N)` (borné à 128) est exposé
  par la bibliothèque. Par défaut le runtime la synchronise sur la géométrie
  réelle de la trame PPU (`Ppu::frame_margin()`, M5-A2) : 0 en 4:3 strict,
  `WidescreenConfig::margin()` quand le widescreen est actif (`--widescreen`,
  aspect GUI, `.bso`). `SFCRECOMP_WS_MARGIN=N` (entier `0..=128`, valeur
  invalide → erreur explicite) fige une marge d'auteur/de test et court-circuite
  la synchronisation automatique ; sans cette variable, chaque changement de
  marge PPU est répercuté dans le C avant le pas compilé suivant.

## API runtime exportée par la bibliothèque générée

Toujours présents (additif, ABI v3 inchangée) :

- `sfc_set_override_flags(uint32_t)` / `sfc_get_override_flags(void)` ;
- `sfc_set_wide_margin(uint32_t)` / `sfc_get_wide_margin(void)` ;
- côté C : `sfc_override_feature(unsigned bit)`, `sfc_ws_extra()` ;
- côté Rust : `sfcrecomp_recomp::OverrideProfile`,
  `apply_overrides_to_project`, `recompile_cart_with_profile`,
  `recompile_cart_with_overrides`, `discover_override_profile`.

En mode `SFCRECOMP_RECOMP_STATS=1`, le runtime affiche le profil appliqué, le
masque de fonctionnalités et la marge (fixe par env ou synchronisée PPU).

## Limites et suite (M5-C)

- Les portes de scène sont évaluées par frame (WRAM 8/16 bits, mode BG) ; les
  conditions sur registres PPU avancés et par ligne restent à faire.
- Les ancres sont textuelles pour l'instant ; l'import WLA-DX `.sym` et la
  cartographie symbole → bloc C sont disponibles via `recompile --sym`
  (`symbols.json`, voir [OUTILS-AUTEUR.md](OUTILS-AUTEUR.md)), mais les règles
  ne référencent pas encore un symbole par son nom.
- La marge des hooks est synchronisée sur `Ppu::frame_margin()` (A2) ; il
  reste à intégrer l'édition graphique des profils, les gates de scène et les
  réglages par jeu dans l'UI (UI-2).
- Les hooks sont du C local de confiance : un profil commercial n'est pas
  versionné dans le dépôt (règle zéro ROM/patch/hash tiers non licencié) ; on
  versionne le framework, les tests synthétiques et la documentation des
  patterns P1–P16.
- Validation CI : profil synthétique sur ROM LoROM de test — marge 0 et
  kill-switch donnent des hashes identiques à l'interpréteur, marge 48 avec
  hook actif change le rendu, `replace` conserve le `else` natif, réapplication
  idempotente, hash/version/ancre erronés rejetés.

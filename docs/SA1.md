# SA-1

Le SA-1 ajoute à la cartouche un second 65816 à 10,74 MHz, 2 Kio d'I-RAM, un
Super MMC (ROM jusqu'à 8 Mio), des circuits de calcul, de DMA et de conversion
de tuiles. *Super Mario RPG*, *Kirby Super Star* et une trentaine d'autres titres
l'utilisent. Le code est dans `crates/sfcrecomp-core/src/sa1.rs`. Aucun firmware
n'est nécessaire : la puce n'a pas de programme interne.

L'implémentation suit la documentation publique (fullsnes, SnesLab). Les détails
de vitesse viennent de mesures sur MesenCE, utilisé comme boîte noire.

## Détection

Type de cartouche `$3x` et mode mémoire `$23`. Une cartouche de type `$32`,
comme certaines démos, est donc reconnue, alors que MesenCE l'exécute sans SA-1.

## Exécution

`Sa1::run_until` rattrape l'horloge master à chaque avance du bus principal, une
instruction entière à la fois. Le 65816 est le même interpréteur que celui de la
console (`Cpu`), branché sur la vue mémoire du SA-1 (`Sa1Bus`). L'IRQ vers le
SNES est recalculée après chaque exécution et chaque écriture de registre.

## Partage des mémoires

Un accès du SA-1 coûte un cycle, soit deux clocks master. Un supplément dépend
de la mémoire visée par son accès **précédent** et de celle que le SNES occupe :

| Mémoire précédente | Sans conflit | Le SNES occupe la même mémoire |
|---|---|---|
| ROM | 0 | +1 |
| I-RAM | 0 | +1, ou +2 si le cycle en cours du SNES dure 6 clocks |
| BW-RAM | +1 | +3 |

La mémoire occupée par le SNES change quand la donnée transite, et reste occupée
pendant ses cycles internes. Les cycles internes du SA-1 coûtent toujours un
cycle.

Les sauts coûtent aussi un supplément :

| Saut | Supplément |
|---|---|
| Branchement pris, `BRA`, `BRL`, `JMP abs` | 1 cycle vers une adresse impaire |
| `JSR`, `RTS`, `RTI`, `JSL`, `RTL`, `JML`, sauts indirects | 1 cycle, 2 si le SNES occupe la ROM |

Le supplément de `RTI` est supposé égal à celui de `RTS`, il n'a pas été mesuré.

## Recompilation

Le code du SNES est recompilé avec les banques de mise sous tension du Super MMC
(1 Mio par zone). Avant chaque bloc, le runtime vérifie que la banque d'exécution
montre toujours cette ROM (`Bus::recomp_bank_valid`) ; sinon il interprète. Une
écriture dans `$2220-$2223` fait aussi sortir du bloc en cours à l'instruction
suivante. Le programme du SA-1 lui-même reste interprété.

## Validation

- Tests synthétiques dans `sa1.rs` : banques, calculs, bits de longueur variable,
  conversions de tuiles, DMA, protections, timer, interruptions, coûts du bus,
  console complète avec save state.
- 39 ROMs locales comparées à MesenCE sans entrées : 37 identiques sur 600
  images, 35 sur 1 800.
- Interpréteur et recompilé identiques (images, audio, save state finale) sur
  cinq ROMs, 1 500 images avec entrées manette.

Écarts connus avec MesenCE :

- une démo de type `$32`, que MesenCE n'exécute pas comme un SA-1 ;
- *Super Mario RPG* (J et U) : une animation de l'introduction avance une image
  plus tôt ou plus tard, puis les deux se resynchronisent ;
- un titre change le défilement au milieu d'une ligne, à 8 pixels près, sur
  quelques images.

## Limites

- Les calculs et la conversion de tuiles sont instantanés ; la puce met quelques
  cycles.
- Un DMA du SA-1 arrête son 65816 et ignore les conflits avec le SNES.

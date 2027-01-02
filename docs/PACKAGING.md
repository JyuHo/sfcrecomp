# Packaging et releases

*Paquets Linux/Windows reproductibles depuis les sources et workflow GitHub
Actions — 2027-01-01.*

Le dépôt ne contient aucune ROM, aucun firmware ni asset commercial : les
paquets ne contiennent que le binaire `sfcrecomp`, la licence MIT, les
licences des polices embarquées (`licences/`), le README et la documentation
`docs/`.

## Prérequis

- Rust stable ≥ 1.85 (`cargo`, `rustfmt`, `clippy`) ;
- Linux : `bash`, `tar`, `sha256sum` (coreutils) ;
- Windows : PowerShell 7 (`pwsh`) pour le script de paquet ;
- aucune bibliothèque de développement SDL3 n'est nécessaire à la
  compilation : le frontend charge `libSDL3.so.0` / `SDL3.dll` dynamiquement à
  l'exécution (mode headless : aucune dépendance SDL).

## Construction manuelle

```sh
cargo build --release -p sfcrecomp-cli --locked
./target/release/sfcrecomp --version
./target/release/sfcrecomp --help
```

## Scripts de paquet

### Linux

```sh
# Construit target/release puis dist/sfcrecomp-<version>-linux-x86_64.tar.gz
./scripts/package-release.sh

# Sortie personnalisée, cible libre, build déjà effectué
SKIP_BUILD=1 TARGET=linux-x86_64 OUT_DIR=/tmp/dist ./scripts/package-release.sh
```

Le script produit :

- `dist/sfcrecomp-<version>-<target>.tar.gz` contenant
  `sfcrecomp`, `README.md`, `LICENSE`, `licences/` et `docs/` ;
- `dist/sfcrecomp-<version>-<target>.tar.gz.sha256` (format `sha256sum`).

Vérification :

```sh
cd dist && sha256sum -c sfcrecomp-0.1.0-linux-x86_64.tar.gz.sha256
```

### Windows

```powershell
# Construit target\release puis dist\sfcrecomp-<version>-windows-x86_64.zip
pwsh -File scripts/package-release.ps1

# Sortie/cible personnalisées
$env:SKIP_BUILD = "1"
pwsh -File scripts/package-release.ps1 -OutDir D:\dist -Target windows-x86_64
```

Le script produit `dist\sfcrecomp-<version>-<target>.zip` (même contenu que le
paquet Linux, avec `sfcrecomp.exe`) et son `.sha256`.

## Workflow GitHub Actions

`.github/workflows/release.yml` :

- déclenchement manuel (`workflow_dispatch`) ou sur tag `v*` ;
- matrice `ubuntu-latest` / `windows-latest` : build release verrouillé
  (`--locked`), exécution du script de paquet, upload des artefacts
  `sfcrecomp-linux-x86_64` et `sfcrecomp-windows-x86_64` ;
- pour un tag `v*`, un job `release` télécharge les deux paquets et crée la
  GitHub Release avec `gh release create --generate-notes`.

Les tests unitaires/intégration restent couverts par `ci.yml` (Linux +
Windows/MSVC) sur chaque push.

## Exécution d'un paquet

```sh
tar -xzf sfcrecomp-<version>-linux-x86_64.tar.gz
cd sfcrecomp-<version>-linux-x86_64
./sfcrecomp --version
./sfcrecomp library /chemin/roms      # GUI : SDL3 + OpenGL (ou SDL_Renderer)
./sfcrecomp run --headless --frames 60 rom.sfc
```

- **SDL3** : requis pour la GUI et l'audio (bibliothèque système
  `libSDL3.so.0` / `SDL3.dll`), chargée dynamiquement ; absente, les commandes
  headless fonctionnent toujours.
- **OpenGL 3.3 core** : utilisé pour le rendu et les shaders `.glslp` si
  disponible ; sinon repli `SDL_Renderer` (ou forcer
  `SFCRECOMP_BACKEND=sdl`).
- **ROMs / profils / états** : fournis par l'utilisateur, jamais dans le
  paquet (`<rom>.bso`, `<rom>.cheats`, `library.conf`, etc. restent dans le
  dossier de configuration de l'utilisateur).

## Limites actuelles

- Pas de compilation croisée : chaque paquet est construit nativement sur son
  OS (le binaire Linux de CI est lié à la glibc d'`ubuntu-latest`).
- Pas encore de paquet macOS ni de SDL3 embarqué dans l'archive ; à traiter
  avec les finitions UI-4.
- Le workflow `release.yml` ne signe pas les binaires (pas de certificat de
  signature Windows).

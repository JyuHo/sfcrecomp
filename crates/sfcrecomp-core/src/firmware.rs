//! Recherche des firmwares de coprocesseurs fournis par l'utilisateur.
//!
//! Aucun firmware n'est embarqué ni téléchargé. Les fichiers sont cherchés par
//! nom dans `SFCRECOMP_FIRMWARE_DIR`, sinon dans `<config>/firmware/`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cartridge::{Cartridge, Coprocessor};
use crate::necdsp::NecFirmware;

/// Dossier par défaut : `SFCRECOMP_FIRMWARE_DIR`, puis `firmware/` à côté de
/// `settings.conf` (mêmes règles que le frontend).
pub fn default_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = var("SFCRECOMP_FIRMWARE_DIR") {
        return Some(dir);
    }
    let config = if let Some(file) = var("SFCRECOMP_CONFIG") {
        file.parent()?.to_path_buf()
    } else if let Some(dir) = var("XDG_CONFIG_HOME") {
        dir.join("sfcrecomp")
    } else if let Some(dir) = var("HOME") {
        dir.join(".config").join("sfcrecomp")
    } else {
        var("APPDATA")?.join("sfcrecomp")
    };
    Some(config.join("firmware"))
}

/// Préfixes de noms acceptés, par ordre de préférence. Le DSP-1B corrige des
/// erreurs du DSP-1 et le remplace dans tous les jeux.
fn name_prefixes(coprocessor: Coprocessor) -> &'static [&'static str] {
    match coprocessor {
        Coprocessor::None | Coprocessor::Sa1 => &[],
        Coprocessor::Dsp1 => &["dsp1b", "dsp1"],
        Coprocessor::Dsp2 => &["dsp2"],
        Coprocessor::Dsp3 => &["dsp3"],
        Coprocessor::Dsp4 => &["dsp4"],
    }
}

/// Cherche le firmware de `coprocessor` dans `dir`. Le nom est comparé sans
/// casse, espaces ni ponctuation (`dsp1b.rom`, `DSP1 B (World).bin`…).
pub fn find(dir: &Path, coprocessor: Coprocessor) -> Option<PathBuf> {
    let mut files: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rom") || e.eq_ignore_ascii_case("bin"))
        })
        .filter_map(|path| {
            let name: String = path
                .file_stem()?
                .to_str()?
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect();
            Some((name, path))
        })
        .collect();
    files.sort();
    name_prefixes(coprocessor).iter().find_map(|prefix| {
        files
            .iter()
            .find(|(name, _)| name.starts_with(prefix))
            .map(|(_, path)| path.clone())
    })
}

/// Copie dans `dir` le firmware choisi par l'utilisateur pour `coprocessor`,
/// après avoir vérifié sa taille. Un fichier déjà en place est remplacé.
pub fn install(source: &Path, dir: &Path, coprocessor: Coprocessor) -> Result<PathBuf, String> {
    let fail = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let prefix = name_prefixes(coprocessor)
        .first()
        .ok_or_else(|| format!("{coprocessor} n'utilise aucun firmware"))?;
    let bytes = fs::read(source).map_err(|e| fail(source, e))?;
    NecFirmware::from_bytes(&bytes)?;
    let target = find(dir, coprocessor).unwrap_or_else(|| dir.join(format!("{prefix}.rom")));
    fs::create_dir_all(dir).map_err(|e| fail(dir, e))?;
    fs::write(&target, bytes).map_err(|e| fail(&target, e))?;
    Ok(target)
}

/// Attache à la cartouche le firmware trouvé dans `dir`, s'il y en a un.
/// Renvoie son chemin ; un fichier trouvé mais invalide est une erreur.
pub fn attach_from(cart: &mut Cartridge, dir: &Path) -> Result<Option<PathBuf>, String> {
    let Some(path) = find(dir, cart.coprocessor) else {
        return Ok(None);
    };
    let firmware = fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| NecFirmware::from_bytes(&bytes))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    cart.firmware = Some(Arc::new(firmware));
    Ok(Some(path))
}

/// [`attach_from`] avec le dossier par défaut.
pub fn attach_default(cart: &mut Cartridge) -> Result<Option<PathBuf>, String> {
    if !cart.coprocessor.is_nec_dsp() {
        return Ok(None);
    }
    match default_dir() {
        Some(dir) => attach_from(cart, &dir),
        None => Ok(None),
    }
}

/// [`attach_default`] et message à afficher pour une cartouche DSP (`None` sans
/// coprocesseur). L'absence de firmware n'empêche pas le chargement.
pub fn attach_and_describe(cart: &mut Cartridge) -> Option<String> {
    let chip = cart.coprocessor;
    if !chip.is_nec_dsp() {
        return None;
    }
    let problem = match attach_default(cart) {
        Ok(Some(path)) => return Some(format!("{chip} : firmware {}", path.display())),
        Ok(None) => match default_dir() {
            Some(dir) => format!("aucun firmware dans {}", dir.display()),
            None => "aucun firmware".to_string(),
        },
        Err(e) => e,
    };
    let fallback = if chip == Coprocessor::Dsp1 {
        "émulation intégrée"
    } else {
        "jeu non jouable"
    };
    Some(format!("{chip} : {problem} ; {fallback}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_normalized_and_dsp1b_is_preferred() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_fw_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for name in [
            "dsp1.rom",
            "DSP1 B (World) (Enhancement Chip).bin",
            "DSP4 (World).bin",
            "dsp2.txt",
        ] {
            fs::write(dir.join(name), [0u8; 4]).unwrap();
        }
        let name = |c| find(&dir, c).map(|p| p.file_name().unwrap().to_str().unwrap().to_string());
        assert_eq!(
            name(Coprocessor::Dsp1).as_deref(),
            Some("DSP1 B (World) (Enhancement Chip).bin")
        );
        assert_eq!(name(Coprocessor::Dsp2), None);
        assert_eq!(name(Coprocessor::Dsp4).as_deref(), Some("DSP4 (World).bin"));
        assert_eq!(name(Coprocessor::None), None);
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn install_checks_the_size_and_replaces_the_file_in_use() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_fw_install_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (good, bad) = (dir.join("choisi.dat"), dir.join("court.dat"));
        fs::write(&good, [1u8; crate::necdsp::FIRMWARE_SIZE]).unwrap();
        fs::write(&bad, [1u8; 100]).unwrap();
        let target = dir.join("firmware");
        assert!(install(&bad, &target, Coprocessor::Dsp2).is_err());
        assert!(!target.exists());
        assert!(install(&good, &target, Coprocessor::Sa1).is_err());
        let path = install(&good, &target, Coprocessor::Dsp2).unwrap();
        assert_eq!(path, target.join("dsp2.rom"));
        assert_eq!(find(&target, Coprocessor::Dsp2), Some(path.clone()));
        fs::rename(&path, target.join("DSP2 (World).bin")).unwrap();
        let path = install(&good, &target, Coprocessor::Dsp2).unwrap();
        assert_eq!(path, target.join("DSP2 (World).bin"));
        fs::remove_dir_all(&dir).unwrap();
    }
}

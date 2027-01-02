//! Compilation du projet C généré en bibliothèque dynamique (GCC/Clang/MSVC).

use std::path::{Path, PathBuf};
use std::process::Command;

use sfcrecomp_core::cartridge::Cartridge;

use crate::codegen::{Manifest, generate_c};
use crate::overrides::{OverrideProfile, apply_overrides_to_project};

pub struct RecompileReport {
    pub manifest: Manifest,
    pub output_dir: PathBuf,
    pub library_path: PathBuf,
    pub compiler: String,
}

/// Niveau d'optimisation demandé au compilateur C.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptLevel {
    Light,
    #[default]
    Balanced,
    Strong,
}

impl OptLevel {
    #[cfg(not(target_os = "windows"))]
    fn flag(self) -> &'static str {
        match self {
            Self::Light => "-O1",
            Self::Balanced => "-O2",
            Self::Strong => "-O3",
        }
    }

    #[cfg(target_os = "windows")]
    fn flag(self) -> &'static str {
        match self {
            Self::Light => "/O1",
            Self::Balanced => "/O2",
            Self::Strong => "/O2 /Ob3",
        }
    }
}

/// Réglages de la compilation C. `SFCRECOMP_CC` et `SFCRECOMP_JOBS` gardent
/// la priorité.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompileOptions {
    /// Programme à lancer (GCC ou Clang) ; `None` : détection. Ignoré sous
    /// Windows, où seul MSVC est utilisé.
    pub compiler: Option<String>,
    pub opt_level: OptLevel,
    /// Fichiers compilés en même temps ; `None` : choix automatique.
    pub jobs: Option<usize>,
}

/// Compilateur C présent sur la machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompilerInfo {
    /// Valeur à donner à [`CompileOptions::compiler`].
    pub command: String,
    /// Nom et version, par exemple `GCC 15.2.1`.
    pub label: String,
}

/// Nom et version d'après la première ligne de `--version`.
#[cfg(not(target_os = "windows"))]
fn compiler_label(version: &str) -> String {
    let line = version.lines().next().unwrap_or("");
    let name = if line.to_ascii_lowercase().contains("clang") {
        "Clang"
    } else {
        "GCC"
    };
    let number = line
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '-'))
        .find(|w| w.contains('.') && w.starts_with(|c: char| c.is_ascii_digit()));
    match number {
        Some(number) => format!("{name} {number}"),
        None => name.to_string(),
    }
}

/// Compilateurs utilisables, celui de la détection automatique en premier.
#[cfg(not(target_os = "windows"))]
pub fn detect_compilers() -> Vec<CompilerInfo> {
    let forced = std::env::var("SFCRECOMP_CC").ok().filter(|v| !v.is_empty());
    let names = match &forced {
        Some(cc) => vec![cc.as_str()],
        None => vec!["cc", "gcc", "clang"],
    };
    let mut found: Vec<CompilerInfo> = Vec::new();
    for command in names {
        let Ok(out) = Command::new(command).arg("--version").output() else {
            continue;
        };
        let label = compiler_label(&String::from_utf8_lossy(&out.stdout));
        // `cc` est le plus souvent un autre nom de GCC ou de Clang.
        if out.status.success() && !found.iter().any(|c| c.label == label) {
            found.push(CompilerInfo {
                command: command.to_string(),
                label,
            });
        }
    }
    found
}

/// Compilateurs utilisables : MSVC s'il est installé ou dans le `PATH`.
#[cfg(target_os = "windows")]
pub fn detect_compilers() -> Vec<CompilerInfo> {
    let found = find_vcvars().is_some() || Command::new("cl").output().is_ok();
    found
        .then(|| CompilerInfo {
            command: "cl".to_string(),
            label: "Microsoft Visual C++".to_string(),
        })
        .into_iter()
        .collect()
}

/// Compile une petite bibliothèque dans un dossier temporaire, avec les mêmes
/// commandes qu'un jeu. Renvoie le compilateur utilisé.
pub fn check_compiler(options: &CompileOptions) -> Result<String, String> {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "sfcrecomp-essai-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let export = if cfg!(target_os = "windows") {
        "__declspec(dllexport) "
    } else {
        ""
    };
    let source = format!("#include <stdint.h>\n{export}uint32_t essai(void) {{ return 1u; }}\n");
    let result = std::fs::create_dir(&dir)
        .and_then(|()| std::fs::write(dir.join("essai.c"), source))
        .map_err(|e| format!("{}: {e}", dir.display()))
        .and_then(|()| {
            let lib = dir.join(library_filename());
            let compiler = compile_sources(
                &dir,
                &lib,
                &["essai.c".to_string()],
                options,
                &mut |_, _| true,
            )?;
            match lib.is_file() {
                true => Ok(compiler),
                false => Err(format!("`{compiler}` n'a produit aucune bibliothèque")),
            }
        });
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn compile_sources(
    dir: &Path,
    lib_path: &Path,
    sources: &[String],
    options: &CompileOptions,
    progress: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    return compile_msvc(dir, lib_path, sources, options, progress);
    #[cfg(not(target_os = "windows"))]
    compile_unix(dir, lib_path, sources, options, progress)
}

/// Étape de progression de la recompilation (UI-3 / Pipeline AOT).
///
/// `step` : 0 analyse CFG, 1 génération C11, 2 compilation C,
/// 3 liaison/vérification, 4 bibliothèque prête (chargement dynamique).
#[derive(Debug, Clone, Default)]
pub struct RecompileProgress {
    pub percent: u8,
    pub step: u8,
    pub detail: String,
    pub blocks: usize,
    pub instructions: usize,
}

fn emit_progress(
    progress: &mut dyn FnMut(RecompileProgress) -> bool,
    percent: u8,
    step: u8,
    detail: impl Into<String>,
    blocks: usize,
    instructions: usize,
) -> Result<(), String> {
    let event = RecompileProgress {
        percent: percent.min(100),
        step,
        detail: detail.into(),
        blocks,
        instructions,
    };
    if progress(event) {
        Ok(())
    } else {
        Err("recompilation annulée".to_string())
    }
}

fn library_filename() -> &'static str {
    if cfg!(target_os = "windows") {
        "sfc_game.dll"
    } else if cfg!(target_os = "macos") {
        "libsfc_game.dylib"
    } else {
        "libsfc_game.so"
    }
}

#[cfg(not(target_os = "windows"))]
fn find_unix_compiler(chosen: Option<&str>) -> Option<String> {
    if let Some(cc) = std::env::var_os("SFCRECOMP_CC") {
        return Some(cc.to_string_lossy().into_owned());
    }
    if let Some(cc) = chosen.filter(|cc| !cc.is_empty()) {
        return Some(cc.to_string());
    }
    for name in ["cc", "gcc", "clang"] {
        if Command::new(name)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            return Some(name.to_string());
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn compile_unix(
    dir: &Path,
    lib_path: &Path,
    sources: &[String],
    options: &CompileOptions,
    progress: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<String, String> {
    let compiler = find_unix_compiler(options.compiler.as_deref())
        .ok_or_else(|| "aucun compilateur C trouvé (cc/gcc/clang ou SFCRECOMP_CC)".to_string())?;
    let jobs: Vec<String> = sources
        .iter()
        .map(|s| s.strip_suffix(".c").unwrap_or(s).to_string() + ".o")
        .collect();
    let max_jobs = std::env::var("SFCRECOMP_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .or(options.jobs)
        .filter(|n| *n > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .min(4)
        });
    let total_sources = sources.len();
    let mut done_sources = 0usize;
    if !progress(done_sources, total_sources) {
        return Err("recompilation annulée".to_string());
    }
    let opt = options.opt_level.flag();
    for chunk in sources.chunks(max_jobs) {
        let base_done = done_sources;
        let (errors, cancelled) = std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let handles: Vec<_> = chunk
                .iter()
                .zip(jobs.iter().skip(base_done))
                .map(|(src, obj)| {
                    let compiler = compiler.clone();
                    let tx = tx.clone();
                    scope.spawn(move || {
                        let out = Command::new(&compiler)
                            .current_dir(dir)
                            .args([
                                opt, "-std=c11", "-Wall", "-Wextra", "-fPIC", "-I.", "-c",
                                src, "-o", obj,
                            ])
                            .output()
                            .map_err(|e| format!("lancement du compilateur C `{compiler}`: {e}"))?;
                        let res = if out.status.success() {
                            Ok(())
                        } else {
                            Err(format!(
                                "échec compilation de {src} (`{compiler}`):\nstdout:\n{}\nstderr:\n{}",
                                String::from_utf8_lossy(&out.stdout),
                                String::from_utf8_lossy(&out.stderr)
                            ))
                        };
                        let _ = tx.send(());
                        res
                    })
                })
                .collect();
            drop(tx);
            let mut notified = 0usize;
            let mut cancelled = false;
            while notified < chunk.len() {
                if rx.recv().is_err() {
                    break;
                }
                notified += 1;
                if !progress(base_done + notified, total_sources) {
                    cancelled = true;
                }
            }
            let mut errors = Vec::new();
            for h in handles {
                if let Ok(Err(e)) = h.join() {
                    errors.push(e);
                }
            }
            (errors, cancelled)
        });
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        if cancelled {
            return Err("recompilation annulée".to_string());
        }
        done_sources += chunk.len();
    }
    let mut cmd = Command::new(&compiler);
    cmd.current_dir(dir);
    if cfg!(target_os = "macos") {
        cmd.arg("-dynamiclib");
    } else {
        cmd.arg("-shared");
    }
    for obj in &jobs {
        cmd.arg(obj);
    }
    // Le compilateur s'exécute dans `dir` : un chemin relatif y serait faux.
    cmd.arg("-o")
        .arg(lib_path.file_name().unwrap_or(lib_path.as_os_str()));
    let out = cmd
        .output()
        .map_err(|e| format!("édition de liens C (`{compiler}`): {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "échec d'édition de liens (`{compiler}`):\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(compiler)
}

#[cfg(target_os = "windows")]
fn find_vcvars() -> Option<PathBuf> {
    let pf86 = std::env::var_os("ProgramFiles(x86)")?;
    let vswhere = PathBuf::from(pf86)
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    if !vswhere.is_file() {
        return None;
    }
    let out = Command::new(vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        return None;
    }
    let vcvars = PathBuf::from(path)
        .join("Common7")
        .join("Tools")
        .join("VsDevCmd.bat");
    vcvars.is_file().then_some(vcvars)
}

#[cfg(target_os = "windows")]
fn compile_msvc(
    dir: &Path,
    lib_path: &Path,
    sources: &[String],
    options: &CompileOptions,
    progress: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<String, String> {
    let total_sources = sources.len();
    if !progress(0, total_sources) {
        return Err("recompilation annulée".to_string());
    }
    use std::os::windows::process::CommandExt;
    let lib_name = lib_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("sfc_game.dll");
    let args = format!(
        "/nologo {} /std:c11 /W4 /LD /I. {} /Fe:{}",
        options.opt_level.flag(),
        sources.join(" "),
        lib_name
    );
    if let Some(vcvars) = find_vcvars() {
        let cmdline = format!(
            "call \"{}\" -arch=x64 >nul && cl {}",
            vcvars.display(),
            args
        );
        let mut cmd = Command::new("cmd");
        cmd.current_dir(dir).arg("/C");
        cmd.raw_arg(cmdline);
        let out = cmd
            .output()
            .map_err(|e| format!("lancement de MSVC cl: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "échec de compilation MSVC cl:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let _ = progress(total_sources, total_sources);
        return Ok("cl (MSVC)".to_string());
    }
    let out = Command::new("cl")
        .current_dir(dir)
        .args(args.split_whitespace())
        .output()
        .map_err(|e| format!("lancement de cl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "échec de compilation MSVC cl:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let _ = progress(total_sources, total_sources);
    Ok("cl (MSVC)".to_string())
}

pub fn recompile_cart(cart: &Cartridge, out_dir: &Path) -> Result<RecompileReport, String> {
    recompile_cart_with_profile(cart, out_dir, None)
}

/// Recompile avec un profil d'overrides déjà chargé (ou aucun).
pub fn recompile_cart_with_profile(
    cart: &Cartridge,
    out_dir: &Path,
    profile: Option<&OverrideProfile>,
) -> Result<RecompileReport, String> {
    recompile_cart_with_profile_and_progress(cart, out_dir, profile, |_| true)
}

/// Variante avec suivi de progression et annulation coopérative : le callback
/// reçoit chaque étape et renvoie `false` pour annuler (l'erreur retournée est
/// alors « recompilation annulée »).
pub fn recompile_cart_with_profile_and_progress(
    cart: &Cartridge,
    out_dir: &Path,
    profile: Option<&OverrideProfile>,
    progress: impl FnMut(RecompileProgress) -> bool,
) -> Result<RecompileReport, String> {
    recompile_with(cart, out_dir, profile, &CompileOptions::default(), progress)
}

fn recompile_with(
    cart: &Cartridge,
    out_dir: &Path,
    profile: Option<&OverrideProfile>,
    options: &CompileOptions,
    mut progress: impl FnMut(RecompileProgress) -> bool,
) -> Result<RecompileReport, String> {
    emit_progress(&mut progress, 2, 0, "Analyse CFG 65816…", 0, 0)?;
    let lib_name = library_filename();
    let mut manifest = generate_c(cart, out_dir, lib_name)?;
    let block_count = manifest.blocks.len();
    let instruction_count: usize = manifest
        .blocks
        .iter()
        .map(|b| b.instructions as usize)
        .sum();
    emit_progress(
        &mut progress,
        25,
        1,
        format!(
            "Génération C11 par banque ({block_count} blocs, {instruction_count} instructions)"
        ),
        block_count,
        instruction_count,
    )?;
    if let Some(profile) = profile {
        let report = apply_overrides_to_project(out_dir, cart, profile)?;
        manifest.overrides = Some(report.summary);
    }
    let lib_path = out_dir.join(lib_name);
    let mut sources = Vec::new();
    sources.push("dispatch.c".to_string());
    let mut banks: Vec<String> = manifest.blocks.iter().map(|b| b.source.clone()).collect();
    banks.sort();
    banks.dedup();
    sources.extend(banks);
    let total_sources = sources.len();
    emit_progress(
        &mut progress,
        30,
        2,
        format!("Compilation C de {total_sources} fichier(s)…"),
        block_count,
        instruction_count,
    )?;
    let mut compile_progress = |done: usize, total: usize| -> bool {
        let pct = 30 + (58 * done).checked_div(total).unwrap_or(58) as u8;
        progress(RecompileProgress {
            percent: pct.min(88),
            step: 2,
            detail: format!("Compilation C ({done}/{total} fichiers)…"),
            blocks: block_count,
            instructions: instruction_count,
        })
    };
    let compiler = compile_sources(out_dir, &lib_path, &sources, options, &mut compile_progress)?;
    emit_progress(
        &mut progress,
        93,
        3,
        format!("Liaison et vérification de {}", lib_path.display()),
        block_count,
        instruction_count,
    )?;
    if !lib_path.is_file() {
        return Err(format!(
            "bibliothèque générée absente : {}",
            lib_path.display()
        ));
    }
    emit_progress(
        &mut progress,
        100,
        4,
        "Bibliothèque C11 prête (ABI v3)",
        block_count,
        instruction_count,
    )?;
    Ok(RecompileReport {
        manifest,
        output_dir: out_dir.to_path_buf(),
        library_path: lib_path,
        compiler,
    })
}

/// Recompile avec un fichier de profil d'overrides optionnel (chemin disque).
pub fn recompile_cart_with_overrides(
    cart: &Cartridge,
    out_dir: &Path,
    overrides_path: Option<&Path>,
) -> Result<RecompileReport, String> {
    let options = CompileOptions::default();
    recompile_cart_with_overrides_and_progress(cart, out_dir, overrides_path, &options, |_| true)
}

/// Variante de [`recompile_cart_with_overrides`] avec réglages de compilation,
/// progression et annulation.
pub fn recompile_cart_with_overrides_and_progress(
    cart: &Cartridge,
    out_dir: &Path,
    overrides_path: Option<&Path>,
    options: &CompileOptions,
    progress: impl FnMut(RecompileProgress) -> bool,
) -> Result<RecompileReport, String> {
    let profile = match overrides_path {
        Some(path) => Some(OverrideProfile::load(path)?),
        None => None,
    };
    recompile_with(cart, out_dir, profile.as_ref(), options, progress)
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::*;

    #[test]
    fn compiler_labels_keep_name_and_version() {
        let label = |v| compiler_label(v);
        assert_eq!(label("cc (GCC) 15.2.1 20260103\nCopyright"), "GCC 15.2.1");
        assert_eq!(
            label("gcc (Ubuntu 13.3.0-6ubuntu2~24.04) 13.3.0"),
            "GCC 13.3.0"
        );
        assert_eq!(label("clang version 21.1.6"), "Clang 21.1.6");
        assert_eq!(
            label("Apple clang version 17.0.0 (clang-1700.0.13.5)"),
            "Clang 17.0.0"
        );
        assert_eq!(label(""), "GCC");
    }

    #[test]
    fn the_compiler_check_really_compiles() {
        // `SFCRECOMP_CC` l'emporte sur le choix : rien à essayer dans ce cas.
        if std::env::var_os("SFCRECOMP_CC").is_some() {
            return;
        }
        for opt_level in [OptLevel::Light, OptLevel::Balanced, OptLevel::Strong] {
            let options = CompileOptions {
                opt_level,
                ..CompileOptions::default()
            };
            check_compiler(&options).expect("compilateur C");
        }
        let missing = CompileOptions {
            compiler: Some("compilateur-absent".to_string()),
            ..CompileOptions::default()
        };
        assert!(check_compiler(&missing).is_err());
        assert!(!detect_compilers().is_empty());
    }
}

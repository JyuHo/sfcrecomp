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
fn find_unix_compiler() -> Option<String> {
    if let Some(cc) = std::env::var_os("SFCRECOMP_CC") {
        return Some(cc.to_string_lossy().into_owned());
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
    progress: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<String, String> {
    let compiler = find_unix_compiler()
        .ok_or_else(|| "aucun compilateur C trouvé (cc/gcc/clang ou SFCRECOMP_CC)".to_string())?;
    let jobs: Vec<String> = sources
        .iter()
        .map(|s| s.strip_suffix(".c").unwrap_or(s).to_string() + ".o")
        .collect();
    let max_jobs = std::env::var("SFCRECOMP_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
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
                                "-O2", "-std=c11", "-Wall", "-Wextra", "-fPIC", "-I.", "-c",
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
        "/nologo /O2 /std:c11 /W4 /LD /I. {} /Fe:{}",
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
        let ratio = done.checked_div(total).unwrap_or(1).min(1);
        let pct = (30 + 58 * ratio) as u8;
        progress(RecompileProgress {
            percent: pct.min(88),
            step: 2,
            detail: format!("Compilation C ({done}/{total} fichiers)…"),
            blocks: block_count,
            instructions: instruction_count,
        })
    };
    #[cfg(target_os = "windows")]
    let compiler = compile_msvc(out_dir, &lib_path, &sources, &mut compile_progress)?;
    #[cfg(not(target_os = "windows"))]
    let compiler = compile_unix(out_dir, &lib_path, &sources, &mut compile_progress)?;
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
    recompile_cart_with_overrides_and_progress(cart, out_dir, overrides_path, |_| true)
}

/// Variante de [`recompile_cart_with_overrides`] avec progression/annulation.
pub fn recompile_cart_with_overrides_and_progress(
    cart: &Cartridge,
    out_dir: &Path,
    overrides_path: Option<&Path>,
    mut progress: impl FnMut(RecompileProgress) -> bool,
) -> Result<RecompileReport, String> {
    let profile = match overrides_path {
        Some(path) => Some(OverrideProfile::load(path)?),
        None => None,
    };
    recompile_cart_with_profile_and_progress(cart, out_dir, profile.as_ref(), &mut progress)
}

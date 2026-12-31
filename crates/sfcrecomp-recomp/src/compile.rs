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
fn compile_unix(dir: &Path, lib_path: &Path, sources: &[String]) -> Result<String, String> {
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
    for (chunk_idx, chunk) in sources.chunks(max_jobs).enumerate() {
        let errors: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .zip(jobs.iter().skip(chunk_idx * max_jobs))
                .map(|(src, obj)| {
                    let compiler = compiler.clone();
                    scope.spawn(move || {
                        let out = Command::new(&compiler)
                            .current_dir(dir)
                            .args([
                                "-O2", "-std=c11", "-Wall", "-Wextra", "-fPIC", "-I.", "-c",
                                src, "-o", obj,
                            ])
                            .output()
                            .map_err(|e| format!("lancement du compilateur C `{compiler}`: {e}"))?;
                        if out.status.success() {
                            Ok(())
                        } else {
                            Err(format!(
                                "échec compilation de {src} (`{compiler}`):\nstdout:\n{}\nstderr:\n{}",
                                String::from_utf8_lossy(&out.stdout),
                                String::from_utf8_lossy(&out.stderr)
                            ))
                        }
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .filter_map(|r| r.err())
                .collect()
        });
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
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
    cmd.arg("-o").arg(lib_path);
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
fn compile_msvc(dir: &Path, lib_path: &Path, sources: &[String]) -> Result<String, String> {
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
    let lib_name = library_filename();
    let mut manifest = generate_c(cart, out_dir, lib_name)?;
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
    #[cfg(target_os = "windows")]
    let compiler = compile_msvc(out_dir, &lib_path, &sources)?;
    #[cfg(not(target_os = "windows"))]
    let compiler = compile_unix(out_dir, &lib_path, &sources)?;
    if !lib_path.is_file() {
        return Err(format!(
            "bibliothèque générée absente : {}",
            lib_path.display()
        ));
    }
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
    let profile = match overrides_path {
        Some(path) => Some(OverrideProfile::load(path)?),
        None => None,
    };
    recompile_cart_with_profile(cart, out_dir, profile.as_ref())
}

//! Recompilateur AOT 65816 → C11 (M4) avec repli interpréteur hybride.
//!
//! - [`codegen`] : analyse statique (CFG par banque, modes M/X/E) et
//!   génération de fichiers C11 par banque + manifeste.
//! - [`compile`] : compilation du projet C en bibliothèque dynamique
//!   (GCC/Clang/MSVC).
//! - [`runtime`] : chargement de la bibliothèque et ABI C ↔ Rust.

pub mod codegen;
pub mod compile;
pub mod runtime;

pub use compile::{RecompileReport, recompile_cart};
pub use runtime::{RecompiledProgram, attach_recompiled};

use sfcrecomp_core::cartridge::Cartridge;
use std::path::Path;

pub fn recompile_file(rom: &Path, out_dir: &Path) -> Result<RecompileReport, String> {
    let cart = Cartridge::from_file(rom).map_err(|e| format!("{}: {e}", rom.display()))?;
    recompile_cart(&cart, out_dir)
}

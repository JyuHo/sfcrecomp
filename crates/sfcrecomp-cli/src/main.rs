//! Interface en ligne de commande de `sfcrecomp`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use sfcrecomp_core::Snes;
use sfcrecomp_core::cartridge::Cartridge;

#[derive(Debug, Parser)]
#[command(
    name = "sfcrecomp",
    version,
    about = "Recompilateur SNES (65816 -> C11) avec cœur matériel Rust et frontend SDL3"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Exécute une ROM avec l'interpréteur (M1 : headless ; M2 : SDL3).
    Run {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Désactive la vidéo, l'audio et les entrées (sortie texte).
        #[arg(long)]
        headless: bool,
        /// Nombre de frames à exécuter avant de s'arrêter (headless).
        #[arg(long, default_value_t = 60)]
        frames: u32,
    },
    /// Recompile une ROM 65816 en C11 (M4).
    Recompile {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Répertoire de sortie du projet C généré.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Lance les tests de validation disponibles (M1+).
    Test {
        /// Filtre optionnel sur le nom des tests.
        filter: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::Run {
            rom,
            headless,
            frames,
        } => {
            if !headless {
                eprintln!(
                    "sfcrecomp: le frontend SDL3 sera disponible au jalon M2 ; \
                     utilisez `--headless` pour exécuter la ROM sans affichage."
                );
                return ExitCode::from(2);
            }
            match run_headless(&rom, frames) {
                Ok(()) => ExitCode::SUCCESS,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    ExitCode::from(1)
                }
            }
        }
        Command::Recompile { rom, output } => not_yet_implemented(
            "recompile",
            "M4",
            &format!("rom={}, output={}", rom.display(), output.display()),
        ),
        Command::Test { filter } => not_yet_implemented(
            "test",
            "M1",
            &format!("filter={}", filter.as_deref().unwrap_or("<aucun>")),
        ),
    }
}

fn run_headless(rom: &std::path::Path, frames: u32) -> Result<(), String> {
    let cart = Cartridge::from_file(rom).map_err(|e| format!("{}: {e}", rom.display()))?;
    println!("ROM : {}", rom.display());
    println!(
        "Titre : {}",
        if cart.title.is_empty() {
            "<sans titre>"
        } else {
            &cart.title
        }
    );
    println!(
        "Mapping : {} | région : {:?} | {} | SRAM : {} octets | checksum {}",
        cart.mapping,
        cart.region,
        if cart.had_copier_header {
            "header copier 512 octets retiré"
        } else {
            "sans header copier"
        },
        cart.sram_size(),
        if cart.checksum_valid {
            "valide"
        } else {
            "invalide"
        }
    );

    let mut snes = Snes::new(cart, None);
    snes.reset();
    snes.run_until_frames(frames as u64);

    println!(
        "Exécuté : {} frame(s), {} cycles CPU, {} cycles master, PC={:04x}, PBR={:02x}, état={:?}",
        snes.frames(),
        snes.cpu.cycles,
        snes.bus.master_cycles,
        snes.cpu.state.pc,
        snes.cpu.state.pbr,
        snes.cpu.halt
    );
    Ok(())
}

fn not_yet_implemented(command: &str, milestone: &str, details: &str) -> ExitCode {
    eprintln!(
        "sfcrecomp: la commande `{command}` n'est pas encore implémentée (jalon {milestone}).\n\
         Détails : {details}"
    );
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use clap::error::ErrorKind;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_run_headless() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--headless",
            "--frames",
            "60",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run {
                rom,
                headless,
                frames,
            } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert!(headless);
                assert_eq!(frames, 60);
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn run_default_frames_is_60() {
        let cli = Cli::try_parse_from(["sfcrecomp", "run", "--headless", "rom.sfc"])
            .expect("arguments valides");
        match cli.command {
            Command::Run { frames, .. } => assert_eq!(frames, 60),
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_recompile() {
        let cli = Cli::try_parse_from(["sfcrecomp", "recompile", "rom.sfc", "-o", "out"])
            .expect("arguments valides");
        match cli.command {
            Command::Recompile { rom, output } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert_eq!(output, PathBuf::from("out"));
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn rejects_unknown_subcommand() {
        let err = Cli::try_parse_from(["sfcrecomp", "frobnicate"]).expect_err("doit échouer");
        assert_eq!(err.kind(), ErrorKind::InvalidSubcommand);
    }
}

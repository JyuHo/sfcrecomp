//! Interface en ligne de commande de `sfcrecomp`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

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
    /// Exécute une ROM avec l'interpréteur (M1 : headless basique, M2 : SDL3).
    Run {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Désactive la vidéo, l'audio et les entrées (harnais de test).
        #[arg(long)]
        headless: bool,
        /// Nombre de frames à exécuter avant de s'arrêter (headless).
        #[arg(long)]
        frames: Option<u32>,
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
        } => not_yet_implemented(
            "run",
            "M1",
            &format!(
                "rom={}, headless={}, frames={:?}",
                rom.display(),
                headless,
                frames
            ),
        ),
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
                assert_eq!(frames, Some(60));
            }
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

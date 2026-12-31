//! Test d'intégration M4 : recompilation d'une ROM LoROM synthétique (sans
//! contenu commercial), exécution via le backend recompilé, comparaison des
//! hashes de frames avec l'interpréteur, et rejet d'une mauvaise ROM.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko minimale : règle la palette de fond (CGRAM[0] rouge) puis
/// boucle en faisant varier la luminosité INIDISP, ce qui produit des frames
/// différentes et vérifie le timing CPU/PPU.
fn make_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let mut code = vec![
        0xA9, 0x80, // LDA #$80 (forced blank)
        0x8D, 0x00, 0x21, // STA $2100
        0xA9, 0x00, // LDA #$00
        0x8D, 0x21, 0x21, // STA $2121 (CGRAM addr 0)
        0xA9, 0x1F, // LDA #$1F
        0x8D, 0x22, 0x21, // STA $2122 (rouge 5 bits)
        0xA9, 0x00, // LDA #$00
        0x8D, 0x22, 0x21, // STA $2122 (high byte)
        0xA9, 0x0F, // LDA #$0F
        0x8D, 0x00, 0x21, // STA $2100 (display on, brightness 15)
        0xA9, 0x00, // LDA #$00
        0x85, 0x10, // STA $10
    ];
    let loop_offset = code.len();
    code.extend_from_slice(&[
        0xE6, 0x10, // INC $10
        0xA5, 0x10, // LDA $10
        0x29, 0x0F, // AND #$0F
        0x8D, 0x00, 0x21, // STA $2100 (luminosité variable)
        0x4C, 0x00, 0x00, // JMP loop (opérande patchée)
    ]);
    let loop_addr = 0x8000u16 + loop_offset as u16;
    let jmp_operand = code.len() - 2;
    code[jmp_operand..jmp_operand + 2].copy_from_slice(&loop_addr.to_le_bytes());
    rom[..code.len()].copy_from_slice(&code);

    let h = &mut rom[0x7FC0..0x8000];
    let title = b"SYNTH RECOMP";
    h[..title.len()].copy_from_slice(title);
    h[0x15] = 0x20; // LoROM / SlowROM
    h[0x16] = 0x00; // pas de SRAM
    h[0x17] = 0x05; // 32 Ko
    h[0x18] = 0x00;
    h[0x19] = 0x01; // USA (NTSC)
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    // Vecteur reset = $8000.
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
    rom
}

fn run_cli(args: &[&str], stats: bool) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(args);
    cmd.env("SFCRECOMP_NO_SRAM", "1");
    if stats {
        cmd.env("SFCRECOMP_RECOMP_STATS", "1");
    } else {
        cmd.env_remove("SFCRECOMP_RECOMP_STATS");
    }
    cmd.output().expect("exécution de sfcrecomp")
}

fn hash_lines(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with("HASH "))
        .map(str::to_string)
        .collect()
}

fn library_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "sfc_game.dll"
    } else if cfg!(target_os = "macos") {
        "libsfc_game.dylib"
    } else {
        "libsfc_game.so"
    }
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("sfcrecomp_recompile_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("création répertoire temporaire");
    dir
}

#[test]
fn recompile_synthetic_matches_interpreter_and_rejects_other_rom() {
    let dir = setup_dir("ok");
    let rom_path = dir.join("synthetic.sfc");
    let project = dir.join("project");
    fs::write(&rom_path, make_rom()).expect("écriture ROM synthétique");
    let rom_str = rom_path.to_str().expect("chemin UTF-8");
    let proj_str = project.to_str().expect("chemin UTF-8");

    let interp = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "3",
            "--hash-frames",
            rom_str,
        ],
        false,
    );
    assert!(
        interp.status.success(),
        "interpréteur en échec : {}",
        String::from_utf8_lossy(&interp.stderr)
    );
    let expected_hashes = hash_lines(&interp);
    assert_eq!(expected_hashes.len(), 3, "3 hashes attendus");

    let recompile = run_cli(&["recompile", rom_str, "-o", proj_str], false);
    assert!(
        recompile.status.success(),
        "recompile en échec : stdout={} stderr={}",
        String::from_utf8_lossy(&recompile.stdout),
        String::from_utf8_lossy(&recompile.stderr)
    );
    assert!(project.join("manifest.json").is_file());
    assert!(
        project.join(library_name()).is_file(),
        "bibliothèque générée absente ({})",
        library_name()
    );

    let recomp = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "3",
            "--hash-frames",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        false,
    );
    assert!(
        recomp.status.success(),
        "exécution recompilée en échec : {}",
        String::from_utf8_lossy(&recomp.stderr)
    );
    assert_eq!(
        hash_lines(&recomp),
        expected_hashes,
        "hashes recompilé != interpréteur"
    );

    // Statistiques : au moins un bloc compilé exécuté, repli éventuel limité
    // aux cas non compilés (la boucle de la ROM est compilée).
    let stats = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "1",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        true,
    );
    assert!(stats.status.success());
    let err = String::from_utf8_lossy(&stats.stderr);
    assert!(err.contains("stats recompilé"), "stats absentes : {err}");
    assert!(
        !err.contains("blocs=0 "),
        "aucun bloc recompilé exécuté : {err}"
    );

    // Mauvaise ROM : le manifeste (FNV-1a + taille) doit être rejeté.
    let mut other = make_rom();
    other[0x7F00] ^= 0xFF;
    let other_path = dir.join("other.sfc");
    fs::write(&other_path, other).expect("écriture autre ROM");
    let bad = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "1",
            "--recompiled",
            proj_str,
            other_path.to_str().expect("chemin UTF-8"),
        ],
        false,
    );
    assert!(!bad.status.success(), "mauvaise ROM acceptée");
    let bad_err = String::from_utf8_lossy(&bad.stderr);
    assert!(
        bad_err.contains("ROM incompatible"),
        "message de rejet inattendu : {bad_err}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn recompiled_rejects_missing_or_incompatible_manifest() {
    let dir = setup_dir("bad");
    let rom_path = dir.join("synthetic.sfc");
    fs::write(&rom_path, make_rom()).expect("écriture ROM synthétique");
    let rom_str = rom_path.to_str().expect("chemin UTF-8");
    let empty_project = dir.join("empty");
    fs::create_dir_all(&empty_project).expect("répertoire projet vide");
    let proj_str = empty_project.to_str().expect("chemin UTF-8");
    let out = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "1",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        false,
    );
    assert!(!out.status.success(), "projet vide accepté");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("manifest"),
        "erreur de manifeste attendue : {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

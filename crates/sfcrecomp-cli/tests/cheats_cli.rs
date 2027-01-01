//! Tests d'intégration CLI des codes de triche (Pro Action Replay / Game
//! Genie) : `--cheat`, `--cheat-file` et découverte `<rom>.cheats`.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko synthétique : recopie l'octet WRAM $7E0010 dans la couleur
/// CGRAM 0 (backdrop) à chaque boucle ; sans triche la valeur vaut 0.
fn make_rom_cheat() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let mut code = vec![
        0x78, // SEI
        0xD8, // CLD
        0xA2, 0xFF, // LDX #$FF
        0x9A, // TXS
        0xA9, 0x80, // LDA #$80
        0x8D, 0x00, 0x21, // STA $2100 (forced blank)
    ];
    let loop_pos = code.len();
    code.extend_from_slice(&[
        0xAF, 0x10, 0x00, 0x7E, // LDA $7E0010 (long)
        0x48, // PHA
        0xA9, 0x00, // LDA #$00
        0x8D, 0x21, 0x21, // STA $2121 (CGADD = 0)
        0x68, // PLA
        0x8D, 0x22, 0x21, // STA $2122 (CGRAM low)
        0xA9, 0x00, // LDA #$00
        0x8D, 0x22, 0x21, // STA $2122 (CGRAM high)
        0xA9, 0x0F, // LDA #$0F
        0x8D, 0x00, 0x21, // STA $2100 (display on)
    ]);
    let jmp_pos = code.len();
    code.extend_from_slice(&[0x4C, 0x00, 0x00]); // JMP loop
    let loop_addr = 0x8000u16 + loop_pos as u16;
    code[jmp_pos + 1..jmp_pos + 3].copy_from_slice(&loop_addr.to_le_bytes());
    rom[..code.len()].copy_from_slice(&code);

    let h = &mut rom[0x7FC0..0x8000];
    h[..12].copy_from_slice(b"SYNTH CHEAT ");
    h[0x15] = 0x20; // LoROM
    h[0x16] = 0x00;
    h[0x17] = 0x05; // 32 Ko
    h[0x18] = 0x00;
    h[0x19] = 0x01; // USA
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    h[0x3A..0x40].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x80]);
    rom
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("sfcrecomp_cheats_cli_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("création répertoire temporaire");
    dir
}

fn run_cli(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(args);
    cmd.env("SFCRECOMP_NO_SRAM", "1");
    cmd.output().expect("exécution de sfcrecomp")
}

fn hash_values(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with("HASH "))
        .map(|l| l.split_whitespace().last().unwrap_or("").to_string())
        .collect()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn par_cheat_and_cheat_file_change_frame_hashes() {
    let dir = setup_dir("par");
    let rom_path = dir.join("cheat.sfc");
    fs::write(&rom_path, make_rom_cheat()).unwrap();
    let rom = rom_path.to_str().unwrap();

    let base = run_cli(&["run", "--headless", "--frames", "4", "--hash-frames", rom]);
    assert!(base.status.success());
    let base_hashes = hash_values(&base);
    assert_eq!(base_hashes.len(), 4);

    let with = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "4",
        "--hash-frames",
        "--cheat",
        "par:7E001063",
        rom,
    ]);
    assert!(with.status.success());
    let with_hashes = hash_values(&with);
    assert_eq!(with_hashes.len(), 4);
    assert_ne!(
        base_hashes, with_hashes,
        "la triche PAR doit changer les frames"
    );
    assert!(stdout(&with).contains("Triches : 1 code(s)"));
    assert!(stdout(&with).contains("Pro Action Replay 7E001063 -> $63 @ $7E0010"));

    // Fichier de triches avec commentaire : même résultat.
    let cheat_file = dir.join("codes.cheats");
    fs::write(
        &cheat_file,
        "# fichier local\npar:7E001063 # couleur CGRAM 0\n",
    )
    .unwrap();
    let from_file = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "4",
        "--hash-frames",
        "--cheat-file",
        cheat_file.to_str().unwrap(),
        rom,
    ]);
    assert!(from_file.status.success());
    assert_eq!(hash_values(&from_file), with_hashes);
    assert!(stdout(&from_file).contains("codes.cheats"));

    // Découverte automatique `<rom>.cheats` si aucun --cheat n'est fourni.
    let auto_path = dir.join("cheat.cheats");
    fs::write(&auto_path, "par:7E001063\n").unwrap();
    let auto = run_cli(&["run", "--headless", "--frames", "4", "--hash-frames", rom]);
    assert!(auto.status.success());
    assert_eq!(hash_values(&auto), with_hashes);

    // Code Game Genie accepté et listé (sans modifier ce programme).
    let gg = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--hash-frames",
        "--cheat",
        "135C-7B85",
        rom,
    ]);
    assert!(gg.status.success());
    assert!(stdout(&gg).contains("Game Genie 135C-7B85 -> $6E @ $ED7CA6"));
}

#[test]
fn invalid_cheat_fails_explicitly() {
    let dir = setup_dir("invalid");
    let rom_path = dir.join("cheat.sfc");
    fs::write(&rom_path, make_rom_cheat()).unwrap();
    let rom = rom_path.to_str().unwrap();
    for spec in ["par:123", "xyz:7E001063", "gg:1234-567Z"] {
        let out = run_cli(&["run", "--headless", "--frames", "1", "--cheat", spec, rom]);
        assert!(!out.status.success(), "spec invalide acceptée : {spec}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("triche"), "message attendu pour {spec}: {err}");
    }
}

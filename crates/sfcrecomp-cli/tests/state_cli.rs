//! Tests d'intégration CLI M5-D : save states déterministes (`--save-state`,
//! `--load-state`), reprise exacte frame par frame et rejets fail-loud.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko synthétique : fond rouge et luminosité qui cycle 0..15.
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
    h[..12].copy_from_slice(b"SYNTH STATE ");
    h[0x15] = 0x20;
    h[0x16] = 0x00;
    h[0x17] = 0x05;
    h[0x18] = 0x00;
    h[0x19] = 0x01;
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
    rom
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("sfcrecomp_state_cli_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("création répertoire temporaire");
    dir
}

fn run_cli(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(args);
    cmd.env("SFCRECOMP_NO_SRAM", "1");
    for key in ["SFCRECOMP_WS", "SFCRECOMP_OVERRIDES", "SFCRECOMP_WS_MARGIN"] {
        cmd.env_remove(key);
    }
    cmd.output().expect("exécution de sfcrecomp")
}

fn hash_values(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with("HASH "))
        .map(|l| l.split_whitespace().last().unwrap_or("").to_string())
        .collect()
}

#[test]
fn save_load_state_resumes_exact_frame_hashes() {
    let dir = setup_dir("resume");
    let rom_path = dir.join("synthetic.sfc");
    fs::write(&rom_path, make_rom()).unwrap();
    let rom_str = rom_path.to_str().unwrap();
    let state_path = dir.join("frame4.state");
    let state_str = state_path.to_str().unwrap();

    // Référence continue sur 6 frames.
    let cont = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "6",
        "--hash-frames",
        "--no-patch",
        rom_str,
    ]);
    assert!(
        cont.status.success(),
        "{}",
        String::from_utf8_lossy(&cont.stderr)
    );
    let all = hash_values(&cont);
    assert_eq!(all.len(), 6);
    assert!(
        all.windows(2).any(|w| w[0] != w[1]),
        "frames doivent varier"
    );

    // Sauvegarde après 4 frames.
    let save = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "4",
        "--save-state",
        state_str,
        "--no-patch",
        rom_str,
    ]);
    assert!(
        save.status.success(),
        "save: {}",
        String::from_utf8_lossy(&save.stderr)
    );
    let meta = fs::metadata(&state_path).expect("fichier état");
    assert!(
        meta.len() > 100_000,
        "snapshot suspect : {} octets",
        meta.len()
    );
    let data = fs::read(&state_path).unwrap();
    assert_eq!(&data[..8], b"SFCSTATE");

    // Reprise : 2 frames depuis l'état de la frame 4 => hashes frames 5 et 6.
    let resume = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--load-state",
        state_str,
        "--hash-frames",
        "--no-patch",
        rom_str,
    ]);
    assert!(
        resume.status.success(),
        "resume: {}",
        String::from_utf8_lossy(&resume.stderr)
    );
    let resumed = hash_values(&resume);
    assert_eq!(resumed.len(), 2);
    assert_eq!(resumed, all[4..6], "reprise non déterministe");

    // État corrompu : échec explicite, aucune exécution.
    let corrupt = dir.join("corrupt.state");
    let mut bad = data.clone();
    let last = bad.len() - 1;
    bad[last] ^= 0xFF;
    fs::write(&corrupt, bad).unwrap();
    let corrupt_run = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--load-state",
        corrupt.to_str().unwrap(),
        "--no-patch",
        rom_str,
    ]);
    assert!(!corrupt_run.status.success());
    assert!(
        String::from_utf8_lossy(&corrupt_run.stderr).contains("chargement état"),
        "{}",
        String::from_utf8_lossy(&corrupt_run.stderr)
    );

    // Mauvaise ROM : refus de cartouche incompatible.
    let mut other = make_rom();
    other[0x7F00] ^= 0xFF;
    let other_path = dir.join("other.sfc");
    fs::write(&other_path, other).unwrap();
    let wrong = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--load-state",
        state_str,
        "--no-patch",
        other_path.to_str().unwrap(),
    ]);
    assert!(!wrong.status.success());
    assert!(
        String::from_utf8_lossy(&wrong.stderr).contains("chargement état"),
        "{}",
        String::from_utf8_lossy(&wrong.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

//! Tests d'intégration CLI des replays déterministes (`--replay-save`,
//! `--replay-load`, état initial, erreurs).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko synthétique : la couleur CGRAM 0 dépend du bouton B du
/// port 1 (auto-joypad $4219 bit 7), avec en plus une composante liée au
/// compteur de frames pour que chaque frame soit distincte.
fn make_rom_replay() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let mut code = vec![
        0x78, // SEI
        0xD8, // CLD
        0xA2, 0xFF, // LDX #$FF
        0x9A, // TXS
        0xA9, 0x80, // LDA #$80
        0x8D, 0x00, 0x21, // STA $2100 (forced blank)
        0xA9, 0x01, // LDA #$01
        0x8D, 0x00, 0x42, // STA $4200 (auto joypad, sans NMI)
    ];
    let loop_pos = code.len();
    code.extend_from_slice(&[
        0xAD, 0x19, 0x42, // LDA $4219 (bit 7 = B)
    ]);
    let bpl_pos = code.len();
    code.extend_from_slice(&[0x10, 0x00]); // BPL plus (B non pressé -> 0x05)
    code.extend_from_slice(&[0xA9, 0x1F]); // LDA #$1F (B pressé -> rouge)
    let bra_pos = code.len();
    code.extend_from_slice(&[0x80, 0x00]); // BRA wr
    let plus_pos = code.len();
    code.extend_from_slice(&[0xA9, 0x05]); // LDA #$05 (bleu foncé)
    let wr_pos = code.len();
    code.extend_from_slice(&[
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
    let rel_bpl = plus_pos as isize - (bpl_pos + 2) as isize;
    code[bpl_pos + 1] = rel_bpl as i8 as u8;
    let rel_bra = wr_pos as isize - (bra_pos + 2) as isize;
    code[bra_pos + 1] = rel_bra as i8 as u8;
    let loop_addr = 0x8000u16 + loop_pos as u16;
    code[jmp_pos + 1..jmp_pos + 3].copy_from_slice(&loop_addr.to_le_bytes());
    rom[..code.len()].copy_from_slice(&code);

    let h = &mut rom[0x7FC0..0x8000];
    h[..12].copy_from_slice(b"SYNTH REPLAY");
    h[0x15] = 0x20;
    h[0x16] = 0x00;
    h[0x17] = 0x05;
    h[0x18] = 0x00;
    h[0x19] = 0x01;
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    h[0x3A..0x40].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x80]);
    rom
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("sfcrecomp_replay_cli_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("répertoire temporaire");
    dir
}

fn run_cli(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(args);
    cmd.env("SFCRECOMP_NO_SRAM", "1");
    cmd.output().expect("exécution de sfcrecomp")
}

fn hashes(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with("HASH "))
        .map(|l| l.split_whitespace().last().unwrap_or("").to_string())
        .collect()
}

#[test]
fn replay_save_and_load_reproduce_exact_frame_hashes() {
    let dir = setup_dir("roundtrip");
    let rom_path = dir.join("replay.sfc");
    fs::write(&rom_path, make_rom_replay()).unwrap();
    let rom = rom_path.to_str().unwrap();
    let replay_path = dir.join("run.replay");
    let replay = replay_path.to_str().unwrap();
    let script = "none:2 b:3 none:1 right+b:2 none:2";

    let recorded = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "10",
        "--hash-frames",
        "--input",
        script,
        "--replay-save",
        replay,
        rom,
    ]);
    assert!(
        recorded.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&recorded.stderr)
    );
    let ref_hashes = hashes(&recorded);
    assert_eq!(ref_hashes.len(), 10);
    assert!(String::from_utf8_lossy(&recorded.stdout).contains("Replay écrit :"));
    assert!(replay_path.is_file());

    // Lecture sans --frames : le nombre de frames du replay est utilisé.
    let replayed = run_cli(&[
        "run",
        "--headless",
        "--hash-frames",
        "--replay-load",
        replay,
        rom,
    ]);
    assert!(
        replayed.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(hashes(&replayed), ref_hashes);
    assert!(String::from_utf8_lossy(&replayed.stdout).contains("Replay :"));

    // Lecture tronquée explicitement à 5 frames = 5 premiers hashes.
    let partial = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "5",
        "--hash-frames",
        "--replay-load",
        replay,
        rom,
    ]);
    assert!(partial.status.success());
    assert_eq!(hashes(&partial), ref_hashes[..5]);
}

#[test]
fn replay_with_initial_state_reproduces_resumed_run() {
    let dir = setup_dir("state");
    let rom_path = dir.join("replay.sfc");
    fs::write(&rom_path, make_rom_replay()).unwrap();
    let rom = rom_path.to_str().unwrap();
    let state_path = dir.join("start.state");
    let replay_path = dir.join("resume.replay");
    let script = "b:2 none:2 right:3 none:1";

    // État de départ après 3 frames.
    let make_state = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "3",
        "--save-state",
        state_path.to_str().unwrap(),
        rom,
    ]);
    assert!(make_state.status.success());

    let recorded = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "8",
        "--hash-frames",
        "--load-state",
        state_path.to_str().unwrap(),
        "--input",
        script,
        "--replay-save",
        replay_path.to_str().unwrap(),
        rom,
    ]);
    assert!(
        recorded.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&recorded.stderr)
    );
    let ref_hashes = hashes(&recorded);
    assert_eq!(ref_hashes.len(), 8);
    assert!(String::from_utf8_lossy(&recorded.stdout).contains("état initial inclus"));

    let replayed = run_cli(&[
        "run",
        "--headless",
        "--hash-frames",
        "--replay-load",
        replay_path.to_str().unwrap(),
        rom,
    ]);
    assert!(
        replayed.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(hashes(&replayed), ref_hashes);
    assert!(String::from_utf8_lossy(&replayed.stdout).contains("état initial restauré"));
}

#[test]
fn replay_rejects_incompatible_or_conflicting_inputs() {
    let dir = setup_dir("errors");
    let rom_path = dir.join("replay.sfc");
    fs::write(&rom_path, make_rom_replay()).unwrap();
    let rom = rom_path.to_str().unwrap();
    let replay_path = dir.join("run.replay");
    let replay = replay_path.to_str().unwrap();
    let recorded = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "4",
        "--input",
        "b:4",
        "--replay-save",
        replay,
        rom,
    ]);
    assert!(recorded.status.success());

    // ROM différente.
    let mut other = make_rom_replay();
    other[0x7000] ^= 0xFF;
    let other_path = dir.join("other.sfc");
    fs::write(&other_path, other).unwrap();
    let mismatch = run_cli(&[
        "run",
        "--headless",
        "--replay-load",
        replay,
        other_path.to_str().unwrap(),
    ]);
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("replay incompatible"));

    // Fichier corrompu.
    let corrupt_path = dir.join("corrupt.replay");
    let bytes = fs::read(&replay_path).unwrap();
    fs::write(&corrupt_path, &bytes[..bytes.len() - 1]).unwrap();
    let corrupt = run_cli(&[
        "run",
        "--headless",
        "--replay-load",
        corrupt_path.to_str().unwrap(),
        rom,
    ]);
    assert!(!corrupt.status.success());
    assert!(String::from_utf8_lossy(&corrupt.stderr).contains("replay"));

    // Conflits d'options.
    let state_path = state_dummy(&dir);
    for extra in [
        vec!["--input", "b:1"],
        vec!["--load-state", state_path.as_str()],
        vec!["--replay-save", replay],
    ] {
        let mut args = vec!["run", "--headless", "--replay-load", replay];
        args.extend(extra);
        args.push(rom);
        let out = run_cli(&args);
        assert!(!out.status.success(), "conflit accepté : {args:?}");
    }
}

fn state_dummy(dir: &std::path::Path) -> String {
    let p = dir.join("dummy.state");
    let _ = fs::write(&p, b"dummy");
    p.to_string_lossy().into_owned()
}

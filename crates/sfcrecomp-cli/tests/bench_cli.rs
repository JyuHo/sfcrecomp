//! Tests d'intégration CLI du banc d'essai headless (`sfcrecomp bench`).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko synthétique bouclant sur NOP/JMP (frames reproductibles).
fn make_rom_bench() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0] = 0xEA; // NOP
    rom[1..4].copy_from_slice(&[0x4C, 0x00, 0x80]); // JMP $8000
    let h = &mut rom[0x7FC0..0x8000];
    h[..12].copy_from_slice(b"SYNTH BENCH ");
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
        std::env::temp_dir().join(format!("sfcrecomp_bench_cli_{tag}_{}", std::process::id()));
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

#[test]
fn bench_reports_human_and_json_metrics() {
    let dir = setup_dir("metrics");
    let rom_path = dir.join("bench.sfc");
    fs::write(&rom_path, make_rom_bench()).unwrap();
    let rom = rom_path.to_str().unwrap();

    let human = run_cli(&["bench", "--frames", "12", "--warmup", "3", rom]);
    assert!(
        human.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&human.stderr)
    );
    let out = String::from_utf8_lossy(&human.stdout);
    assert!(out.contains("Banc d'essai :"));
    assert!(out.contains("Backend : interpréteur"));
    assert!(out.contains("Frames mesurées : 12 (chauffe 3)"));
    assert!(out.contains("Débit :"));
    assert!(out.contains("fps"));
    assert!(out.contains("temps réel"));
    assert!(out.contains("Par frame : moyenne"));
    assert!(out.contains("p50"));
    assert!(out.contains("p95"));

    let json = run_cli(&[
        "bench",
        "--frames",
        "8",
        "--warmup",
        "2",
        "--widescreen",
        "--json",
        rom,
    ]);
    assert!(
        json.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&json.stderr)
    );
    let line = String::from_utf8_lossy(&json.stdout);
    assert_eq!(line.trim().lines().count(), 1, "une seule ligne JSON");
    assert!(line.contains("\"backend\":\"interpreter\""));
    assert!(line.contains("\"widescreen\":true"));
    assert!(line.contains("\"frames\":8"));
    assert!(line.contains("\"warmup\":2"));
    assert!(line.contains("\"fps\":"));
    assert!(line.contains("\"ms_per_frame\":"));
    assert!(line.contains("\"realtime_ratio\":"));
    assert!(line.contains("\"ms_p95\":"));
}

#[test]
fn bench_rejects_invalid_arguments() {
    let dir = setup_dir("errors");
    let rom_path = dir.join("bench.sfc");
    fs::write(&rom_path, make_rom_bench()).unwrap();
    let rom = rom_path.to_str().unwrap();

    let zero = run_cli(&["bench", "--frames", "0", rom]);
    assert!(!zero.status.success());
    assert!(String::from_utf8_lossy(&zero.stderr).contains("--frames"));

    let missing = run_cli(&[
        "bench",
        "--frames",
        "2",
        "--recompiled",
        dir.join("absent").to_str().unwrap(),
        rom,
    ]);
    assert!(!missing.status.success());

    let not_a_rom = dir.join("bad.sfc");
    fs::write(&not_a_rom, b"tiny").unwrap();
    let bad = run_cli(&["bench", "--frames", "2", not_a_rom.to_str().unwrap()]);
    assert!(!bad.status.success());
}

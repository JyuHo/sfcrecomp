//! Tests d'intégration CLI M5-C1 : symboles WLA-DX `.sym` → blocs C générés,
//! trace PPU JSONL par frame et capture RGB24 frame par frame.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

fn make_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let code = [0xA9, 0x0F, 0x8D, 0x00, 0x21, 0x80, 0xFE];
    rom[..code.len()].copy_from_slice(&code);
    let h = &mut rom[0x7FC0..0x8000];
    h[..8].copy_from_slice(b"SYNTH C1");
    h[0x15] = 0x20;
    h[0x17] = 0x05;
    h[0x19] = 0x01;
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
    rom
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sfcrecomp_c1_cli_{tag}_{}", std::process::id()));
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

/// ROM LoROM avec NMI qui incrémente un compteur 16 bits en WRAM $0010 et
/// l'écrit dans BG1 HOFS ($210D), pour tester `scan-camera`.
fn make_camera_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let code = [
        0x78, // SEI
        0x18, // CLC
        0xFB, // XCE (mode natif)
        0xC2, 0x30, // REP #$30
        0xA2, 0xFF, 0x1F, // LDX #$1FFF
        0x9A, // TXS
        0xE2, 0x30, // SEP #$30
        0xA9, 0x80, // LDA #$80
        0x8D, 0x00, 0x42, // STA $4200 (NMI enable)
        0xA9, 0x0F, // LDA #$0F
        0x8D, 0x00, 0x21, // STA $2100
        0xCB, // loop: WAI
        0x80, 0xFD, // BRA loop
    ];
    rom[..code.len()].copy_from_slice(&code);
    let nmi = [
        0xEE, 0x10, 0x00, // INC $0010
        0xAD, 0x10, 0x00, // LDA $0010
        0x8D, 0x0D, 0x21, // STA $210D (BG1 HOFS low)
        0xAD, 0x11, 0x00, // LDA $0011
        0x8D, 0x0D, 0x21, // STA $210D (BG1 HOFS high)
        0x40, // RTI
    ];
    rom[0x100..0x100 + nmi.len()].copy_from_slice(&nmi);
    let h = &mut rom[0x7FC0..0x8000];
    h[..12].copy_from_slice(b"CAMERA TEST ");
    h[0x15] = 0x20;
    h[0x17] = 0x05;
    h[0x19] = 0x01;
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes()); // reset
    // Vecteurs NMI natif ($FFEA) et émulation ($FFFA) -> $8100.
    h[0x2A..0x2C].copy_from_slice(&0x8100u16.to_le_bytes());
    h[0x3A..0x3C].copy_from_slice(&0x8100u16.to_le_bytes());
    rom
}

#[test]
fn scan_camera_detects_counter_and_annotates_symbol() {
    let dir = setup_dir("camera");
    let rom_path = dir.join("camera.sfc");
    fs::write(&rom_path, make_camera_rom()).unwrap();
    let sym_path = dir.join("camera.sym");
    fs::write(&sym_path, "[labels]\n7E:0010 CameraX\n").unwrap();
    let out = run_cli(&[
        "scan-camera",
        "--frames",
        "8",
        "--sym",
        sym_path.to_str().unwrap(),
        rom_path.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("changements scroll BG1 H="), "{stdout}");
    assert!(
        stdout.contains("16o") && stdout.contains("$7E:0010"),
        "{stdout}"
    );
    assert!(stdout.contains("CameraX"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn trace_ppu_and_dump_frames_synthetic() {
    let dir = setup_dir("trace");
    let rom_path = dir.join("synthetic.sfc");
    fs::write(&rom_path, make_rom()).unwrap();
    let trace_path = dir.join("trace.jsonl");
    let frames_dir = dir.join("frames");
    let out = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "3",
        "--trace-ppu",
        trace_path.to_str().unwrap(),
        "--dump-frames",
        frames_dir.to_str().unwrap(),
        rom_path.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    let trace = fs::read_to_string(&trace_path).unwrap();
    let lines: Vec<&str> = trace.lines().collect();
    assert_eq!(lines.len(), 3, "3 lignes de trace attendues : {trace}");
    for (i, line) in lines.iter().enumerate() {
        let v: serde_json::Value = serde_json::from_str(line).expect("JSONL valide");
        assert_eq!(v["frame"].as_u64(), Some(i as u64 + 1));
        assert_eq!(v["width"].as_u64(), Some(256));
        assert_eq!(v["height"].as_u64(), Some(239));
        assert_eq!(v["bgsc"].as_array().map(Vec::len), Some(4));
        assert_eq!(v["hofs"].as_array().map(Vec::len), Some(4));
        assert_eq!(v["vofs"].as_array().map(Vec::len), Some(4));
        assert!(v["bgmode"].is_u64());
        assert!(v["inidisp"].is_u64());
        assert!(v["hdmaen"].is_u64());
        assert_eq!(
            v["oam_hash"].as_str().map(str::len),
            Some(16),
            "hash OAM hexadécimal"
        );
        let oam = v["oam"].as_array().expect("tableau OAM");
        assert_eq!(oam.len(), 128);
        assert!(oam.iter().all(|e| e.as_array().map(Vec::len) == Some(4)));
    }

    for frame in 1..=3 {
        let path = frames_dir.join(format!("frame_{frame:06}.rgb"));
        let data = fs::read(&path).unwrap_or_else(|e| panic!("{} : {e}", path.display()));
        assert_eq!(data.len(), 256 * 239 * 3);
    }
    assert!(!frames_dir.join("frame_000004.rgb").exists());

    // Option headless obligatoire.
    let bad = run_cli(&[
        "run",
        "--trace-ppu",
        trace_path.to_str().unwrap(),
        rom_path.to_str().unwrap(),
    ]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--headless"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn widescreen_is_active_from_first_frame() {
    let dir = setup_dir("wide_first");
    let rom_path = dir.join("synthetic.sfc");
    fs::write(&rom_path, make_rom()).unwrap();
    let native_rgb = dir.join("native.rgb");
    let wide_rgb = dir.join("wide.rgb");
    let native = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--dump-frame",
        native_rgb.to_str().unwrap(),
        rom_path.to_str().unwrap(),
    ]);
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let wide = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--widescreen",
        "--dump-frame",
        wide_rgb.to_str().unwrap(),
        rom_path.to_str().unwrap(),
    ]);
    assert!(
        wide.status.success(),
        "{}",
        String::from_utf8_lossy(&wide.stderr)
    );
    assert_eq!(
        fs::read(&native_rgb).unwrap().len(),
        256 * 239 * 3,
        "frame 1 native"
    );
    assert_eq!(
        fs::read(&wide_rgb).unwrap().len(),
        352 * 224 * 3,
        "frame 1 déjà en géométrie widescreen"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn recompile_with_wla_sym_maps_blocks() {
    let dir = setup_dir("sym");
    let rom_path = dir.join("synthetic.sfc");
    fs::write(&rom_path, make_rom()).unwrap();
    let sym_path = dir.join("synthetic.sym");
    fs::write(
        &sym_path,
        "; symboles de test\n[labels]\n00:8000 Reset\n00:8001 Mid\n[definitions]\n00:0000 Ignore\n",
    )
    .unwrap();
    let project = dir.join("project");
    let out = run_cli(&[
        "recompile",
        "--sym",
        sym_path.to_str().unwrap(),
        rom_path.to_str().unwrap(),
        "-o",
        project.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Symboles : 2 (2 mappés)"), "{stdout}");
    let mapping: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(project.join("symbols.json")).unwrap())
            .expect("symbols.json valide");
    assert_eq!(mapping["format_version"].as_u64(), Some(1));
    assert_eq!(mapping["symbol_count"].as_u64(), Some(2));
    assert_eq!(mapping["mapped_count"].as_u64(), Some(2));
    let symbols = mapping["symbols"].as_array().unwrap();
    let reset = symbols.iter().find(|s| s["name"] == "Reset").unwrap();
    assert_eq!(reset["pc24"].as_str(), Some("008000"));
    let blocks = reset["blocks"].as_array().unwrap();
    assert!(!blocks.is_empty());
    assert_eq!(blocks[0]["source"].as_str(), Some("bank_00_0.c"));
    assert!(
        blocks[0]["function"]
            .as_str()
            .unwrap()
            .starts_with("sfc_blk_00_8000_")
    );
    let mid = symbols.iter().find(|s| s["name"] == "Mid").unwrap();
    assert!(mid["blocks"].as_array().unwrap().is_empty());
    assert!(mid["containing"].is_object());

    // Fichier .sym malformé : échec explicite avant compilation.
    let bad_sym = dir.join("bad.sym");
    fs::write(&bad_sym, "[labels]\nnot-an-address\n").unwrap();
    let bad = run_cli(&[
        "recompile",
        "--sym",
        bad_sym.to_str().unwrap(),
        rom_path.to_str().unwrap(),
        "-o",
        dir.join("bad_project").to_str().unwrap(),
    ]);
    assert!(!bad.status.success());
    let err = String::from_utf8_lossy(&bad.stderr);
    assert!(err.contains("adresse WLA attendue"), "{err}");

    let _ = fs::remove_dir_all(&dir);
}

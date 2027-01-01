//! Tests d'intégration CLI M5-D : désassembleur 65816 et breakpoints headless
//! sur ROMs LoROM synthétiques (aucune ROM commerciale).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko avec un petit programme de test à `$00:8000` :
/// `SEI ; LDA #$0F ; STA $2100 ; LDX #$FF ; TXS ; JMP $8006`.
fn make_rom_program() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let code = [
        0x78, // 8000: SEI
        0xA9, 0x0F, // 8001: LDA #$0F
        0x8D, 0x00, 0x21, // 8003: STA $2100
        0xA2, 0xFF, // 8006: LDX #$FF
        0x9A, // 8008: TXS
        0x4C, 0x06, 0x80, // 8009: JMP $8006
    ];
    rom[..code.len()].copy_from_slice(&code);
    let h = &mut rom[0x7FC0..0x8000];
    h[..12].copy_from_slice(b"SYNTH DISASM");
    h[0x15] = 0x20; // LoROM
    h[0x16] = 0x00;
    h[0x17] = 0x05; // 32 Ko
    h[0x18] = 0x00;
    h[0x19] = 0x01; // USA / NTSC
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes()); // reset
    rom
}

/// ROM LoROM pour vérifier les largeurs d'immédiat M/X :
/// `LDA #$1234 ; LDX #$5678 ; REP #$30`.
fn make_rom_modes() -> Vec<u8> {
    let mut rom = make_rom_program();
    rom[..8].copy_from_slice(&[0xA9, 0x34, 0x12, 0xA2, 0x78, 0x56, 0xC2, 0x30]);
    rom
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("sfcrecomp_disasm_cli_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("création répertoire temporaire");
    dir
}

fn run_cli(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(args);
    cmd.env("SFCRECOMP_NO_SRAM", "1");
    for key in [
        "SFCRECOMP_WS",
        "SFCRECOMP_WS_MARGIN",
        "SFCRECOMP_OVERRIDES",
        "SFCRECOMP_CONFIG",
    ] {
        cmd.env_remove(key);
    }
    cmd.output().expect("exécution de sfcrecomp")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn hash_lines(out: &Output) -> Vec<String> {
    stdout(out)
        .lines()
        .filter(|l| l.starts_with("HASH ") || l.starts_with("DONE "))
        .map(str::to_string)
        .collect()
}

#[test]
fn disasm_default_reset_symbols_and_pc_options() {
    let dir = setup_dir("disasm");
    let rom_path = dir.join("program.sfc");
    fs::write(&rom_path, make_rom_program()).unwrap();
    let rom = rom_path.to_str().unwrap();
    let sym_path = dir.join("program.sym");
    fs::write(
        &sym_path,
        "[labels]\n00:8000 Reset\n00:8003 StaDisplay\n00:8006 Loop\n",
    )
    .unwrap();
    let sym = sym_path.to_str().unwrap();

    // Défaut : vecteur reset (00:8000), mode émulation, 6 instructions.
    let out = run_cli(&["disasm", "--count", "6", "--sym", sym, "--no-patch", rom]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Mode : émulation (E=1, M=8, X=8)"), "{text}");
    assert!(text.contains("PC : 00:8000 (vecteur reset)"), "{text}");
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("00:")).collect();
    assert_eq!(lines.len(), 6, "{text}");
    assert!(lines[0].contains("00:8000") && lines[0].contains("78") && lines[0].contains("SEI"));
    assert!(lines[0].contains("; Reset"), "{}", lines[0]);
    assert!(lines[1].contains("A9 0F") && lines[1].contains("LDA #$0F"));
    assert!(lines[2].contains("8D 00 21") && lines[2].contains("STA $2100"));
    assert!(lines[2].contains("; StaDisplay"), "{}", lines[2]);
    assert!(lines[3].contains("A2 FF") && lines[3].contains("LDX #$FF"));
    assert!(lines[3].contains("; Loop"), "{}", lines[3]);
    assert!(lines[4].contains("9A") && lines[4].contains("TXS"));
    assert!(lines[5].contains("4C 06 80") && lines[5].contains("JMP $8006"));
    assert!(lines[5].contains("; -> Loop"), "{}", lines[5]);

    // --pc + --count explicites.
    let out = run_cli(&[
        "disasm",
        "--pc",
        "00:8001",
        "--count",
        "2",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("00:")).collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].contains("LDA #$0F"));
    assert!(lines[1].contains("STA $2100"));

    // Miroir LoROM banque 80 : même contenu, adresse affichée 80:8000.
    let out = run_cli(&[
        "disasm",
        "--pc",
        "80:8000",
        "--count",
        "1",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert!(stdout(&out).contains("80:8000"), "{}", stdout(&out));
}

#[test]
fn disasm_native_m_x_modes_and_invalid_addresses() {
    let dir = setup_dir("modes");
    let rom_path = dir.join("modes.sfc");
    fs::write(&rom_path, make_rom_modes()).unwrap();
    let rom = rom_path.to_str().unwrap();

    // Émulation : LDA #$34 (2 octets), X 8 bits.
    let out = run_cli(&["disasm", "--count", "1", "--no-patch", rom]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert!(stdout(&out).contains("LDA #$34"), "{}", stdout(&out));

    // Natif M=8/X=8 : LDA #$34 (2 octets) puis LDX #$78 à 00:8003.
    let out = run_cli(&["disasm", "--native", "--count", "1", "--no-patch", rom]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Mode : natif (E=0, M=8, X=8)"), "{text}");
    assert!(text.contains("LDA #$34"), "{text}");
    let out = run_cli(&[
        "disasm",
        "--pc",
        "00:8003",
        "--native",
        "--count",
        "1",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Mode : natif (E=0, M=8, X=8)"), "{text}");
    assert!(text.contains("LDX #$78"), "{text}");

    // Natif M=16/X=16 : LDA #$1234 ; LDX #$5678 ; REP #$30.
    let out = run_cli(&[
        "disasm",
        "--native",
        "--m16",
        "--x16",
        "--count",
        "3",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Mode : natif (E=0, M=16, X=16)"), "{text}");
    assert!(
        text.contains("A9 34 12") && text.contains("LDA #$1234"),
        "{text}"
    );
    assert!(
        text.contains("A2 78 56") && text.contains("LDX #$5678"),
        "{text}"
    );
    assert!(text.contains("REP #$30"), "{text}");

    // Natif M=8/X=16 depuis LDX #$5678 (PC 00:8003).
    let out = run_cli(&[
        "disasm",
        "--pc",
        "00:8003",
        "--native",
        "--x16",
        "--count",
        "1",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    assert!(stdout(&out).contains("LDX #$5678"), "{}", stdout(&out));

    // Adresse non mappée dans la ROM LoROM.
    let out = run_cli(&["disasm", "--pc", "7E:0000", "--no-patch", rom]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("invalide"), "{}", stderr(&out));

    // Syntaxe invalide.
    let out = run_cli(&["disasm", "--pc", "ZZZZ", "--no-patch", rom]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("adresse 24 bits invalide"),
        "{}",
        stderr(&out)
    );

    // --count nul refusé.
    let out = run_cli(&["disasm", "--count", "0", "--no-patch", rom]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--count"), "{}", stderr(&out));
}

#[test]
fn headless_breakpoint_stops_before_instruction_and_reports_summary() {
    let dir = setup_dir("break");
    let rom_path = dir.join("program.sfc");
    fs::write(&rom_path, make_rom_program()).unwrap();
    let rom = rom_path.to_str().unwrap();
    let sym_path = dir.join("program.sym");
    fs::write(
        &sym_path,
        "[labels]\n00:8000 Reset\n00:8003 StaDisplay\n00:8006 Loop\n",
    )
    .unwrap();
    let sym = sym_path.to_str().unwrap();

    // Arrêt à 00:8003 avant STA $2100 : 2 instructions exécutées, INIDISP
    // reste à la valeur de reset 80 (la STA n'a pas été exécutée).
    let out = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--break",
        "00:8003",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Breakpoint atteint"), "{text}");
    assert!(text.contains("00:8003"), "{text}");
    assert!(text.contains("Instructions exécutées : 2"), "{text}");
    assert!(text.contains("Frame : 0"), "{text}");
    assert!(text.contains("CPU : PC=00:8003"), "{text}");
    assert!(text.contains("A=000F"), "{text}");
    assert!(text.contains("PPU : INIDISP=80"), "{text}");

    // Breakpoint au vecteur reset : zéro instruction exécutée.
    let out = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--break",
        "00:8000",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Breakpoint atteint"), "{text}");
    assert!(text.contains("Instructions exécutées : 0"), "{text}");
    assert!(text.contains("CPU : PC=00:8000"), "{text}");

    // Breakpoints multiples par virgules et répétition ; le premier atteint
    // est 00:8003.
    let comma = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--break",
        "00:9000,00:8003,00:A000",
        "--no-patch",
        rom,
    ]);
    assert!(comma.status.success(), "stderr={}", stderr(&comma));
    assert!(stdout(&comma).contains("Instructions exécutées : 2"));

    let repeated = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--break",
        "00:9000",
        "--break",
        "00:8003",
        "--no-patch",
        rom,
    ]);
    assert!(repeated.status.success(), "stderr={}", stderr(&repeated));
    assert!(stdout(&repeated).contains("Instructions exécutées : 2"));

    // --disasm-break autour du point d'arrêt avec symboles.
    let out = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--break",
        "00:8003",
        "--disasm-break",
        "3",
        "--sym",
        sym,
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("Désassemblage (3 instruction(s) autour de 00:8003)"),
        "{text}"
    );
    assert!(text.contains("LDA #$0F"), "{text}");
    assert!(text.contains("STA $2100"), "{text}");
    assert!(text.contains("StaDisplay"), "{text}");
    assert!(text.contains("LDX #$FF"), "{text}");
    let disasm_lines = text.lines().filter(|l| l.starts_with("00:800")).count();
    assert_eq!(disasm_lines, 3, "{text}");
}

#[test]
fn headless_unreached_breakpoint_keeps_normal_hashes_and_invalid_errors() {
    let dir = setup_dir("unreached");
    let rom_path = dir.join("program.sfc");
    fs::write(&rom_path, make_rom_program()).unwrap();
    let rom = rom_path.to_str().unwrap();

    let base = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "3",
        "--hash-frames",
        "--no-patch",
        rom,
    ]);
    assert!(base.status.success(), "stderr={}", stderr(&base));
    let base_hashes = hash_lines(&base);
    assert!(!base_hashes.is_empty());

    let with_break = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "3",
        "--hash-frames",
        "--break",
        "00:9000,00:A000",
        "--no-patch",
        rom,
    ]);
    assert!(
        with_break.status.success(),
        "stderr={}",
        stderr(&with_break)
    );
    assert_eq!(
        hash_lines(&with_break),
        base_hashes,
        "breakpoint non atteint = hashes et DONE inchangés"
    );
    assert!(!stdout(&with_break).contains("Breakpoint atteint"));

    // Adresses invalides : erreur explicite avant exécution.
    for bad in ["ZZZZ", "1234567", "00:8003,"] {
        let out = run_cli(&[
            "run",
            "--headless",
            "--frames",
            "1",
            "--break",
            bad,
            "--no-patch",
            rom,
        ]);
        assert!(!out.status.success(), "bad={bad} doit échouer");
        let err = stderr(&out);
        assert!(err.contains("--break") || err.contains("adresse"), "{err}");
    }

    // --disasm-break sans breakpoint refusé.
    let out = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--disasm-break",
        "3",
        "--no-patch",
        rom,
    ]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--disasm-break nécessite au moins un --break"));

    // Options de debug réservées à --headless.
    let out = run_cli(&["run", "--break", "00:8000", "--no-patch", rom]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--headless"), "{}", stderr(&out));
}

#[test]
fn disasm_applies_patch_and_respects_no_patch() {
    let dir = setup_dir("patch");
    let rom_path = dir.join("program.sfc");
    fs::write(&rom_path, make_rom_program()).unwrap();
    let rom = rom_path.to_str().unwrap();
    // IPS : remplace les 2 premiers octets (78 A9 -> A9 34) = LDA #$34.
    let ips_path = dir.join("fix.ips");
    let mut ips = Vec::new();
    ips.extend_from_slice(b"PATCH");
    ips.extend_from_slice(&[0, 0, 0]); // offset 0, 3 octets big-endian
    ips.extend_from_slice(&[0, 2]); // taille 2
    ips.extend_from_slice(&[0xA9, 0x34]);
    ips.extend_from_slice(b"EOF");
    fs::write(&ips_path, ips).unwrap();
    let ips = ips_path.to_str().unwrap();

    let patched = run_cli(&["disasm", "--count", "1", "--patch", ips, "--no-patch", rom]);
    assert!(
        !patched.status.success(),
        "--patch et --no-patch sont incompatibles"
    );

    let patched = run_cli(&["disasm", "--count", "1", "--patch", ips, rom]);
    assert!(patched.status.success(), "stderr={}", stderr(&patched));
    let text = stdout(&patched);
    assert!(text.contains("Patch :") && text.contains("IPS"), "{text}");
    assert!(text.contains("LDA #$34"), "{text}");

    let plain = run_cli(&["disasm", "--count", "1", "--no-patch", rom]);
    assert!(plain.status.success(), "stderr={}", stderr(&plain));
    let text = stdout(&plain);
    assert!(text.contains("SEI"), "{text}");
    assert!(!text.contains("LDA #$34"), "{text}");
}

#[test]
fn headless_disasm_break_uses_native_m16_x16_cpu_mode() {
    let dir = setup_dir("break_mode");
    let rom_path = dir.join("native.sfc");
    let mut rom = make_rom_program();
    let code = [
        0x78, // 8000: SEI
        0x18, // 8001: CLC
        0xFB, // 8002: XCE -> mode natif
        0xC2, 0x30, // 8003: REP #$30 -> M=16, X=16
        0xA9, 0x34, 0x12, // 8005: LDA #$1234
        0xA2, 0x78, 0x56, // 8008: LDX #$5678
        0x80, 0xFE, // 800B: BRA $800B
    ];
    rom[..code.len()].copy_from_slice(&code);
    fs::write(&rom_path, rom).unwrap();
    let rom = rom_path.to_str().unwrap();

    let out = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--break",
        "00:8008",
        "--disasm-break",
        "1",
        "--no-patch",
        rom,
    ]);
    assert!(out.status.success(), "stderr={}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("Instructions exécutées : 5"), "{text}");
    assert!(text.contains("E=0 M=16 X=16"), "{text}");
    // Le désassemblage au point d'arrêt utilise le mode M/X courant du CPU.
    assert!(
        text.contains("A2 78 56") && text.contains("LDX #$5678"),
        "{text}"
    );
}

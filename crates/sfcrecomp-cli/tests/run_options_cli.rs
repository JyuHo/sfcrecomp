//! Tests d'intégration CLI : script d'entrées `run --headless --input` et
//! réapplication `.bso` + `--widescreen` après `--load-state`.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko synthétique : fond piloté par le bouton B du port 1
/// (rouge si B est pressé, noir sinon) via l'auto-lecture des joypads.
fn make_rom_input() -> Vec<u8> {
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
    code.extend_from_slice(&[0x10, 0x00]); // BPL plus (B non pressé -> noir)
    code.extend_from_slice(&[0xA9, 0x1F]); // LDA #$1F (rouge)
    let bra_pos = code.len();
    code.extend_from_slice(&[0x80, 0x00]); // BRA wr
    let plus_pos = code.len();
    code.extend_from_slice(&[0xA9, 0x00]); // LDA #$00 (noir)
    let wr_pos = code.len();
    code.extend_from_slice(&[
        0x48, // PHA (couleur)
        0xA9, 0x00, // LDA #$00
        0x8D, 0x21, 0x21, // STA $2121 (CGADD = 0)
        0x68, // PLA
        0x8D, 0x22, 0x21, // STA $2122 (CGRAM lo)
        0xA9, 0x00, // LDA #$00
        0x8D, 0x22, 0x21, // STA $2122 (CGRAM hi)
        0xA9, 0x0F, // LDA #$0F
        0x8D, 0x00, 0x21, // STA $2100 (display on, brightness max)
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
    h[..12].copy_from_slice(b"SYNTH INPUT ");
    h[0x15] = 0x20; // LoROM / SlowROM
    h[0x16] = 0x00;
    h[0x17] = 0x05; // 32 Ko
    h[0x18] = 0x00;
    h[0x19] = 0x01; // USA (NTSC)
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    // Vecteurs émulés : reset/NMI/IRQ -> $8000 (NMI/IRQ jamais activées ici).
    h[0x3A..0x40].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x80]);
    rom
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sfcrecomp_run_opts_{tag}_{}", std::process::id()));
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

fn hash_values(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with("HASH "))
        .map(|l| l.split_whitespace().last().unwrap_or("").to_string())
        .collect()
}

fn done_line(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.starts_with("DONE "))
        .unwrap_or("")
        .to_string()
}

#[test]
fn headless_input_script_drives_joypad() {
    let dir = setup_dir("input");
    let rom_path = dir.join("synthetic_input.sfc");
    fs::write(&rom_path, make_rom_input()).unwrap();
    let rom_str = rom_path.to_str().unwrap();

    let base = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "6",
        "--hash-frames",
        "--no-patch",
        rom_str,
    ]);
    assert!(
        base.status.success(),
        "{}",
        String::from_utf8_lossy(&base.stderr)
    );
    let base_hashes = hash_values(&base);
    assert_eq!(base_hashes.len(), 6);

    let scripted = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "6",
        "--hash-frames",
        "--input",
        "none:3 b:3",
        "--no-patch",
        rom_str,
    ]);
    assert!(
        scripted.status.success(),
        "{}",
        String::from_utf8_lossy(&scripted.stderr)
    );
    let scripted_hashes = hash_values(&scripted);
    assert_eq!(scripted_hashes.len(), 6);

    // Sans appui, toutes les frames sont identiques ; avec B aux frames 4..6,
    // les frames non pressées restent identiques et les suivantes diffèrent.
    assert!(base_hashes.windows(2).all(|w| w[0] == w[1]));
    assert_eq!(scripted_hashes[..3], base_hashes[..3]);
    assert!(
        scripted_hashes[3..].iter().all(|h| *h != base_hashes[0]),
        "le bouton B doit modifier le rendu : {scripted_hashes:?} vs {base_hashes:?}"
    );

    // Même scénario via un fichier script (commentaires # et sauts de ligne).
    let script_path = dir.join("inputs.txt");
    fs::write(
        &script_path,
        "# attendre 3 frames puis appuyer sur B\nnone:3\n\nb:3 # rouge\n",
    )
    .unwrap();
    let from_file = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "6",
        "--hash-frames",
        "--input-file",
        script_path.to_str().unwrap(),
        "--no-patch",
        rom_str,
    ]);
    assert!(
        from_file.status.success(),
        "{}",
        String::from_utf8_lossy(&from_file.stderr)
    );
    assert_eq!(hash_values(&from_file), scripted_hashes);

    // Script invalide ou trop long : échec explicite.
    let bad = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--input",
        "right:3",
        "--no-patch",
        rom_str,
    ]);
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("script d'entrées"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );

    // `--input` hors headless est refusé explicitement.
    let gui = run_cli(&["run", "--input", "none:2", "--no-patch", rom_str]);
    assert!(!gui.status.success());
    assert!(
        String::from_utf8_lossy(&gui.stderr).contains("--input"),
        "{}",
        String::from_utf8_lossy(&gui.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn load_state_reapplies_widescreen_and_bso() {
    let dir = setup_dir("state_wide");
    let rom_path = dir.join("synthetic_wide.sfc");
    fs::write(&rom_path, make_rom_input()).unwrap();
    let rom_str = rom_path.to_str().unwrap();
    let bso_path = dir.join("wide.bso");
    fs::write(&bso_path, "w1s0W64b3B3c0C0i1I128S0o0p0m0\n").unwrap();
    let bso_str = bso_path.to_str().unwrap();
    let state_path = dir.join("sans_wide.state");
    let state_str = state_path.to_str().unwrap();

    // État sauvegardé sans widescreen (config PPU 4:3 dans le snapshot).
    let save = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--save-state",
        state_str,
        "--no-patch",
        rom_str,
    ]);
    assert!(
        save.status.success(),
        "{}",
        String::from_utf8_lossy(&save.stderr)
    );

    // Référence sans état : le `.bso` W64 donne 384×224 en headless.
    let reference = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--widescreen",
        "--bso",
        bso_str,
        "--hash-frames",
        "--no-patch",
        rom_str,
    ]);
    assert!(
        reference.status.success(),
        "{}",
        String::from_utf8_lossy(&reference.stderr)
    );
    let ref_done = done_line(&reference);
    assert!(
        ref_done.contains("width=384 height=224"),
        "référence wide attendue 384×224 : {ref_done}"
    );

    // Reprise de l'état 4:3 avec `--widescreen --bso` : la config .bso/wide
    // doit être réappliquée après `load_state`.
    let resumed = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--load-state",
        state_str,
        "--widescreen",
        "--bso",
        bso_str,
        "--hash-frames",
        "--no-patch",
        rom_str,
    ]);
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let resumed_done = done_line(&resumed);
    assert!(
        resumed_done.contains("width=384 height=224"),
        "reprise wide attendue 384×224 : {resumed_done}"
    );
    assert_eq!(hash_values(&resumed).len(), 2);

    // Sans --widescreen, le `.bso` reste inerte : dimensions natives.
    let native = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--load-state",
        state_str,
        "--bso",
        bso_str,
        "--hash-frames",
        "--no-patch",
        rom_str,
    ]);
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    let native_done = done_line(&native);
    assert!(
        native_done.contains("width=256 height=239"),
        "reprise 4:3 attendue 256×239 : {native_done}"
    );

    let _ = fs::remove_dir_all(&dir);
}

//! Test d'intégration CLI de la persistance SRAM (`.srm`).
//!
//! Construit une ROM LoROM synthétique sans aucun contenu commercial :
//! le programme 65816 lit l'octet SRAM `$700000`, l'incrémente et le
//! réécrit, puis s'arrête (`STP`). Chaque exécution doit donc incrémenter
//! la sauvegarde persistante.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// ROM LoROM 64 Ko minimale, avec ou sans batterie SRAM.
fn make_rom(with_battery: bool) -> Vec<u8> {
    let mut rom = vec![0u8; 0x10000];
    // Programme à $8000 (offset fichier 0) :
    //   LDA $700000 ; INC A ; STA $700000 ; STP
    let code = [
        0xAF, 0x00, 0x00, 0x70, // LDA long $700000
        0x1A, // INC A
        0x8F, 0x00, 0x00, 0x70, // STA long $700000
        0xDB, // STP
    ];
    rom[..code.len()].copy_from_slice(&code);

    let h = &mut rom[0x7FC0..0x8000];
    let title = b"SYNTH SRAM";
    h[..title.len()].copy_from_slice(title);
    h[0x15] = 0x20; // LoROM / SlowROM
    h[0x16] = if with_battery { 0x02 } else { 0x00 };
    h[0x17] = 0x05; // 32 Ko
    h[0x18] = if with_battery { 0x01 } else { 0x00 }; // 2 Ko SRAM
    h[0x19] = 0x01; // USA (NTSC)
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    // Vecteur reset = $8000.
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
    rom
}

fn run_rom(rom: &Path, no_sram: bool) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(["run", "--headless", "--frames", "1"]).arg(rom);
    if no_sram {
        cmd.env("SFCRECOMP_NO_SRAM", "1");
    } else {
        cmd.env_remove("SFCRECOMP_NO_SRAM");
    }
    cmd.output().expect("exécution de sfcrecomp")
}

fn temp_rom(dir: &Path, name: &str, with_battery: bool) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, make_rom(with_battery)).expect("écriture ROM synthétique");
    path
}

#[test]
fn cli_sram_persists_and_respects_no_sram() {
    let dir = std::env::temp_dir().join(format!("sfcrecomp_sram_cli_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("création répertoire temporaire");

    // ROM avec batterie : 1 -> 2 -> 3 dans battery.srm.
    let battery = temp_rom(&dir, "battery.sfc", true);
    let srm = battery.with_extension("srm");
    for expected in 1u8..=3 {
        let out = run_rom(&battery, false);
        assert!(
            out.status.success(),
            "échec CLI batterie : {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let data = fs::read(&srm).expect("battery.srm doit être créé");
        assert_eq!(data.len(), 2048);
        assert_eq!(data[0], expected, "incrément SRAM persistant");
    }

    // ROM sans batterie : aucun .srm ne doit être créé.
    let no_battery = temp_rom(&dir, "nobattery.sfc", false);
    let out = run_rom(&no_battery, false);
    assert!(out.status.success());
    assert!(!no_battery.with_extension("srm").exists());

    // SFCRECOMP_NO_SRAM=1 : ni lecture ni écriture de sauvegarde.
    let disabled = temp_rom(&dir, "disabled.sfc", true);
    let disabled_srm = disabled.with_extension("srm");
    let out = run_rom(&disabled, true);
    assert!(out.status.success());
    assert!(!disabled_srm.exists());

    let _ = fs::remove_dir_all(&dir);
}

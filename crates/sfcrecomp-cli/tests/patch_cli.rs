//! Tests d'intégration CLI M5-B : application IPS/BPS avant `run`/`recompile`,
//! découverte automatique `<rom>.ips`, `--no-patch`, et cohérence du manifeste
//! recompilé avec la ROM patchée.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn make_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    // Affiche un fond CGRAM[0] rouge (0x001F) en boucle.
    let mut code = vec![
        0xA9, 0x80, 0x8D, 0x00, 0x21, // forced blank
        0xA9, 0x00, 0x8D, 0x21, 0x21, // CGRAM addr 0
        0xA9, 0x1F, 0x8D, 0x22, 0x21, // low byte rouge
        0xA9, 0x00, 0x8D, 0x22, 0x21, // high byte
        0xA9, 0x0F, 0x8D, 0x00, 0x21, // display on, brightness 15
        0x80, 0xFE, // BRA -2 (boucle infinie)
    ];
    code[11] = 0x1F; // rappel : immédiat rouge en offset 11
    rom[..code.len()].copy_from_slice(&code);
    let h = &mut rom[0x7FC0..0x8000];
    let title = b"SYNTH PATCH";
    h[..title.len()].copy_from_slice(title);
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

/// IPS : remplace l'immédiat rouge (offset 11) par 0x00 (fond noir).
fn make_ips_patch() -> Vec<u8> {
    let mut p = b"PATCH".to_vec();
    p.extend_from_slice(&[0x00, 0x00, 0x0B, 0x00, 0x01, 0x00]);
    p.extend_from_slice(b"EOF");
    p
}

fn run_cli(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(args);
    cmd.env("SFCRECOMP_NO_SRAM", "1");
    cmd.env_remove("SFCRECOMP_RECOMP_STATS");
    cmd.output().expect("exécution de sfcrecomp")
}

fn hashes(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with("HASH "))
        .map(str::to_string)
        .collect()
}

fn setup(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("sfcrecomp_patch_cli_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_rom(dir: &Path, name: &str) -> (PathBuf, Vec<u8>) {
    let rom = make_rom();
    let path = dir.join(name);
    fs::write(&path, &rom).unwrap();
    (path, rom)
}

#[test]
fn cli_patch_ips_explicit_auto_and_no_patch() {
    let dir = setup("ips");
    let (rom, _) = write_rom(&dir, "game.sfc");
    let rom_s = rom.to_str().unwrap();

    let plain = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--hash-frames",
        "--no-patch",
        rom_s,
    ]);
    assert!(
        plain.status.success(),
        "{}",
        String::from_utf8_lossy(&plain.stderr)
    );
    let plain_hashes = hashes(&plain);
    assert_eq!(plain_hashes.len(), 2);

    // Découverte automatique de game.ips à côté de la ROM.
    fs::write(dir.join("game.ips"), make_ips_patch()).unwrap();
    let auto = run_cli(&["run", "--headless", "--frames", "2", "--hash-frames", rom_s]);
    assert!(
        auto.status.success(),
        "{}",
        String::from_utf8_lossy(&auto.stderr)
    );
    let auto_out = String::from_utf8_lossy(&auto.stdout);
    assert!(
        auto_out.contains("Patch :") && auto_out.contains("IPS"),
        "{auto_out}"
    );
    let patched_hashes = hashes(&auto);
    assert_ne!(
        patched_hashes, plain_hashes,
        "le patch doit modifier l'image"
    );
    assert_eq!(patched_hashes.len(), 2);

    // --no-patch ignore le patch découvert.
    let ignored = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--hash-frames",
        "--no-patch",
        rom_s,
    ]);
    assert!(ignored.status.success());
    assert_eq!(hashes(&ignored), plain_hashes);

    // --patch explicite avec un autre nom de fichier.
    let custom = dir.join("custom.patch");
    fs::write(&custom, make_ips_patch()).unwrap();
    let explicit = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--hash-frames",
        "--patch",
        custom.to_str().unwrap(),
        rom_s,
    ]);
    assert!(
        explicit.status.success(),
        "{}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert_eq!(hashes(&explicit), patched_hashes);

    // Patch invalide : échec propre.
    let bad = dir.join("bad.ips");
    fs::write(&bad, b"NOPE").unwrap();
    let res = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--patch",
        bad.to_str().unwrap(),
        rom_s,
    ]);
    assert!(!res.status.success());
    assert!(String::from_utf8_lossy(&res.stderr).contains("format de patch non supporté"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_recompile_uses_patched_rom_hash() {
    let dir = setup("recomp");
    let (rom, _) = write_rom(&dir, "game.sfc");
    let patch = dir.join("game.ips");
    fs::write(&patch, make_ips_patch()).unwrap();
    let rom_s = rom.to_str().unwrap();
    let patch_s = patch.to_str().unwrap();
    let project = dir.join("project");
    let proj_s = project.to_str().unwrap();

    let patched = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--hash-frames",
        "--patch",
        patch_s,
        rom_s,
    ]);
    assert!(patched.status.success());
    let expected = hashes(&patched);

    let recompile = run_cli(&["recompile", "--patch", patch_s, rom_s, "-o", proj_s]);
    assert!(
        recompile.status.success(),
        "recompile échoué : {}",
        String::from_utf8_lossy(&recompile.stderr)
    );
    let out = String::from_utf8_lossy(&recompile.stdout);
    assert!(out.contains("Patch :") && out.contains("IPS"), "{out}");

    let recomp = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "2",
        "--hash-frames",
        "--patch",
        patch_s,
        "--recompiled",
        proj_s,
        rom_s,
    ]);
    assert!(
        recomp.status.success(),
        "run recompilé patché échoué : {}",
        String::from_utf8_lossy(&recomp.stderr)
    );
    assert_eq!(hashes(&recomp), expected);

    // Le manifeste correspond au ROM patché : sans patch, le hash diffère et
    // le backend recompilé doit refuser la ROM.
    let mismatch = run_cli(&[
        "run",
        "--headless",
        "--frames",
        "1",
        "--no-patch",
        "--recompiled",
        proj_s,
        rom_s,
    ]);
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("ROM incompatible"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_identify_prints_hashes_and_matches_local_dat() {
    use sfcrecomp_core::hash_db::RomIdentity;

    let dir = setup("identify");
    let (rom, rom_bytes) = write_rom(&dir, "game.sfc");
    let rom_s = rom.to_str().unwrap();
    let id = RomIdentity::from_bytes(&rom_bytes);

    let out = run_cli(&["identify", "--no-patch", rom_s]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(&id.crc32_hex()), "{stdout}");
    assert!(stdout.contains(&id.sha1_hex()), "{stdout}");
    assert!(stdout.contains(&id.sha256_hex()), "{stdout}");

    let dat = dir.join("db.dat");
    let xml = format!(
        "<datafile><game name=\"Jeu Synthétique (USA)\"><rom name=\"game.sfc\" size=\"{}\" crc=\"{}\" sha1=\"{}\" sha256=\"{}\"/></game></datafile>",
        id.size,
        id.crc32_hex(),
        id.sha1_hex(),
        id.sha256_hex()
    );
    fs::write(&dat, xml).unwrap();
    let out = run_cli(&[
        "identify",
        "--no-patch",
        "--dat",
        dat.to_str().unwrap(),
        rom_s,
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Jeu Synthétique (USA)"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

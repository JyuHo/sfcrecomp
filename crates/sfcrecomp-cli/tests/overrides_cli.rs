//! Tests d'intégration CLI M5-C2 : profil d'overrides/hooks par ROM,
//! découverte `<rom>.overrides.json`, kill-switches runtime, marge 0
//! bit-identique et erreurs fail-loud (hash, ancre, version).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// ROM LoROM 32 Ko synthétique : fond rouge et luminosité qui cycle 0..15
/// (même ROM que le test de recompilation M4).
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
    h[0x16] = 0x00;
    h[0x17] = 0x05; // 32 Ko
    h[0x18] = 0x00;
    h[0x19] = 0x01; // USA (NTSC)
    let checksum: u16 = 0x1234;
    h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
    h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
    rom
}

fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn setup_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sfcrecomp_overrides_cli_{tag}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("création répertoire temporaire");
    dir
}

fn run_cli(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sfcrecomp"));
    cmd.args(args);
    cmd.env("SFCRECOMP_NO_SRAM", "1");
    for key in [
        "SFCRECOMP_WS",
        "SFCRECOMP_OVERRIDES",
        "SFCRECOMP_WS_MARGIN",
        "SFCRECOMP_WS_CULL",
        "SFCRECOMP_RECOMP_STATS",
    ] {
        cmd.env_remove(key);
    }
    for (k, v) in envs {
        cmd.env(k, v);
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

fn profile_json(fnv: &str, len: usize, rule_override: Option<&str>) -> String {
    let rules = match rule_override {
        Some(r) => r.to_string(),
        None => r#"{
      "id": "cap-brightness",
      "feature": "cull",
      "kind": "insert_after",
      "file": "bank_00_0.c",
      "anchor": "    /* 008021: 29 And Imm */\n    sfc_exec_readop(cpu, rt, SFC_OP_AND, SFC_MODE_IMM);",
      "code": "if (sfc_ws_extra() >= 8u) {\n    cpu->a = (uint16_t)(cpu->a & 0x07u);\n}"
    }"#
        .to_string(),
    };
    format!(
        r#"{{
  "format_version": 1,
  "codegen_version": 1,
  "abi_version": 3,
  "id": "synth-wide",
  "rom": {{ "fnv1a64": "{fnv}", "len": {len} }},
  "description": "profil synthétique de test (aucune ROM commerciale)",
  "features": ["cull"],
  "rules": [ {rules} ]
}}"#
    )
}

fn prepare(tag: &str) -> (PathBuf, PathBuf, String) {
    let dir = setup_dir(tag);
    let rom = make_rom();
    let fnv = format!("{:016x}", fnv1a64(&rom));
    let rom_path = dir.join("synthetic.sfc");
    fs::write(&rom_path, &rom).expect("écriture ROM");
    (dir, rom_path, fnv)
}

#[test]
fn profile_hooks_margin_zero_kill_switches_and_errors() {
    let (dir, rom_path, fnv) = prepare("full");
    let profile_path = dir.join("synthetic.overrides.json");
    fs::write(&profile_path, profile_json(&fnv, 0x8000, None)).expect("écriture profil");
    let rom_str = rom_path.to_str().unwrap();
    let project = dir.join("project");
    let proj_str = project.to_str().unwrap();

    // Référence interpréteur (4:3).
    let base_out = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            rom_str,
        ],
        &[],
    );
    assert!(
        base_out.status.success(),
        "interpréteur : {}",
        String::from_utf8_lossy(&base_out.stderr)
    );
    let base = hash_lines(&base_out);
    assert_eq!(base.len(), 4);

    // Découverte automatique du profil + compilation.
    let recompile = run_cli(&["recompile", rom_str, "-o", proj_str], &[]);
    assert!(
        recompile.status.success(),
        "recompile : stdout={} stderr={}",
        String::from_utf8_lossy(&recompile.stdout),
        String::from_utf8_lossy(&recompile.stderr)
    );
    let stdout = String::from_utf8_lossy(&recompile.stdout);
    assert!(stdout.contains("Overrides : profil synth-wide"), "{stdout}");
    let manifest = fs::read_to_string(project.join("manifest.json")).unwrap();
    assert!(
        manifest.contains("\"profile_id\": \"synth-wide\""),
        "{manifest}"
    );
    let bank = fs::read_to_string(project.join("bank_00_0.c")).unwrap();
    assert!(bank.contains("/* SFC_OVERRIDE_BEGIN:synth-wide:cap-brightness */"));

    // Marge 0 : le hook est inactif → bit-identique à l'interpréteur.
    let margin0 = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "0")],
    );
    assert!(
        margin0.status.success(),
        "recompilé marge 0 : {}",
        String::from_utf8_lossy(&margin0.stderr)
    );
    assert_eq!(
        hash_lines(&margin0),
        base,
        "marge 0 doit rester 4:3 bit-identique"
    );

    // Marge 48 : le hook s'exécute et change le rendu.
    let margin48 = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "48")],
    );
    assert!(margin48.status.success());
    let wide_hashes = hash_lines(&margin48);
    assert_ne!(
        wide_hashes, base,
        "le hook avec marge 48 doit modifier le rendu"
    );

    // Kill-switch de fonctionnalité : retour au comportement natif.
    let killed = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "48"), ("SFCRECOMP_WS_CULL", "0")],
    );
    assert!(killed.status.success());
    assert_eq!(
        hash_lines(&killed),
        base,
        "kill-switch CULL doit restaurer le natif"
    );

    // Kill-switch global.
    let killed_all = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "48"), ("SFCRECOMP_WS", "0")],
    );
    assert!(killed_all.status.success());
    assert_eq!(
        hash_lines(&killed_all),
        base,
        "SFCRECOMP_WS=0 doit tout couper"
    );

    // Marge invalide : erreur explicite.
    let bad_env = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "1",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "abc")],
    );
    assert!(!bad_env.status.success());
    assert!(
        String::from_utf8_lossy(&bad_env.stderr).contains("SFCRECOMP_WS_MARGIN invalide"),
        "{}",
        String::from_utf8_lossy(&bad_env.stderr)
    );

    // Synchronisation automatique sur la géométrie PPU (M5-A2) : sans
    // SFCRECOMP_WS_MARGIN, --widescreen active la marge 48 dans les hooks.
    let interp_wide = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--widescreen",
            rom_str,
        ],
        &[],
    );
    assert!(
        interp_wide.status.success(),
        "interpréteur wide : {}",
        String::from_utf8_lossy(&interp_wide.stderr)
    );
    let wide_ref = hash_lines(&interp_wide);
    assert_ne!(wide_ref, base, "--widescreen doit élargir la frame");
    let recomp_wide = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--widescreen",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[],
    );
    assert!(recomp_wide.status.success());
    assert_ne!(
        hash_lines(&recomp_wide),
        wide_ref,
        "le hook doit voir la marge 48 synchronisée sur le PPU"
    );
    let recomp_wide_killed = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--widescreen",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[("SFCRECOMP_WS_CULL", "0")],
    );
    assert!(recomp_wide_killed.status.success());
    assert_eq!(
        hash_lines(&recomp_wide_killed),
        wide_ref,
        "kill-switch doit rendre le rendu wide identique à l'interpréteur"
    );
    // Sans --widescreen et sans marge forcée : marge PPU 0 → natif.
    let recomp_auto_4_3 = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--recompiled",
            proj_str,
            rom_str,
        ],
        &[],
    );
    assert!(recomp_auto_4_3.status.success());
    assert_eq!(hash_lines(&recomp_auto_4_3), base);

    // --no-overrides : projet vanilla, le hook n'existe pas.
    let project_vanilla = dir.join("project_vanilla");
    let vanilla = run_cli(
        &[
            "recompile",
            "--no-overrides",
            rom_str,
            "-o",
            project_vanilla.to_str().unwrap(),
        ],
        &[],
    );
    assert!(vanilla.status.success());
    let manifest_v = fs::read_to_string(project_vanilla.join("manifest.json")).unwrap();
    assert!(!manifest_v.contains("\"profile_id\""), "{manifest_v}");
    let vanilla_run = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "4",
            "--hash-frames",
            "--recompiled",
            project_vanilla.to_str().unwrap(),
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "48")],
    );
    assert!(vanilla_run.status.success());
    assert_eq!(hash_lines(&vanilla_run), base);

    // Mauvais hash ROM : échec explicite.
    let bad_hash = dir.join("badhash.json");
    fs::write(&bad_hash, profile_json("0000000000000000", 0x8000, None)).unwrap();
    let bad = run_cli(
        &[
            "recompile",
            "--overrides",
            bad_hash.to_str().unwrap(),
            rom_str,
            "-o",
            dir.join("project_bad").to_str().unwrap(),
        ],
        &[],
    );
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("destiné à une autre ROM"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );

    // Ancre absente : échec explicite.
    let missing_rule = r#"{
      "id": "bad-anchor",
      "feature": "cull",
      "kind": "insert_after",
      "file": "bank_00_0.c",
      "anchor": "ancre-absente",
      "code": "cpu->a = 0u;"
    }"#;
    let missing = dir.join("missing.json");
    fs::write(&missing, profile_json(&fnv, 0x8000, Some(missing_rule))).unwrap();
    let bad_anchor = run_cli(
        &[
            "recompile",
            "--overrides",
            missing.to_str().unwrap(),
            rom_str,
            "-o",
            dir.join("project_missing").to_str().unwrap(),
        ],
        &[],
    );
    assert!(!bad_anchor.status.success());
    assert!(
        String::from_utf8_lossy(&bad_anchor.stderr).contains("introuvable ou ambiguë"),
        "{}",
        String::from_utf8_lossy(&bad_anchor.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn explicit_replace_rule_and_foreign_profile_rejection() {
    let (dir, rom_path, fnv) = prepare("replace");
    let replace_rule = r#"{
      "id": "replace-and",
      "feature": "cull",
      "kind": "replace",
      "file": "bank_00_0.c",
      "anchor": "    /* 008021: 29 And Imm */\n    sfc_exec_readop(cpu, rt, SFC_OP_AND, SFC_MODE_IMM);",
      "replacement": "sfc_exec_readop(cpu, rt, SFC_OP_AND, SFC_MODE_IMM);\nif (sfc_ws_extra() >= 8u) { cpu->a = (uint16_t)(cpu->a & 0x03u); }"
    }"#;
    let profile = profile_with_rule(&fnv, replace_rule);
    let profile_path = dir.join("custom.json");
    fs::write(&profile_path, &profile).unwrap();
    let project = dir.join("project");
    let rom_str = rom_path.to_str().unwrap();
    let recompile = run_cli(
        &[
            "recompile",
            "--overrides",
            profile_path.to_str().unwrap(),
            "--no-patch",
            rom_str,
            "-o",
            project.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        recompile.status.success(),
        "{}",
        String::from_utf8_lossy(&recompile.stderr)
    );
    let bank = fs::read_to_string(project.join("bank_00_0.c")).unwrap();
    assert!(bank.contains("} else {"), "{bank}");
    assert!(bank.contains("sfc_exec_readop(cpu, rt, SFC_OP_AND, SFC_MODE_IMM);"));
    assert!(
        bank.matches("sfc_exec_readop(cpu, rt, SFC_OP_AND, SFC_MODE_IMM);")
            .count()
            >= 2
    );

    // Le profil n'est pas re-découvert si on le renomme : l'application
    // d'un autre profil sur le même projet généré doit échouer.
    let project2 = dir.join("project2");
    let generated = run_cli(
        &[
            "recompile",
            "--no-overrides",
            rom_str,
            "-o",
            project2.to_str().unwrap(),
        ],
        &[],
    );
    assert!(generated.status.success());
    let cart = sfcrecomp_core::cartridge::Cartridge::from_bytes(make_rom()).unwrap();
    let prof_a = sfcrecomp_recomp::OverrideProfile::from_json(&profile).unwrap();
    sfcrecomp_recomp::apply_overrides_to_project(&project2, &cart, &prof_a).unwrap();
    let mut prof_b = prof_a.clone();
    prof_b.id = "other".to_string();
    let err = sfcrecomp_recomp::apply_overrides_to_project(&project2, &cart, &prof_b).unwrap_err();
    assert!(err.contains("contient déjà"), "{err}");

    let _ = fs::remove_dir_all(&dir);
}

fn profile_with_rule(fnv: &str, rules: &str) -> String {
    format!(
        r#"{{
  "format_version": 1,
  "codegen_version": 1,
  "abi_version": 3,
  "id": "synth-wide",
  "rom": {{ "fnv1a64": "{fnv}", "len": 32768 }},
  "features": ["cull"],
  "rules": [ {rules} ]
}}"#
    )
}

#[test]
fn applies_profile_from_explicit_path_and_shows_summary() {
    let (dir, rom_path, fnv) = prepare("explicit");
    let profile_path = dir.join("explicit.json");
    let rule = r#"{
      "id": "cap-brightness",
      "feature": "cull",
      "kind": "insert_after",
      "file": "bank_00_0.c",
      "anchor": "    /* 008021: 29 And Imm */\n    sfc_exec_readop(cpu, rt, SFC_OP_AND, SFC_MODE_IMM);",
      "code": "if (sfc_ws_extra() >= 8u) { cpu->a = (uint16_t)(cpu->a & 0x07u); }"
    }"#;
    fs::write(&profile_path, profile_with_rule(&fnv, rule)).unwrap();
    let project = dir.join("project");
    let out = run_cli(
        &[
            "recompile",
            "--overrides",
            profile_path.to_str().unwrap(),
            rom_path.to_str().unwrap(),
            "-o",
            project.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Overrides : profil synth-wide"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// ROM LoROM qui fixe WRAM $7E:0010 = 1 puis boucle en affichant une
/// luminosité 15 (modifiable par un hook inséré après AND #$0F à $801F).
fn make_gated_rom() -> (Vec<u8>, String) {
    let mut rom = vec![0u8; 0x8000];
    let mut code = vec![
        0xA9, 0x80, 0x8D, 0x00, 0x21, // forced blank
        0xA9, 0x00, 0x8D, 0x21, 0x21, // CGRAM addr 0
        0xA9, 0x1F, 0x8D, 0x22, 0x21, // rouge low
        0xA9, 0x00, 0x8D, 0x22, 0x21, // rouge high
        0xA9, 0x0F, 0x8D, 0x00, 0x21, // display on, brightness 15
        0xA9, 0x01, 0x85, 0x10, // LDA #1 ; STA $10 (WRAM $0010 = 1)
        0xA9, 0x0F, // LDA #$0F
    ];
    let loop_offset = code.len();
    code.extend_from_slice(&[
        0x29, 0x0F, // AND #$0F
        0x8D, 0x00, 0x21, // STA $2100
        0x80, 0x00, // BRA loop (opérande patchée)
    ]);
    let loop_addr = 0x8000 + loop_offset as i32;
    let next_pc = 0x8000 + code.len() as i32;
    let rel = (loop_addr - next_pc) as i8;
    let bra_operand = code.len() - 1;
    code[bra_operand] = rel as u8;
    let pc = 0x8000 + loop_offset;
    rom[..code.len()].copy_from_slice(&code);
    let h = &mut rom[0x7FC0..0x8000];
    h[..12].copy_from_slice(b"GATED RECOMP");
    h[0x15] = 0x20;
    h[0x17] = 0x05;
    h[0x19] = 0x01;
    h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
    let anchor = format!(
        "    /* {:06x}: 29 And Imm */\n    sfc_exec_readop(cpu, rt, SFC_OP_AND, SFC_MODE_IMM);",
        pc
    );
    (rom, anchor)
}

fn gated_profile_json(fnv: &str, anchor: &str, gate_value: u8) -> String {
    let escaped = anchor
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!(
        r#"{{
  "format_version": 1,
  "codegen_version": 1,
  "abi_version": 3,
  "id": "synth-gated",
  "rom": {{ "fnv1a64": "{fnv}", "len": 32768 }},
  "features": ["cull"],
  "gates": [
    {{
      "feature": "cull",
      "all": [{{ "kind": "wram8", "addr": "7E0010", "op": "eq", "value": {gate_value} }}]
    }}
  ],
  "rules": [
    {{
      "id": "cap-brightness",
      "feature": "cull",
      "kind": "insert_after",
      "file": "bank_00_0.c",
      "anchor": "{escaped}",
      "code": "if (sfc_ws_extra() >= 8u) {{ cpu->a = (uint16_t)(cpu->a & 0x07u); }}"
    }}
  ]
}}"#
    )
}

#[test]
fn scene_gate_enables_hook_only_when_condition_matches() {
    let dir = setup_dir("gate");
    let (rom, anchor) = make_gated_rom();
    let fnv = format!("{:016x}", fnv1a64(&rom));
    let rom_path = dir.join("gated.sfc");
    fs::write(&rom_path, &rom).unwrap();
    let rom_str = rom_path.to_str().unwrap();
    let base_out = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "3",
            "--hash-frames",
            rom_str,
        ],
        &[],
    );
    assert!(
        base_out.status.success(),
        "{}",
        String::from_utf8_lossy(&base_out.stderr)
    );
    let base = hash_lines(&base_out);
    assert_eq!(base.len(), 3);

    // Porte vraie (WRAM $10 == 1) : le hook s'active avec marge 48.
    let gate_on_profile = dir.join("gate_on.json");
    fs::write(&gate_on_profile, gated_profile_json(&fnv, &anchor, 1)).unwrap();
    let proj_on = dir.join("proj_on");
    let rec_on = run_cli(
        &[
            "recompile",
            "--overrides",
            gate_on_profile.to_str().unwrap(),
            rom_str,
            "-o",
            proj_on.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        rec_on.status.success(),
        "{}",
        String::from_utf8_lossy(&rec_on.stderr)
    );
    let manifest = fs::read_to_string(proj_on.join("manifest.json")).unwrap();
    assert!(manifest.contains("\"gates\""), "{manifest}");
    let run_on = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "3",
            "--hash-frames",
            "--recompiled",
            proj_on.to_str().unwrap(),
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "48")],
    );
    assert!(run_on.status.success());
    assert_ne!(
        hash_lines(&run_on),
        base,
        "porte vraie : le hook doit modifier le rendu"
    );
    // Le kill-switch env reste prioritaire sur une porte vraie.
    let run_killed = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "3",
            "--hash-frames",
            "--recompiled",
            proj_on.to_str().unwrap(),
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "48"), ("SFCRECOMP_WS_CULL", "0")],
    );
    assert!(run_killed.status.success());
    assert_eq!(hash_lines(&run_killed), base);

    // Porte fausse (WRAM $10 == 2) : fail-closed, hook inactif malgré marge 48.
    let gate_off_profile = dir.join("gate_off.json");
    fs::write(&gate_off_profile, gated_profile_json(&fnv, &anchor, 2)).unwrap();
    let proj_off = dir.join("proj_off");
    let rec_off = run_cli(
        &[
            "recompile",
            "--overrides",
            gate_off_profile.to_str().unwrap(),
            rom_str,
            "-o",
            proj_off.to_str().unwrap(),
        ],
        &[],
    );
    assert!(rec_off.status.success());
    let run_off = run_cli(
        &[
            "run",
            "--headless",
            "--frames",
            "3",
            "--hash-frames",
            "--recompiled",
            proj_off.to_str().unwrap(),
            rom_str,
        ],
        &[("SFCRECOMP_WS_MARGIN", "48")],
    );
    assert!(run_off.status.success());
    assert_eq!(
        hash_lines(&run_off),
        base,
        "porte fausse : le hook doit rester coupé (fail-closed)"
    );
    let _ = fs::remove_dir_all(&dir);
}

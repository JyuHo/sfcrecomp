//! Validation de l'interpréteur SPC700 contre SingleStepTests/spc700.
//!
//! Les fichiers JSON sont cherchés dans `tests/roms/spc700-json/v1` ou
//! `SFCRECOMP_SPC_TESTS_DIR` (répertoire `v1`). Test ignoré par défaut si le
//! répertoire est absent : définir `SFCRECOMP_RUN_SPC_TESTS=1`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use sfcrecomp_core::apu::Apu;

const MAX_REPORTED_FAILURES_PER_FILE: usize = 2;

#[derive(Debug, Deserialize)]
struct Snapshot {
    pc: u16,
    a: u8,
    x: u8,
    y: u8,
    sp: u8,
    psw: u8,
    ram: Vec<(u32, u8)>,
}

#[derive(Debug, Deserialize)]
struct TestCase {
    name: String,
    initial: Snapshot,
    #[serde(rename = "final")]
    final_state: Snapshot,
    cycles: Vec<serde_json::Value>,
}

fn run_file(path: &Path) -> Result<(usize, usize), String> {
    let data = fs::read_to_string(path).map_err(|e| format!("lecture {}: {e}", path.display()))?;
    let cases: Vec<TestCase> =
        serde_json::from_str(&data).map_err(|e| format!("JSON {}: {e}", path.display()))?;
    let mut failed = 0usize;
    let mut failures = Vec::new();
    let total = cases.len();
    for tc in &cases {
        let init = &tc.initial;
        let mut apu = Apu::new();
        apu.aram.fill(0);
        for (addr, val) in &init.ram {
            apu.aram[*addr as usize & 0xFFFF] = *val;
        }
        apu.force_state_for_test(init.pc, init.a, init.x, init.y, init.sp, init.psw);
        let c0 = apu.cycles;
        apu.step_for_test();
        let exp = &tc.final_state;
        let mut diffs = Vec::new();
        let got_cycles = apu.cycles - c0;
        if got_cycles != tc.cycles.len() as u64 {
            diffs.push(format!(
                "cycles: attendu {}, obtenu {}",
                tc.cycles.len(),
                got_cycles
            ));
        }
        for (name, e, a) in [
            ("pc", exp.pc as u32, apu.pc as u32),
            ("a", exp.a as u32, apu.a as u32),
            ("x", exp.x as u32, apu.x as u32),
            ("y", exp.y as u32, apu.y as u32),
            ("sp", exp.sp as u32, apu.sp as u32),
            ("psw", exp.psw as u32, apu.psw as u32),
        ] {
            if e != a {
                diffs.push(format!("{name}: attendu 0x{e:x}, obtenu 0x{a:x}"));
            }
        }
        for (addr, expected) in &exp.ram {
            let actual = apu.aram[*addr as usize & 0xFFFF];
            if actual != *expected {
                diffs.push(format!(
                    "ram[0x{:04x}]: attendu 0x{expected:02x}, obtenu 0x{actual:02x}",
                    addr & 0xFFFF
                ));
            }
        }
        if !diffs.is_empty() {
            failed += 1;
            if failures.len() < MAX_REPORTED_FAILURES_PER_FILE {
                failures.push(format!("test '{}': {}", tc.name, diffs.join("; ")));
            }
        }
    }
    if failed > 0 {
        Err(format!(
            "{} : {failed}/{total} échecs\n  {}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            failures.join("\n  ")
        ))
    } else {
        Ok((total, 0))
    }
}

fn tests_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SFCRECOMP_SPC_TESTS_DIR") {
        let p = PathBuf::from(p);
        if p.join("v1").is_dir() {
            return Some(p.join("v1"));
        }
        if p.is_dir() {
            return Some(p);
        }
    }
    [
        PathBuf::from("../../tests/roms/spc700-json/v1"),
        PathBuf::from("tests/roms/spc700-json/v1"),
    ]
    .into_iter()
    .find(|c| c.is_dir())
}

#[test]
fn single_step_spc700() {
    let Some(dir) = tests_dir() else {
        eprintln!("SPC700 JSON absents : test ignoré");
        return;
    };
    if std::env::var_os("SFCRECOMP_RUN_SPC_TESTS").is_none()
        && std::env::var_os("SFCRECOMP_SPC_TESTS_DIR").is_none()
    {
        eprintln!("SFCRECOMP_RUN_SPC_TESTS non défini : test ignoré");
        return;
    }
    let filter = std::env::var("SFCRECOMP_SPC_TESTS_FILTER").ok();
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("lecture répertoire tests SPC700")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    if let Some(f) = filter {
        files.retain(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains(&f))
        });
    }
    let mut total = 0usize;
    let mut errors = Vec::new();
    let mut by_opcode: HashMap<String, usize> = HashMap::new();
    for path in &files {
        match run_file(path) {
            Ok((n, _)) => total += n,
            Err(e) => {
                by_opcode.insert(path.file_stem().unwrap().to_string_lossy().into_owned(), 1);
                errors.push(e);
            }
        }
    }
    if !errors.is_empty() {
        panic!(
            "{} fichiers en échec sur {}, {} cas réussis :\n{}\nOpérateurs en échec : {:?}",
            errors.len(),
            files.len(),
            total,
            errors.join("\n"),
            {
                let mut v: Vec<_> = by_opcode.into_keys().collect();
                v.sort();
                v
            }
        );
    }
    eprintln!("SPC700 : {} fichiers, {total} cas, 0 échec", files.len());
}

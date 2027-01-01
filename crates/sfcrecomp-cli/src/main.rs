//! Interface en ligne de commande de `sfcrecomp`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use sfcrecomp_core::cartridge::Cartridge;
use sfcrecomp_core::cheats::{CheatSet, discover_cheat_file, load_cheat_file};
use sfcrecomp_core::cpu::HaltState;
use sfcrecomp_core::disasm::{self, DisasmInstruction, DisasmMode, SymbolMap};
use sfcrecomp_core::hash_db::{RomDatabase, RomIdentity};
use sfcrecomp_core::replay::Replay;
use sfcrecomp_core::rom_patch::{PatchFormat, apply_patch, discover_patch};
use sfcrecomp_core::widescreen::{WidescreenConfig, WsMode, discover_bso, parse_bso};
use sfcrecomp_core::{InputDevice, Snes};

mod camera;

#[derive(Debug, Parser)]
#[command(
    name = "sfcrecomp",
    version,
    about = "Recompilateur SNES (65816 -> C11) avec cœur matériel Rust et frontend SDL3"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Command {
    /// Exécute une ROM avec l'interpréteur (headless ou fenêtre SDL3).
    Run {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Désactive la vidéo, l'audio et les entrées (sortie texte).
        #[arg(long)]
        headless: bool,
        /// Nombre de frames à exécuter avant de s'arrêter (défaut headless : 60).
        #[arg(long)]
        frames: Option<u32>,
        /// Émet les hashes de frames au format du harnais Mesen2
        /// (`HASH <frame> <hex>` puis `DONE ...`).
        #[arg(long)]
        hash_frames: bool,
        /// Écrit la dernière frame en RGB24 brut (256×239×3 ou 512×478×3
        /// octets en natif ; 352×224×3 ou 704×448×3 en widescreen).
        #[arg(long)]
        dump_frame: Option<PathBuf>,
        /// Écrit la sortie audio S-DSP en WAV PCM16 stéréo 32 040 Hz.
        #[arg(long)]
        dump_audio: Option<PathBuf>,
        /// Trace JSON Lines par frame de l'état PPU (BGMODE/BGSC/HOFS/VOFS/
        /// OAM/HDMAEN, dimensions, hash OAM) pour diagnostiquer scènes et
        /// hooks widescreen.
        #[arg(long)]
        trace_ppu: Option<PathBuf>,
        /// Écrit chaque frame en RGB24 brut dans ce répertoire
        /// (`frame_000001.rgb`, …) pour captures/diffs image par image.
        #[arg(long)]
        dump_frames: Option<PathBuf>,
        /// Périphérique du port manette 1 (défaut : standard).
        #[arg(long, value_enum, default_value = "standard")]
        port1: PortDeviceArg,
        /// Périphérique du port manette 2 (défaut : standard).
        #[arg(long, value_enum, default_value = "standard")]
        port2: PortDeviceArg,
        /// Répertoire d'un projet recompilé (`sfcrecomp recompile`) à utiliser
        /// en priorité, avec repli interpréteur sur les blocs non compilés.
        #[arg(long)]
        recompiled: Option<PathBuf>,
        /// Active l'extension horizontale 16:9 du PPU (352×224, BG élargis
        /// sur les côtés, sans patch de gameplay ; headless). Écrase le mode
        /// `w0` (off) d'un fichier .bso associé.
        #[arg(long)]
        widescreen: bool,
        /// Fichier .bso de réglages widescreen au format bsnes-hd (défaut :
        /// `<rom>.bso` découvert automatiquement à côté de la ROM).
        #[arg(long)]
        bso: Option<PathBuf>,
        /// Patch IPS/BPS à appliquer en mémoire avant exécution (défaut :
        /// `<rom>.bps` ou `<rom>.ips` découvert automatiquement).
        #[arg(long)]
        patch: Option<PathBuf>,
        /// Ignore le patch IPS/BPS découvert automatiquement à côté de la ROM.
        #[arg(long, conflicts_with = "patch")]
        no_patch: bool,
        /// Charge un snapshot d'état déterministe (`save_state`) avant
        /// l'exécution (headless ou fenêtré).
        #[arg(long)]
        load_state: Option<PathBuf>,
        /// Écrit un snapshot d'état déterministe (`save_state`) à la fin de
        /// l'exécution.
        #[arg(long)]
        save_state: Option<PathBuf>,
        /// Preset de shader GLSL RetroArch (`.glslp`, ex. crt-royal) pour le
        /// rendu fenêtré (backend OpenGL 3.3 ; ignoré en headless).
        #[arg(long)]
        shader: Option<PathBuf>,
        /// Script d'entrées headless (`boutons:frames ...`, même format que
        /// `scan-camera`, ex. `none:60 start:2 right:120`).
        #[arg(long)]
        input: Option<String>,
        /// Fichier contenant un script d'entrées headless (`#` commentaires
        /// et retours à la ligne acceptés).
        #[arg(long, conflicts_with = "input")]
        input_file: Option<PathBuf>,
        /// Code de triche Game Genie (`XXXX-XXXX` ou `gg:CODE`) ou Pro Action
        /// Replay (`AAAAAAVV` ou `par:CODE`) ; répétable, plusieurs codes
        /// séparés par `,` ou `+`.
        #[arg(long = "cheat", value_name = "CODE")]
        cheat: Vec<String>,
        /// Fichier de codes de triche (`#` commentaires, préfixes `gg:`/`par:`
        /// acceptés). Par défaut, `<rom>.cheats` est découvert si aucun
        /// `--cheat` n'est fourni.
        #[arg(long = "cheat-file", value_name = "FILE")]
        cheat_file: Option<PathBuf>,
        /// Enregistre les entrées des manettes standard dans un replay
        /// déterministe (`--headless`).
        #[arg(long = "replay-save", value_name = "FILE")]
        replay_save: Option<PathBuf>,
        /// Rejoue un replay déterministe (`--headless`) ; incompatible avec
        /// `--input`/`--input-file` et `--load-state`.
        #[arg(long = "replay-load", value_name = "FILE")]
        replay_load: Option<PathBuf>,
        /// Point(s) d'arrêt (`--headless`) : adresse CPU 24 bits (`008000`,
        /// `00:8000`), option répétable et/ou séparée par des virgules.
        #[arg(long = "break", value_name = "ADDR24", value_delimiter = ',')]
        breakpoints: Vec<String>,
        /// Affiche N instructions autour du point d'arrêt atteint
        /// (`--headless`, avec `--break`).
        #[arg(long = "disasm-break", value_name = "N")]
        disasm_break: Option<usize>,
        /// Fichier de symboles WLA-DX `.sym` pour annoter le désassemblage
        /// autour d'un point d'arrêt (`--headless`).
        #[arg(long = "sym", value_name = "FILE")]
        sym: Option<PathBuf>,
    },
    /// Désassemble la ROM 65816 autour d'un PC (vecteur reset par défaut).
    Disasm {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Adresse CPU 24 bits de départ (`008000`, `00:8000`, `$00:8000`).
        #[arg(long = "pc", value_name = "ADDR24")]
        pc: Option<String>,
        /// Nombre d'instructions à afficher (défaut : 16).
        #[arg(long = "count", default_value_t = 16)]
        count: usize,
        /// Fichier de symboles WLA-DX `.sym` pour annoter les cibles.
        #[arg(long = "sym", value_name = "FILE")]
        sym: Option<PathBuf>,
        /// Patch IPS/BPS à appliquer avant désassemblage.
        #[arg(long = "patch", value_name = "FILE", conflicts_with = "no_patch")]
        patch: Option<PathBuf>,
        /// Ignore le patch IPS/BPS découvert automatiquement.
        #[arg(long = "no-patch")]
        no_patch: bool,
        /// Désassemble en mode natif (E=0) au lieu du mode émulation (reset).
        #[arg(long = "native")]
        native: bool,
        /// Mode natif avec accumulateur/mémoire 16 bits (M=16).
        #[arg(long = "m16")]
        m16: bool,
        /// Mode natif avec index X/Y 16 bits (X=16).
        #[arg(long = "x16")]
        x16: bool,
    },
    /// Mesure les performances headless (fps, ms/frame, ratio temps réel).
    Bench {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Nombre de frames mesurées (défaut : 300).
        #[arg(long, default_value_t = 300)]
        frames: u32,
        /// Nombre de frames de chauffe non mesurées (défaut : 30).
        #[arg(long, default_value_t = 30)]
        warmup: u32,
        /// Projet recompilé (`sfcrecomp recompile`) à mesurer au lieu de
        /// l'interpréteur.
        #[arg(long)]
        recompiled: Option<PathBuf>,
        /// Active l'extension horizontale 16:9 du PPU.
        #[arg(long)]
        widescreen: bool,
        /// Fichier `.bso` (défaut : découverte `<rom>.bso`).
        #[arg(long)]
        bso: Option<PathBuf>,
        /// Patch IPS/BPS à appliquer avant le banc (défaut : découverte).
        #[arg(long, conflicts_with = "no_patch")]
        patch: Option<PathBuf>,
        /// Ignore le patch IPS/BPS découvert automatiquement.
        #[arg(long)]
        no_patch: bool,
        /// Sortie JSON sur une ligne (pour scripts/comparaisons).
        #[arg(long)]
        json: bool,
    },
    /// Recompile une ROM 65816 en C11 (M4).
    Recompile {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Répertoire de sortie du projet C généré.
        #[arg(short, long)]
        output: PathBuf,
        /// Patch IPS/BPS à appliquer avant analyse/recompilation (défaut :
        /// `<rom>.bps` ou `<rom>.ips` découvert automatiquement).
        #[arg(long)]
        patch: Option<PathBuf>,
        /// Ignore le patch IPS/BPS découvert automatiquement.
        #[arg(long, conflicts_with = "patch")]
        no_patch: bool,
        /// Profil d'overrides/hooks JSON à appliquer au C généré (défaut :
        /// `<rom>.overrides.json` découvert automatiquement à côté de la ROM).
        #[arg(long)]
        overrides: Option<PathBuf>,
        /// Ignore le profil d'overrides découvert automatiquement.
        #[arg(long, conflicts_with = "overrides")]
        no_overrides: bool,
        /// Fichier de symboles WLA-DX `.sym` à cartographier vers les blocs C
        /// générés (`symbols.json` dans le répertoire de sortie).
        #[arg(long)]
        sym: Option<PathBuf>,
    },
    /// Scanne la WRAM pendant N frames pour repérer les variables caméra
    /// corrélées au défilement BG1 (H/V) ; script d'entrées optionnel.
    ScanCamera {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Nombre de frames à observer (défaut : 300).
        #[arg(long, default_value_t = 300)]
        frames: u32,
        /// Script d'entrées : « boutons:frames ... » (ex. `none:60 right:120 right+a:60`).
        #[arg(long)]
        input: Option<String>,
        /// Fichier contenant un script d'entrées (`#` commentaires acceptés).
        #[arg(long, conflicts_with = "input")]
        input_file: Option<PathBuf>,
        /// Fichier de symboles WLA-DX `.sym` pour annoter les adresses WRAM.
        #[arg(long)]
        sym: Option<PathBuf>,
        /// Nombre de candidats affichés (défaut : 10).
        #[arg(long, default_value_t = 10)]
        top: usize,
        /// Patch IPS/BPS à appliquer avant l'analyse (défaut : découverte).
        #[arg(long)]
        patch: Option<PathBuf>,
        /// Ignore le patch IPS/BPS découvert automatiquement.
        #[arg(long, conflicts_with = "patch")]
        no_patch: bool,
        /// Répertoire d'un projet recompilé à utiliser.
        #[arg(long)]
        recompiled: Option<PathBuf>,
    },
    /// Interface graphique : bibliothèque de ROMs, réglages et lancement de jeux
    /// (UI maison SDL3 ; option A).
    Library {
        /// Dossiers de ROMs à ajouter à la bibliothèque (persistés dans
        /// `library.conf` ; sans argument, utilise les dossiers déjà enregistrés).
        dirs: Vec<PathBuf>,
    },
    /// Affiche l'identité d'une ROM (CRC32/SHA-1/SHA-256) et l'éventuelle
    /// correspondance dans un DAT No-Intro/Redump local.
    Identify {
        /// Chemin de la ROM (.sfc / .smc).
        rom: PathBuf,
        /// Patch IPS/BPS à appliquer avant identification (défaut : découverte).
        #[arg(long)]
        patch: Option<PathBuf>,
        /// Ignore le patch IPS/BPS découvert automatiquement.
        #[arg(long, conflicts_with = "patch")]
        no_patch: bool,
        /// Fichier DAT XML No-Intro/Redump local (jamais embarqué).
        #[arg(long)]
        dat: Option<PathBuf>,
    },
    /// Lance les tests de validation disponibles (M1+).
    Test {
        /// Filtre optionnel sur le nom des tests.
        filter: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum PortDeviceArg {
    Standard,
    Mouse,
    Multitap,
    Superscope,
    None,
}

impl From<PortDeviceArg> for InputDevice {
    fn from(value: PortDeviceArg) -> Self {
        match value {
            PortDeviceArg::Standard => InputDevice::Standard,
            PortDeviceArg::Mouse => InputDevice::Mouse,
            PortDeviceArg::Multitap => InputDevice::Multitap,
            PortDeviceArg::Superscope => InputDevice::SuperScope,
            PortDeviceArg::None => InputDevice::None,
        }
    }
}

/// Charge le script d'entrées depuis `--input` ou `--input-file`.
fn load_input_text(
    input: Option<String>,
    file: Option<&std::path::Path>,
) -> Result<Option<String>, String> {
    match file {
        Some(path) => std::fs::read_to_string(path)
            .map(Some)
            .map_err(|e| format!("lecture script {}: {e}", path.display())),
        None => Ok(input),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::Run {
            rom,
            headless,
            frames,
            hash_frames,
            dump_frame,
            dump_audio,
            trace_ppu,
            dump_frames,
            port1,
            port2,
            recompiled,
            widescreen,
            bso,
            patch,
            no_patch,
            load_state,
            save_state,
            shader,
            input,
            input_file,
            cheat,
            cheat_file,
            replay_save,
            replay_load,
            breakpoints,
            disasm_break,
            sym,
        } => {
            if headless && shader.is_some() {
                eprintln!("sfcrecomp: --shader ignoré en mode headless");
            }
            let input_text = match load_input_text(input, input_file.as_deref()) {
                Ok(text) => text,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    return ExitCode::from(1);
                }
            };
            let (cheats, cheat_source) = match resolve_cheats(&rom, &cheat, cheat_file.as_deref()) {
                Ok(v) => v,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    return ExitCode::from(1);
                }
            };
            let breakpoint_addrs = match parse_breakpoints(&breakpoints) {
                Ok(v) => v,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    return ExitCode::from(1);
                }
            };
            if disasm_break.is_some() && breakpoint_addrs.is_empty() {
                eprintln!("sfcrecomp: --disasm-break nécessite au moins un --break");
                return ExitCode::from(1);
            }
            let symbols = match sym.as_deref() {
                Some(path) => match load_symbol_map(path) {
                    Ok(map) => Some(map),
                    Err(msg) => {
                        eprintln!("sfcrecomp: {msg}");
                        return ExitCode::from(1);
                    }
                },
                None => None,
            };
            let result = if headless {
                run_headless(
                    &rom,
                    frames,
                    hash_frames,
                    dump_frame.as_deref(),
                    dump_audio.as_deref(),
                    trace_ppu.as_deref(),
                    dump_frames.as_deref(),
                    input_text.as_deref(),
                    port1,
                    port2,
                    recompiled.as_deref(),
                    widescreen,
                    bso.as_deref(),
                    patch.as_deref(),
                    no_patch,
                    load_state.as_deref(),
                    save_state.as_deref(),
                    &cheats,
                    cheat_source.as_deref(),
                    replay_save.as_deref(),
                    replay_load.as_deref(),
                    &breakpoint_addrs,
                    disasm_break,
                    symbols.as_ref(),
                )
            } else if hash_frames
                || dump_frame.is_some()
                || dump_audio.is_some()
                || trace_ppu.is_some()
                || dump_frames.is_some()
                || input_text.is_some()
                || replay_save.is_some()
                || replay_load.is_some()
                || !breakpoint_addrs.is_empty()
                || disasm_break.is_some()
                || symbols.is_some()
            {
                Err(
                    "--hash-frames, --dump-frame, --dump-audio, --trace-ppu, --dump-frames, --input/--input-file, --replay-save/--replay-load, --break, --disasm-break et --sym nécessitent --headless"
                        .to_string(),
                )
            } else {
                run_gui(
                    &rom,
                    frames.map(u64::from),
                    port1,
                    port2,
                    recompiled.as_deref(),
                    bso.as_deref(),
                    patch.as_deref(),
                    no_patch,
                    load_state.as_deref(),
                    save_state.as_deref(),
                    shader.as_deref(),
                    &cheats,
                    cheat_source.as_deref(),
                )
            };
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    ExitCode::from(1)
                }
            }
        }
        Command::Bench {
            rom,
            frames,
            warmup,
            recompiled,
            widescreen,
            bso,
            patch,
            no_patch,
            json,
        } => match run_benchmark(
            &rom,
            frames,
            warmup,
            recompiled.as_deref(),
            widescreen,
            bso.as_deref(),
            patch.as_deref(),
            no_patch,
            json,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("sfcrecomp: {msg}");
                ExitCode::from(1)
            }
        },
        Command::Disasm {
            rom,
            pc,
            count,
            sym,
            patch,
            no_patch,
            native,
            m16,
            x16,
        } => match run_disasm(
            &rom,
            pc.as_deref(),
            count,
            sym.as_deref(),
            patch.as_deref(),
            no_patch,
            native,
            m16,
            x16,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("sfcrecomp: {msg}");
                ExitCode::from(1)
            }
        },
        Command::Recompile {
            rom,
            output,
            patch,
            no_patch,
            overrides,
            no_overrides,
            sym,
        } => {
            let result = (|| -> Result<(), String> {
                let (cart, patch_info) =
                    load_cartridge_with_patch(&rom, patch.as_deref(), no_patch)?;
                if let Some(info) = &patch_info {
                    println!(
                        "Patch : {} ({}) appliqué avant recompilation",
                        info.path.display(),
                        info.format
                    );
                }
                let profile_path = if no_overrides {
                    None
                } else if let Some(path) = overrides {
                    Some(path)
                } else {
                    sfcrecomp_recomp::discover_override_profile(&rom)
                };
                let sym_table = match &sym {
                    Some(sym_path) => Some(sfcrecomp_recomp::SymbolTable::load(sym_path)?),
                    None => None,
                };
                let report = sfcrecomp_recomp::recompile_cart_with_overrides(
                    &cart,
                    &output,
                    profile_path.as_deref(),
                )?;
                let total_instr: u32 = report.manifest.blocks.iter().map(|b| b.instructions).sum();
                println!("ROM : {}", rom.display());
                if let Some(ov) = &report.manifest.overrides {
                    println!(
                        "Overrides : profil {} ({} règle(s), {} fonctionnalité(s))",
                        ov.profile_id,
                        ov.rules.len(),
                        ov.features.len(),
                    );
                }
                println!(
                    "Projet C généré : {} ({} blocs, {} instructions, ABI v{}, ROM fnv1a64={})",
                    report.output_dir.display(),
                    report.manifest.blocks.len(),
                    total_instr,
                    report.manifest.abi_version,
                    report.manifest.rom_fnv1a64
                );
                println!(
                    "Bibliothèque : {} (compilée avec {})",
                    report.library_path.display(),
                    report.compiler
                );
                if let Some(table) = &sym_table {
                    let mapping = table.map_to_manifest(&report.manifest);
                    let json = serde_json::to_string_pretty(&mapping)
                        .map_err(|e| format!("sérialisation symbols.json : {e}"))?;
                    let mapping_path = report.output_dir.join("symbols.json");
                    std::fs::write(&mapping_path, json)
                        .map_err(|e| format!("écriture {} : {e}", mapping_path.display()))?;
                    println!(
                        "Symboles : {} ({} mappés) → {}",
                        mapping.symbol_count,
                        mapping.mapped_count,
                        mapping_path.display()
                    );
                }
                Ok(())
            })();
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    ExitCode::from(1)
                }
            }
        }
        Command::ScanCamera {
            rom,
            frames,
            input,
            input_file,
            sym,
            top,
            patch,
            no_patch,
            recompiled,
        } => {
            let input_text = match load_input_text(input, input_file.as_deref()) {
                Ok(text) => text,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    return ExitCode::from(1);
                }
            };
            match run_scan_camera(
                &rom,
                frames,
                input_text.as_deref(),
                sym.as_deref(),
                top,
                patch.as_deref(),
                no_patch,
                recompiled.as_deref(),
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(msg) => {
                    eprintln!("sfcrecomp: {msg}");
                    ExitCode::from(1)
                }
            }
        }
        Command::Library { dirs } => match run_library(&dirs) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("sfcrecomp: {msg}");
                ExitCode::from(1)
            }
        },
        Command::Identify {
            rom,
            patch,
            no_patch,
            dat,
        } => match run_identify(&rom, patch.as_deref(), no_patch, dat.as_deref()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("sfcrecomp: {msg}");
                ExitCode::from(1)
            }
        },
        Command::Test { filter } => not_yet_implemented(
            "test",
            "M1",
            &format!("filter={}", filter.as_deref().unwrap_or("<aucun>")),
        ),
    }
}

/// Analyse une adresse CPU 24 bits (`008000`, `00:8000`, `$00:8000`,
/// `0x008000`).
fn parse_addr24(text: &str) -> Result<u32, String> {
    let raw = text.trim();
    if raw.is_empty() {
        return Err(
            "adresse 24 bits vide (formats : 008000, 00:8000, $00:8000, 0x008000)".to_string(),
        );
    }
    let s = raw
        .strip_prefix('$')
        .or_else(|| raw.strip_prefix("0x"))
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    if let Some((bank_s, addr_s)) = s.split_once(':') {
        if bank_s.is_empty()
            || bank_s.len() > 2
            || addr_s.is_empty()
            || addr_s.len() > 4
            || addr_s.contains(':')
            || !bank_s.chars().all(|c| c.is_ascii_hexdigit())
            || !addr_s.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(format!(
                "adresse 24 bits invalide `{text}` (formats : 008000, 00:8000, $00:8000, 0x008000)"
            ));
        }
        let bank =
            u8::from_str_radix(bank_s, 16).map_err(|_| format!("banque invalide dans `{text}`"))?;
        let addr = u16::from_str_radix(addr_s, 16)
            .map_err(|_| format!("adresse invalide dans `{text}`"))?;
        return Ok(((bank as u32) << 16) | addr as u32);
    }
    if s.is_empty() || s.len() > 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!(
            "adresse 24 bits invalide `{text}` (formats : 008000, 00:8000, $00:8000, 0x008000)"
        ));
    }
    u32::from_str_radix(s, 16).map_err(|_| format!("adresse 24 bits invalide `{text}`"))
}

fn parse_breakpoints(specs: &[String]) -> Result<BTreeSet<u32>, String> {
    let mut out = BTreeSet::new();
    for spec in specs {
        for part in spec.split(',') {
            let addr = parse_addr24(part).map_err(|e| format!("--break : {e}"))?;
            out.insert(addr);
        }
    }
    Ok(out)
}

fn load_symbol_map(path: &std::path::Path) -> Result<SymbolMap, String> {
    let table = sfcrecomp_recomp::SymbolTable::load(path)?;
    let mut map = BTreeMap::new();
    for sym in table.symbols {
        map.entry(sym.pc24()).or_insert(sym.name);
    }
    Ok(map)
}

#[allow(clippy::too_many_arguments)]
fn run_benchmark(
    rom: &std::path::Path,
    frames: u32,
    warmup: u32,
    recompiled: Option<&std::path::Path>,
    widescreen: bool,
    bso: Option<&std::path::Path>,
    patch: Option<&std::path::Path>,
    no_patch: bool,
    json: bool,
) -> Result<(), String> {
    if frames == 0 {
        return Err("--frames doit être >= 1 pour le banc d'essai".to_string());
    }
    let (cart, patch_info) = load_cartridge_with_patch(rom, patch, no_patch)?;
    let mut snes = Snes::new(cart, None);
    let (bso_source, widescreen_config) = resolve_widescreen_config(rom, bso, widescreen);
    snes.bus.ppu.set_widescreen_config(widescreen_config);
    if let Some(dir) = recompiled {
        sfcrecomp_recomp::attach_recompiled(&mut snes, dir)?;
    }
    snes.bus.ppu.set_widescreen(widescreen);
    snes.reset();
    let warmup_target = snes.frames() + u64::from(warmup);
    let mut warmup_guard = 0u64;
    while snes.frames() < warmup_target {
        snes.step();
        warmup_guard += 1;
        if snes.cpu.halt == sfcrecomp_core::cpu::HaltState::Stopped {
            break;
        }
        if warmup_guard > 200_000_000 {
            return Err("chauffe du banc interrompue (limite de pas atteinte)".to_string());
        }
    }
    let start_frames = snes.frames();
    let target = start_frames + u64::from(frames);
    let mut last_frame = snes.frames();
    let mut frame_t0 = Instant::now();
    let wall_t0 = Instant::now();
    let mut durations_ms: Vec<f64> = Vec::with_capacity(frames as usize);
    let mut loop_guard = 0u64;
    while snes.frames() < target {
        snes.step();
        loop_guard += 1;
        if snes.frames() != last_frame {
            let now = Instant::now();
            durations_ms.push(now.duration_since(frame_t0).as_secs_f64() * 1000.0);
            frame_t0 = now;
            last_frame = snes.frames();
        }
        if snes.cpu.halt == sfcrecomp_core::cpu::HaltState::Stopped {
            break;
        }
        if loop_guard > 500_000_000 {
            return Err("mesure du banc interrompue (limite de pas atteinte)".to_string());
        }
    }
    let elapsed = wall_t0.elapsed().as_secs_f64().max(1e-9);
    let measured = durations_ms.len();
    if measured == 0 {
        return Err("aucune frame exécutée (CPU arrêté avant la mesure ?)".to_string());
    }
    let fps = measured as f64 / elapsed;
    let region = snes.bus.region();
    let (frame_period, region_label) = match region {
        sfcrecomp_core::Region::Ntsc => (357_366.0 / 21_477_270.0, "NTSC 60.10 Hz"),
        sfcrecomp_core::Region::Pal => (425_566.0 / 21_281_370.0, "PAL 50.01 Hz"),
    };
    let realtime_ratio = fps * frame_period;
    let avg_ms = elapsed * 1000.0 / measured as f64;
    let mut sorted = durations_ms.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let percentile = |p: f64| -> f64 {
        let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
        sorted[idx.min(sorted.len() - 1)]
    };
    let p50 = percentile(0.5);
    let p95 = percentile(0.95);
    let (min_ms, max_ms) = (sorted[0], sorted[sorted.len() - 1]);
    let backend_json = if recompiled.is_some() {
        "recompiled"
    } else {
        "interpreter"
    };
    if json {
        let escape = |s: &str| -> String {
            s.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', " ")
        };
        println!(
            "{{\"rom\":\"{}\",\"backend\":\"{}\",\"widescreen\":{},\"region\":\"{}\",\"frames\":{},\"warmup\":{},\"elapsed_s\":{:.6},\"fps\":{:.3},\"realtime_ratio\":{:.4},\"ms_per_frame\":{:.4},\"ms_p50\":{:.4},\"ms_p95\":{:.4},\"ms_min\":{:.4},\"ms_max\":{:.4}}}",
            escape(&rom.display().to_string()),
            backend_json,
            widescreen,
            match region {
                sfcrecomp_core::Region::Ntsc => "ntsc",
                sfcrecomp_core::Region::Pal => "pal",
            },
            measured,
            warmup,
            elapsed,
            fps,
            realtime_ratio,
            avg_ms,
            p50,
            p95,
            min_ms,
            max_ms
        );
        return Ok(());
    }
    println!("Banc d'essai : {}", rom.display());
    if let Some(info) = &patch_info {
        println!("Patch : {} ({})", info.path.display(), info.format);
    }
    if let Some(source) = &bso_source {
        println!("Profil BSO : {}", source.display());
    }
    println!(
        "Backend : {}",
        match recompiled {
            Some(dir) => format!("recompilé ({})", dir.display()),
            None => "interpréteur".to_string(),
        }
    );
    println!(
        "Widescreen : {} | région : {}",
        if widescreen { "oui" } else { "non" },
        region_label
    );
    println!("Frames mesurées : {measured} (chauffe {warmup})");
    println!("Temps total : {elapsed:.3} s");
    println!(
        "Débit : {fps:.2} fps — {:.2}× temps réel ({region_label})",
        realtime_ratio
    );
    println!(
        "Par frame : moyenne {avg_ms:.3} ms | p50 {p50:.3} | p95 {p95:.3} | min {min_ms:.3} | max {max_ms:.3}"
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_disasm(
    rom: &std::path::Path,
    pc: Option<&str>,
    count: usize,
    sym: Option<&std::path::Path>,
    patch: Option<&std::path::Path>,
    no_patch: bool,
    native: bool,
    m16: bool,
    x16: bool,
) -> Result<(), String> {
    if count == 0 {
        return Err("--count doit être > 0".to_string());
    }
    let (cart, patch_info) = load_cartridge_with_patch(rom, patch, no_patch)?;
    println!("ROM : {}", rom.display());
    if let Some(info) = &patch_info {
        println!("Patch : {} ({}) appliqué", info.path.display(), info.format);
    }
    println!("Mapping : {}", cart.mapping);
    let symbols = match sym {
        Some(path) => Some(load_symbol_map(path)?),
        None => None,
    };
    let (start, from_reset) = match pc {
        Some(text) => (parse_addr24(text)?, false),
        None => (u32::from(cart.reset_vector()), true),
    };
    let bank = (start >> 16) as u8;
    let addr = start as u16;
    if cart.rom_offset(bank, addr).is_none() {
        return Err(format!(
            "adresse PC invalide ou non mappée dans la ROM : {bank:02X}:{addr:04X}"
        ));
    }
    let mode = if native || m16 || x16 {
        DisasmMode::native(m16, x16)
    } else {
        DisasmMode::emulation()
    };
    println!("Mode : {}", mode.label());
    println!(
        "PC : {bank:02X}:{addr:04X}{}",
        if from_reset { " (vecteur reset)" } else { "" }
    );
    let mut read = |a: u32| -> Option<u8> {
        cart.rom_offset((a >> 16) as u8, a as u16)
            .and_then(|offset| cart.rom.get(offset).copied())
    };
    let lines = disasm::disassemble(mode, start, count, &mut read);
    for line in &lines {
        println!("{}", disasm::render_instruction(line, symbols.as_ref()));
    }
    Ok(())
}

fn disassemble_around(snes: &Snes, pc24: u32, count: usize) -> Vec<DisasmInstruction> {
    if count == 0 {
        return Vec::new();
    }
    let mode = DisasmMode::from_cpu_state(&snes.cpu.state);
    let cart = &snes.bus.cart;
    let mut read = |a: u32| -> Option<u8> {
        cart.rom_offset((a >> 16) as u8, a as u16)
            .and_then(|offset| cart.rom.get(offset).copied())
    };
    let bank = pc24 >> 16;
    let before_wanted = count / 2;
    let mut start = pc24;
    let mut before_found = 0usize;
    if before_wanted > 0 {
        let max_back = before_wanted.saturating_mul(4).saturating_add(3).min(256);
        let mut best: Option<(usize, u32)> = None;
        for back in 1..=max_back {
            let pc16 = (pc24 as u16).wrapping_sub(back as u16);
            let cand = (bank << 16) | u32::from(pc16);
            let mut cur = cand;
            let mut k = 0usize;
            let mut aligned = false;
            while k < before_wanted {
                let inst = disasm::decode_instruction(mode, cur, &mut read);
                if !inst.valid {
                    break;
                }
                let consumed = inst.bytes.len() as u32;
                let next = (cur + consumed) & 0x00FF_FFFF;
                k += 1;
                if next == pc24 {
                    aligned = true;
                    break;
                }
                cur = next;
            }
            if aligned && best.is_none_or(|(bk, _)| k > bk) {
                best = Some((k, cand));
            }
        }
        if let Some((k, cand)) = best {
            before_found = k;
            start = cand;
        }
    }
    let total = count.max(1 + before_found);
    disasm::disassemble(mode, start, total, &mut read)
}

fn print_breakpoint_report(
    snes: &Snes,
    hit: u32,
    instructions_executed: u64,
    disasm_break: Option<usize>,
    symbols: Option<&SymbolMap>,
) {
    let st = snes.cpu.state;
    let mode = DisasmMode::from_cpu_state(&st);
    let bank = hit >> 16;
    let pc = hit as u16;
    println!("Breakpoint atteint (point d'arrêt avant exécution) : {bank:02X}:{pc:04X}");
    println!("Instructions exécutées : {instructions_executed}");
    println!("Frame : {}", snes.frames());
    println!(
        "CPU : PC={:02X}:{:04X} PC24={:06X} A={:04X} X={:04X} Y={:04X} S={:04X} P={:02X} D={:04X} DBR={:02X} PBR={:02X} E={} M={} X={}",
        st.pbr,
        st.pc,
        (u32::from(st.pbr) << 16) | u32::from(st.pc),
        st.a,
        st.x,
        st.y,
        st.s,
        st.p,
        st.d,
        st.dbr,
        st.pbr,
        st.e & 1,
        if mode.emulation || !mode.m16 { 8 } else { 16 },
        if mode.emulation || !mode.x16 { 8 } else { 16 },
    );
    let ppu = &snes.bus.ppu;
    println!(
        "PPU : INIDISP={:02X} BGMODE={:02X} TM={:02X} TS={:02X} OBSEL={:02X} SETINI={:02X} COLD={:02X?} CGWSEL={:02X} CGADSUB={:02X} LN={}/{} DOT={}",
        ppu.inidisp,
        ppu.bgmode,
        ppu.tm,
        ppu.ts,
        ppu.obsel,
        ppu.setini,
        ppu.coldata,
        ppu.cgwsel,
        ppu.cgadsub,
        snes.bus.v_line,
        match snes.region {
            sfcrecomp_core::Region::Ntsc => 262,
            sfcrecomp_core::Region::Pal => 312,
        },
        snes.bus.h_dot,
    );
    if let Some(n) = disasm_break {
        if n > 0 {
            println!("Désassemblage ({n} instruction(s) autour de {bank:02X}:{pc:04X}) :");
            for line in disassemble_around(snes, hit, n) {
                println!("{}", disasm::render_instruction(&line, symbols));
            }
        }
    }
}

struct PatchInfo {
    path: PathBuf,
    format: PatchFormat,
}

/// [`load_cartridge`] puis attache le firmware de coprocesseur de
/// l'utilisateur, s'il y en a un.
fn load_cartridge_with_patch(
    rom: &std::path::Path,
    patch: Option<&std::path::Path>,
    no_patch: bool,
) -> Result<(Cartridge, Option<PatchInfo>), String> {
    let (mut cart, patch_info) = load_cartridge(rom, patch, no_patch)?;
    if let Some(message) = sfcrecomp_core::firmware::attach_and_describe(&mut cart) {
        eprintln!("sfcrecomp: {message}");
    }
    Ok((cart, patch_info))
}

/// Charge une ROM et applique un patch IPS/BPS explicite ou découvert
/// (`<rom>.bps` puis `<rom>.ips`). Le patch est appliqué au ROM headerless,
/// avant `Cartridge` (donc avant `recompile` et la vérification de manifeste).
fn load_cartridge(
    rom: &std::path::Path,
    patch: Option<&std::path::Path>,
    no_patch: bool,
) -> Result<(Cartridge, Option<PatchInfo>), String> {
    let data = std::fs::read(rom).map_err(|e| format!("{}: {e}", rom.display()))?;
    let patch_path = if no_patch {
        None
    } else if let Some(p) = patch {
        Some(p.to_path_buf())
    } else {
        discover_patch(rom).map(|m| m.path)
    };
    let Some(patch_path) = patch_path else {
        let cart = Cartridge::from_bytes(data).map_err(|e| format!("{}: {e}", rom.display()))?;
        return Ok((cart, None));
    };
    let patch_data = std::fs::read(&patch_path)
        .map_err(|e| format!("lecture patch {}: {e}", patch_path.display()))?;
    let patched = apply_patch(&data, &patch_data)
        .map_err(|e| format!("{} (patch {}) : {e}", rom.display(), patch_path.display()))?;
    let cart = Cartridge::from_bytes(patched.rom)
        .map_err(|e| format!("{} (après patch): {e}", rom.display()))?;
    Ok((
        cart,
        Some(PatchInfo {
            path: patch_path,
            format: patched.format,
        }),
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_scan_camera(
    rom: &std::path::Path,
    frames: u32,
    input: Option<&str>,
    sym: Option<&std::path::Path>,
    top: usize,
    patch: Option<&std::path::Path>,
    no_patch: bool,
    recompiled: Option<&std::path::Path>,
) -> Result<(), String> {
    if frames == 0 {
        return Err("--frames doit être > 0".to_string());
    }
    let (cart, patch_info) = load_cartridge_with_patch(rom, patch, no_patch)?;
    println!("ROM : {}", rom.display());
    if let Some(info) = &patch_info {
        println!("Patch : {} ({}) appliqué", info.path.display(), info.format);
    }
    let script = match input {
        Some(text) => camera::parse_input_script(text, frames)?,
        None => vec![0u16; frames as usize],
    };
    let symbols = match sym {
        Some(path) => Some(sfcrecomp_recomp::SymbolTable::load(path)?),
        None => None,
    };
    let mut snes = Snes::new(cart, None);
    snes.set_port_device(0, InputDevice::Standard);
    snes.set_port_device(1, InputDevice::Standard);
    if let Some(dir) = recompiled {
        sfcrecomp_recomp::attach_recompiled(&mut snes, dir)?;
        println!("Backend : recompilé ({})", dir.display());
    }
    snes.reset();
    let mut scanner = camera::CameraScanner::new();
    let mut done = 0usize;
    let mut stopped_early = false;
    while done < frames as usize {
        snes.bus.joypad1 = script[done];
        let start_frames = snes.bus.frames;
        let mut guard = 0u32;
        while snes.bus.frames == start_frames
            && snes.cpu.halt != sfcrecomp_core::cpu::HaltState::Stopped
            && guard < 2_000_000
        {
            snes.step();
            guard += 1;
        }
        if snes.bus.frames == start_frames {
            stopped_early = true;
            break;
        }
        done += 1;
        scanner.observe(
            &snes.bus.wram[..],
            snes.bus.ppu.bg_hofs[0],
            snes.bus.ppu.bg_vofs[0],
        );
        if snes.cpu.halt == sfcrecomp_core::cpu::HaltState::Stopped {
            stopped_early = true;
            break;
        }
    }
    let (h_changes, v_changes) = scanner.scroll_changes();
    println!(
        "Scan caméra : {} frame(s) observée(s), changements scroll BG1 H={} V={}",
        scanner.frames(),
        h_changes,
        v_changes
    );
    if stopped_early {
        println!("Note : CPU arrêtée (STP) ou frame incomplète avant la fin.");
    }
    let candidates = scanner.finish(top);
    if candidates.is_empty() {
        println!(
            "Aucun candidat (le scroll BG1 n'a pas assez changé ; ajoutez --input ou plus de frames)."
        );
        return Ok(());
    }
    println!(
        "{:>4} {:>6} {:>8} {:>3} {:>6} {:>5} {:>6}  Symbole",
        "Rang", "Taille", "WRAM", "Axe", "Matchs", "Extra", "Total"
    );
    for (i, c) in candidates.iter().enumerate() {
        let (bank, off) = if c.wram_addr < 0x10000 {
            (0x7Eu8, c.wram_addr as u16)
        } else {
            (0x7Fu8, (c.wram_addr - 0x10000) as u16)
        };
        let addr = format!("${bank:02X}:{off:04X}");
        let name = symbols
            .as_ref()
            .and_then(|table| {
                let offset = c.wram_addr;
                table.symbols.iter().find(|s| {
                    (s.bank == 0x7E && u32::from(s.addr) == offset)
                        || (s.bank == 0x7F && 0x10000 + u32::from(s.addr) == offset)
                })
            })
            .map(|s| s.name.as_str())
            .unwrap_or("");
        println!(
            "{:>4} {:>5}o {:>8} {:>3} {:>6} {:>5} {:>6}  {}",
            i + 1,
            c.size,
            addr,
            c.axis,
            c.matches,
            c.extra,
            c.scroll_changes,
            name
        );
    }
    Ok(())
}

fn run_library(dirs: &[std::path::PathBuf]) -> Result<(), String> {
    let mut frontend = sfcrecomp_frontend::Frontend::new("sfcrecomp")?;
    frontend.run_library(dirs)
}

fn run_identify(
    rom: &std::path::Path,
    patch: Option<&std::path::Path>,
    no_patch: bool,
    dat: Option<&std::path::Path>,
) -> Result<(), String> {
    let (cart, patch_info) = load_cartridge_with_patch(rom, patch, no_patch)?;
    println!("ROM : {}", rom.display());
    if let Some(info) = &patch_info {
        println!("Patch : {} ({}) appliqué", info.path.display(), info.format);
    }
    println!(
        "Titre : {}",
        if cart.title.is_empty() {
            "<sans titre>"
        } else {
            &cart.title
        }
    );
    println!(
        "Mapping : {} | région : {:?} | SRAM : {} octets | checksum {}",
        cart.mapping,
        cart.region,
        cart.sram_size(),
        if cart.checksum_valid {
            "valide"
        } else {
            "invalide"
        }
    );
    let identity = RomIdentity::from_bytes(&cart.rom);
    println!(
        "Identité : taille={} crc32={} sha1={} sha256={}",
        identity.size,
        identity.crc32_hex(),
        identity.sha1_hex(),
        identity.sha256_hex()
    );
    if let Some(dat_path) = dat {
        let db = RomDatabase::from_file(dat_path)?;
        match db.lookup(&identity) {
            Some(entry) => {
                println!(
                    "DAT : {} | {} (entrées={})",
                    entry.game,
                    entry.rom_name,
                    db.len()
                );
            }
            None => println!("DAT : aucune correspondance ({})", dat_path.display()),
        }
    }
    Ok(())
}

/// Résout la configuration widescreen : `--bso` explicite, sinon découverte
/// `<rom>.bso` à côté de la ROM, sinon défauts (Mode 7, 48 colonnes). Un
/// fichier illisible ou incompréhensible est ignoré avec un avertissement ;
/// les clés inconnues sont signalées (parité d'analyse bsnes-hd).
fn resolve_widescreen_config(
    rom: &std::path::Path,
    bso: Option<&std::path::Path>,
    force_widescreen: bool,
) -> (Option<PathBuf>, WidescreenConfig) {
    let path = match bso {
        Some(p) => Some(p.to_path_buf()),
        None => discover_bso(rom),
    };
    let Some(path) = path else {
        return (None, WidescreenConfig::default());
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let parsed = parse_bso(&text);
            if !parsed.ignored_keys.is_empty() {
                let keys: Vec<String> = parsed
                    .ignored_keys
                    .iter()
                    .map(|(key, value)| format!("{key}{value}"))
                    .collect();
                eprintln!(
                    "sfcrecomp: clés inconnues ignorées dans {} : {}",
                    path.display(),
                    keys.join(" ")
                );
            }
            let mut config = parsed.config;
            // `--widescreen` explicite l'emporte sur un `w0` du fichier.
            if force_widescreen && config.mode == WsMode::None {
                config.mode = WsMode::Mode7;
            }
            (Some(path), config)
        }
        Err(e) => {
            eprintln!(
                "sfcrecomp: fichier .bso ignoré (lecture de {} : {e})",
                path.display()
            );
            (None, WidescreenConfig::default())
        }
    }
}

fn write_wav_s16_stereo(
    path: &std::path::Path,
    samples: &[i16],
    sample_rate: u32,
) -> Result<(), String> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stéréo
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 4).to_le_bytes()); // octets/seconde
    out.extend_from_slice(&4u16.to_le_bytes()); // alignement bloc
    out.extend_from_slice(&16u16.to_le_bytes()); // bits/échantillon
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out).map_err(|e| format!("écriture {}: {e}", path.display()))
}

fn sram_path(rom: &std::path::Path) -> PathBuf {
    rom.with_extension("srm")
}

fn sram_enabled() -> bool {
    std::env::var_os("SFCRECOMP_NO_SRAM").is_none()
}

fn load_sram_file(snes: &mut Snes, rom: &std::path::Path) {
    if !sram_enabled() || !snes.has_battery_sram() {
        return;
    }
    let path = sram_path(rom);
    match std::fs::read(&path) {
        Ok(data) => {
            if data.len() != snes.sram_size() {
                eprintln!(
                    "sfcrecomp: taille SRAM inattendue dans {} ({} octets, attendu {})",
                    path.display(),
                    data.len(),
                    snes.sram_size()
                );
            }
            snes.load_sram(&data);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!(
            "sfcrecomp: impossible de lire la sauvegarde {} : {e}",
            path.display()
        ),
    }
}

fn save_sram_file(snes: &mut Snes, rom: &std::path::Path) -> Result<(), String> {
    if !sram_enabled() || !snes.has_battery_sram() {
        return Ok(());
    }
    if !snes.take_sram_dirty() {
        return Ok(());
    }
    let path = sram_path(rom);
    std::fs::write(&path, snes.sram()).map_err(|e| format!("écriture SRAM {}: {e}", path.display()))
}

fn resolve_cheats(
    rom: &std::path::Path,
    specs: &[String],
    cheat_file: Option<&std::path::Path>,
) -> Result<(CheatSet, Option<PathBuf>), String> {
    let mut set = CheatSet::new();
    for spec in specs {
        set.add_spec(spec)?;
    }
    let file = match cheat_file {
        Some(path) => Some(path.to_path_buf()),
        None if specs.is_empty() => discover_cheat_file(rom),
        None => None,
    };
    if let Some(path) = &file {
        let extra = load_cheat_file(path)?;
        set.extend(extra)?;
    }
    Ok((set, file))
}

#[allow(clippy::too_many_arguments)]
fn run_gui(
    rom: &std::path::Path,
    frames: Option<u64>,
    port1: PortDeviceArg,
    port2: PortDeviceArg,
    recompiled: Option<&std::path::Path>,
    bso: Option<&std::path::Path>,
    patch: Option<&std::path::Path>,
    no_patch: bool,
    load_state: Option<&std::path::Path>,
    save_state: Option<&std::path::Path>,
    shader: Option<&std::path::Path>,
    cheats: &CheatSet,
    cheat_source: Option<&std::path::Path>,
) -> Result<(), String> {
    let (cart, patch_info) = load_cartridge_with_patch(rom, patch, no_patch)?;
    if let Some(info) = &patch_info {
        eprintln!(
            "sfcrecomp: patch {} ({}) appliqué",
            info.path.display(),
            info.format
        );
    }
    let title = if cart.title.is_empty() {
        "sfcrecomp".to_string()
    } else {
        format!("sfcrecomp - {}", cart.title)
    };
    let devices = [InputDevice::from(port1), InputDevice::from(port2)];
    let mut snes = Snes::new(cart, None);
    snes.set_port_device(0, devices[0]);
    snes.set_port_device(1, devices[1]);
    if !cheats.is_empty() {
        eprintln!(
            "sfcrecomp: triches actives : {} code(s){}",
            cheats.len(),
            cheat_source
                .map(|p| format!(" ({})", p.display()))
                .unwrap_or_default()
        );
        for cheat in cheats.cheats() {
            eprintln!("  {cheat}");
        }
        snes.bus.cheats = cheats.clone();
    }
    let (bso_source, widescreen_config) = resolve_widescreen_config(rom, bso, false);
    snes.bus
        .ppu
        .set_widescreen_config(widescreen_config.clone());
    if let Some(source) = &bso_source {
        eprintln!(
            "sfcrecomp: profil 16:9 chargé ({}) : w={}, W={}",
            source.display(),
            widescreen_config.mode.label(),
            widescreen_config.width
        );
    }
    if let Some(dir) = recompiled {
        sfcrecomp_recomp::attach_recompiled(&mut snes, dir)?;
        eprintln!("sfcrecomp: backend recompilé actif ({})", dir.display());
    }
    load_sram_file(&mut snes, rom);
    let initial_state = match load_state {
        Some(path) => {
            Some(std::fs::read(path).map_err(|e| format!("lecture état {}: {e}", path.display()))?)
        }
        None => None,
    };
    let mut frontend = sfcrecomp_frontend::Frontend::new(&title)?;
    frontend.set_port_devices(devices);
    frontend.set_state_dir_for_rom(rom);
    frontend.set_bso_attached(bso_source.is_some());
    if let Some(path) = shader {
        frontend.set_shader_preset(path)?;
    }
    eprintln!(
        "sfcrecomp: Échap pour quitter. F4 rembobiner, F5/F9 sauver/charger (slots 1-5), F7 frame suivante, F8 pause. Clavier (AZERTY/QWERTY) : flèches = D-pad, Z/X = B/A, A/S = Y/X, C/Espace = L/R, Entrée = Start, Retour arrière = Select. Manette : Croix=B, Rond=A, Carré=Y, Triangle=X, L1/R1 ou L2/R2=L/R, Share=Select, Options=Start."
    );
    let result = frontend.run_with_state(&mut snes, frames, initial_state.as_deref());
    if let Some(path) = save_state {
        match snes.save_state() {
            Ok(data) => std::fs::write(path, data)
                .map_err(|e| format!("écriture état {}: {e}", path.display()))?,
            Err(e) => return result.and(Err(format!("sauvegarde état: {e}"))),
        }
    }
    let save_result = save_sram_file(&mut snes, rom);
    result.and(save_result)
}

#[allow(clippy::too_many_arguments)]
fn run_headless(
    rom: &std::path::Path,
    frames: Option<u32>,
    hash_frames: bool,
    dump_frame: Option<&std::path::Path>,
    dump_audio: Option<&std::path::Path>,
    trace_ppu: Option<&std::path::Path>,
    dump_frames: Option<&std::path::Path>,
    input: Option<&str>,
    port1: PortDeviceArg,
    port2: PortDeviceArg,
    recompiled: Option<&std::path::Path>,
    widescreen: bool,
    bso: Option<&std::path::Path>,
    patch: Option<&std::path::Path>,
    no_patch: bool,
    load_state: Option<&std::path::Path>,
    save_state: Option<&std::path::Path>,
    cheats: &CheatSet,
    cheat_source: Option<&std::path::Path>,
    replay_save: Option<&std::path::Path>,
    replay_load: Option<&std::path::Path>,
    breakpoints: &BTreeSet<u32>,
    disasm_break: Option<usize>,
    symbols: Option<&SymbolMap>,
) -> Result<(), String> {
    let (cart, patch_info) = load_cartridge_with_patch(rom, patch, no_patch)?;
    println!("ROM : {}", rom.display());
    if let Some(info) = &patch_info {
        println!("Patch : {} ({}) appliqué", info.path.display(), info.format);
    }
    println!(
        "Titre : {}",
        if cart.title.is_empty() {
            "<sans titre>"
        } else {
            &cart.title
        }
    );
    println!(
        "Mapping : {} | région : {:?} | {} | SRAM : {} octets | checksum {}",
        cart.mapping,
        cart.region,
        if cart.had_copier_header {
            "header copier 512 octets retiré"
        } else {
            "sans header copier"
        },
        cart.sram_size(),
        if cart.checksum_valid {
            "valide"
        } else {
            "invalide"
        }
    );

    let mut snes = Snes::new(cart, None);
    snes.set_port_device(0, InputDevice::from(port1));
    snes.set_port_device(1, InputDevice::from(port2));
    if !cheats.is_empty() {
        println!(
            "Triches : {} code(s){}",
            cheats.len(),
            cheat_source
                .map(|p| format!(" ({})", p.display()))
                .unwrap_or_default()
        );
        for cheat in cheats.cheats() {
            println!("  {cheat}");
        }
        snes.bus.cheats = cheats.clone();
    }
    let (bso_source, widescreen_config) = resolve_widescreen_config(rom, bso, widescreen);
    snes.bus
        .ppu
        .set_widescreen_config(widescreen_config.clone());
    if let Some(source) = &bso_source {
        println!(
            "Profil 16:9 : {} (w={}, W={})",
            source.display(),
            widescreen_config.mode.label(),
            widescreen_config.width
        );
    }
    if let Some(dir) = recompiled {
        sfcrecomp_recomp::attach_recompiled(&mut snes, dir)?;
        println!("Backend : recompilé ({})", dir.display());
    }
    // Les breakpoints doivent s'arrêter avant chaque instruction : avec le
    // backend recompilé (bloc entier par pas), on garde le projet chargé mais
    // on exécute via l'interpréteur de référence pour un PC24 exact par
    // instruction, sans modifier les hashes attendus.
    let breakpoint_backend = if breakpoints.is_empty() {
        None
    } else {
        snes.recompiled.take()
    };
    if breakpoint_backend.is_some() {
        println!("Backend : interpréteur pour les breakpoints (arrêt exact par instruction)");
    }
    let replay_loaded = match replay_load {
        Some(path) => {
            let replay = Replay::read_from(path)?;
            replay.validate_for(&snes.bus.cart.rom)?;
            if input.is_some() {
                return Err("--replay-load est incompatible avec --input/--input-file".to_string());
            }
            if load_state.is_some() {
                return Err("--replay-load est incompatible avec --load-state".to_string());
            }
            if replay_save.is_some() {
                return Err("--replay-save et --replay-load sont incompatibles".to_string());
            }
            println!(
                "Replay : {} ({} frame(s){})",
                path.display(),
                replay.frame_count(),
                if replay.initial_state.is_some() {
                    ", état initial inclus"
                } else {
                    ""
                }
            );
            Some(replay)
        }
        None => None,
    };
    let frames = frames.unwrap_or_else(|| {
        replay_loaded
            .as_ref()
            .map(|r| r.frame_count() as u32)
            .unwrap_or(60)
    });
    let script = if replay_loaded.is_some() {
        None
    } else {
        match input {
            Some(text) => Some(camera::parse_input_script(text, frames)?),
            None => None,
        }
    };
    // Active le widescreen avant le reset : `reset_machine` appelle
    // `begin_frame`, la frame 1 doit déjà avoir la géométrie étendue.
    snes.bus.ppu.set_widescreen(widescreen);
    snes.reset();
    let mut loaded_state_data: Option<Vec<u8>> = None;
    if let Some(path) = load_state {
        let data =
            std::fs::read(path).map_err(|e| format!("lecture état {}: {e}", path.display()))?;
        snes.load_state(&data)
            .map_err(|e| format!("chargement état {}: {e}", path.display()))?;
        // Le snapshot restaure la configuration PPU de l'état sauvegardé :
        // réappliquer le `.bso` courant et `--widescreen` avant de jouer.
        snes.bus
            .ppu
            .set_widescreen_config(widescreen_config.clone());
        snes.bus.ppu.set_widescreen(widescreen);
        println!("État chargé : {} (frame {})", path.display(), snes.frames());
        loaded_state_data = Some(data);
    } else if let Some(state) = replay_loaded
        .as_ref()
        .and_then(|replay| replay.initial_state.as_ref())
    {
        snes.load_state(state)
            .map_err(|e| format!("chargement état initial du replay: {e}"))?;
        snes.bus
            .ppu
            .set_widescreen_config(widescreen_config.clone());
        snes.bus.ppu.set_widescreen(widescreen);
        println!("Replay : état initial restauré (frame {})", snes.frames());
    } else {
        load_sram_file(&mut snes, rom);
    }
    snes.bus.record_hashes = hash_frames;
    snes.bus.frame_hashes.clear();
    let start_frames = snes.frames();
    let target = start_frames + frames as u64;
    let capture_audio = dump_audio.is_some();
    let mut audio_samples: Vec<i16> = Vec::new();
    let mut last_frame = snes.bus.frames;
    let mut input_index = 0usize;
    let mut recorded_inputs: Vec<(u16, u16)> = Vec::new();
    if let Some(replay) = &replay_loaded {
        let (j1, j2) = replay.inputs.first().copied().unwrap_or((0, 0));
        snes.bus.joypad1 = j1;
        snes.bus.joypad2 = j2;
    } else if let Some(script) = &script {
        snes.bus.joypad1 = script.first().copied().unwrap_or(0);
    }
    let mut trace_out = match trace_ppu {
        Some(path) => {
            let file = std::fs::File::create(path)
                .map_err(|e| format!("création {}: {e}", path.display()))?;
            Some(std::io::BufWriter::new(file))
        }
        None => None,
    };
    if let Some(dir) = dump_frames {
        std::fs::create_dir_all(dir).map_err(|e| format!("création {}: {e}", dir.display()))?;
    }
    if replay_save.is_some() {
        recorded_inputs.push((snes.bus.joypad1, snes.bus.joypad2));
    }
    let mut dumped_frames = 0u64;
    let mut instructions_executed = 0u64;
    let mut break_hit: Option<u32> = None;
    while snes.bus.frames < target {
        let cpu_running = snes.cpu.halt == HaltState::Running;
        if !breakpoints.is_empty() && cpu_running {
            let pc24 = (u32::from(snes.cpu.state.pbr) << 16) | u32::from(snes.cpu.state.pc);
            if breakpoints.contains(&pc24) {
                break_hit = Some(pc24);
                break;
            }
        }
        snes.step();
        if !breakpoints.is_empty() && cpu_running {
            instructions_executed = instructions_executed.saturating_add(1);
        }
        if snes.bus.frames != last_frame {
            last_frame = snes.bus.frames;
            input_index += 1;
            if let Some(replay) = &replay_loaded {
                let (j1, j2) = replay.inputs.get(input_index).copied().unwrap_or((0, 0));
                snes.bus.joypad1 = j1;
                snes.bus.joypad2 = j2;
            } else if let Some(script) = &script {
                snes.bus.joypad1 = script.get(input_index).copied().unwrap_or(0);
            }
            if replay_save.is_some() && snes.bus.frames < target {
                recorded_inputs.push((snes.bus.joypad1, snes.bus.joypad2));
            }
            if capture_audio {
                snes.drain_audio(&mut audio_samples);
            }
            if let Some(writer) = trace_out.as_mut() {
                use std::io::Write as _;
                let line = ppu_trace_json(last_frame, &snes);
                writeln!(writer, "{line}").map_err(|e| format!("écriture trace PPU: {e}"))?;
            }
            if let Some(dir) = dump_frames {
                let (w, h) = snes.frame_dimensions();
                let rgb = snes.frame_rgb();
                if rgb.len() != w * h * 3 {
                    return Err(format!(
                        "frame RGB inattendue : {} octets pour {}×{}",
                        rgb.len(),
                        w,
                        h
                    ));
                }
                let path = dir.join(format!("frame_{:06}.rgb", last_frame));
                std::fs::write(&path, rgb)
                    .map_err(|e| format!("écriture {}: {e}", path.display()))?;
                dumped_frames += 1;
            }
        }
        if snes.cpu.halt == sfcrecomp_core::cpu::HaltState::Stopped {
            break;
        }
    }
    if let Some(hit) = break_hit {
        if let Some(mut writer) = trace_out.take() {
            use std::io::Write as _;
            writer
                .flush()
                .map_err(|e| format!("flush trace PPU: {e}"))?;
        }
        print_breakpoint_report(&snes, hit, instructions_executed, disasm_break, symbols);
        return Ok(());
    }
    if let Some(path) = save_state {
        let data = snes.save_state()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("création {}: {e}", parent.display()))?;
            }
        }
        std::fs::write(path, &data)
            .map_err(|e| format!("écriture état {}: {e}", path.display()))?;
        println!("État écrit : {} ({} octets)", path.display(), data.len());
    }
    if let Some(path) = replay_save {
        let completed = snes.frames().saturating_sub(start_frames) as usize;
        recorded_inputs.truncate(completed);
        let mut replay = Replay::new(&snes.bus.cart.rom, loaded_state_data.take());
        replay.inputs = recorded_inputs;
        replay.write_to(path)?;
        println!(
            "Replay écrit : {} ({} frame(s){})",
            path.display(),
            replay.frame_count(),
            if replay.initial_state.is_some() {
                ", état initial inclus"
            } else {
                ""
            }
        );
    }
    if capture_audio {
        snes.drain_audio(&mut audio_samples);
    }
    if let Some(mut writer) = trace_out {
        use std::io::Write as _;
        writer
            .flush()
            .map_err(|e| format!("flush trace PPU: {e}"))?;
    }
    if let Some(dir) = dump_frames {
        let (w, h) = snes.frame_dimensions();
        println!(
            "Frames écrites : {dumped_frames} fichier(s) RGB24 {w}×{h} dans {}",
            dir.display()
        );
    }
    let hashes = snes.bus.frame_hashes.clone();
    let emitted = (frames as usize).min(hashes.len());
    if hash_frames {
        for (i, h) in hashes.iter().take(emitted).enumerate() {
            println!("HASH {} {:016x}", i + 1, h);
        }
        let (w, h) = snes.frame_dimensions();
        println!(
            "DONE frames={} cycles={} master={} width={} height={}",
            emitted, snes.cpu.cycles, snes.bus.master_cycles, w, h
        );
    }
    if let Some(path) = dump_frame {
        let rgb = snes.frame_rgb();
        std::fs::write(path, rgb).map_err(|e| format!("écriture {}: {e}", path.display()))?;
        let (w, h) = snes.frame_dimensions();
        println!("Frame écrite : {} ({}×{} RGB24)", path.display(), w, h);
    }
    if let Some(path) = dump_audio {
        write_wav_s16_stereo(path, &audio_samples, 32_040)?;
        println!(
            "Audio écrit : {} ({} échantillons stéréo, 32040 Hz)",
            path.display(),
            audio_samples.len() / 2
        );
    }
    let ppu = &snes.bus.ppu;
    println!(
        "Exécuté : {} frame(s), {} cycles CPU, {} cycles master, PC={:04x}, PBR={:02x}, état={:?}\n\
         PPU : INIDISP={:02x} BGMODE={:02x} TM={:02x} TS={:02x} OBSEL={:02x} SETINI={:02x} COLD={:02x?} CGWSEL={:02x} CGADSUB={:02x} LN={}/{} DOT={}",
        snes.frames(),
        snes.cpu.cycles,
        snes.bus.master_cycles,
        snes.cpu.state.pc,
        snes.cpu.state.pbr,
        snes.cpu.halt,
        ppu.inidisp,
        ppu.bgmode,
        ppu.tm,
        ppu.ts,
        ppu.obsel,
        ppu.setini,
        ppu.coldata,
        ppu.cgwsel,
        ppu.cgadsub,
        snes.bus.v_line,
        match snes.region {
            sfcrecomp_core::Region::Ntsc => 262,
            sfcrecomp_core::Region::Pal => 312,
        },
        snes.bus.h_dot
    );
    save_sram_file(&mut snes, rom)?;
    let apu = &snes.bus.apu;
    println!(
        "APU : running={} PC={:04x} IN={:02x?} OUT={:02x?} A={:02x} X={:02x} Y={:02x} SP={:02x} PSW={:02x}",
        apu.is_running(),
        apu.pc,
        apu.in_port,
        apu.out_port,
        apu.a,
        apu.x,
        apu.y,
        apu.sp,
        apu.psw
    );
    Ok(())
}

/// Trace JSON d'une frame PPU terminée (une ligne JSON Lines).
fn ppu_trace_json(frame: u64, snes: &Snes) -> String {
    use std::fmt::Write as _;
    let ppu = &snes.bus.ppu;
    let (width, height) = snes.frame_dimensions();
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"frame\":{frame},\"width\":{width},\"height\":{height},\"bgmode\":{},\"bgsc\":[{},{},{},{}],\"hofs\":[{},{},{},{}],\"vofs\":[{},{},{},{}],\"mosaic\":{},\"inidisp\":{},\"tm\":{},\"ts\":{},\"setini\":{},\"hdmaen\":{},\"oam_hash\":\"{:016x}\",\"oam\":[",
        ppu.bgmode,
        ppu.bgsc[0],
        ppu.bgsc[1],
        ppu.bgsc[2],
        ppu.bgsc[3],
        ppu.bg_hofs[0],
        ppu.bg_hofs[1],
        ppu.bg_hofs[2],
        ppu.bg_hofs[3],
        ppu.bg_vofs[0],
        ppu.bg_vofs[1],
        ppu.bg_vofs[2],
        ppu.bg_vofs[3],
        ppu.mosaic,
        ppu.inidisp,
        ppu.tm,
        ppu.ts,
        ppu.setini,
        snes.bus.hdma_enable,
        sfcrecomp_recomp::codegen::fnv1a64(&ppu.oam),
    );
    for idx in 0..128usize {
        if idx > 0 {
            out.push(',');
        }
        let x_low = ppu.oam[idx * 4];
        let y = ppu.oam[idx * 4 + 1];
        let tile = ppu.oam[idx * 4 + 2];
        let attr = ppu.oam[idx * 4 + 3];
        let high = ppu.oam[0x200 + (idx >> 2)];
        let x_high = (high >> ((idx & 3) * 2)) & 1;
        let x9 = u16::from(x_low) | (u16::from(x_high) << 8);
        let _ = write!(out, "[{x9},{y},{tile},{attr}]");
    }
    out.push_str("]}");
    out
}

fn not_yet_implemented(command: &str, milestone: &str, details: &str) -> ExitCode {
    eprintln!(
        "sfcrecomp: la commande `{command}` n'est pas encore implémentée (jalon {milestone}).\n\
         Détails : {details}"
    );
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use clap::error::ErrorKind;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_run_input_script() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--headless",
            "--frames",
            "10",
            "--input",
            "none:5 right:5",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run { input, .. } => assert_eq!(input.as_deref(), Some("none:5 right:5")),
            _ => panic!("sous-commande Run attendue"),
        }
    }

    #[test]
    fn parses_run_headless() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--headless",
            "--frames",
            "60",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run {
                rom,
                headless,
                frames,
                hash_frames,
                dump_frame,
                dump_audio,
                trace_ppu,
                dump_frames,
                port1,
                port2,
                recompiled,
                widescreen,
                bso,
                patch,
                no_patch,
                load_state,
                save_state,
                shader,
                input,
                input_file,
                cheat,
                cheat_file,
                replay_save,
                replay_load,
                breakpoints,
                disasm_break,
                sym,
            } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert!(replay_save.is_none());
                assert!(replay_load.is_none());
                assert!(breakpoints.is_empty());
                assert!(disasm_break.is_none());
                assert!(sym.is_none());
                assert!(shader.is_none());
                assert!(input.is_none());
                assert!(input_file.is_none());
                assert!(cheat.is_empty());
                assert!(cheat_file.is_none());
                assert!(headless);
                assert_eq!(frames, Some(60));
                assert!(!hash_frames);
                assert!(dump_frame.is_none());
                assert!(dump_audio.is_none());
                assert!(trace_ppu.is_none());
                assert!(dump_frames.is_none());
                assert_eq!(port1, PortDeviceArg::Standard);
                assert_eq!(port2, PortDeviceArg::Standard);
                assert!(recompiled.is_none());
                assert!(!widescreen);
                assert!(bso.is_none());
                assert!(patch.is_none());
                assert!(!no_patch);
                assert!(load_state.is_none());
                assert!(save_state.is_none());
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_state_options() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--headless",
            "--frames",
            "4",
            "--save-state",
            "s.state",
            "--load-state",
            "l.state",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run {
                load_state,
                save_state,
                ..
            } => {
                assert_eq!(load_state, Some(PathBuf::from("l.state")));
                assert_eq!(save_state, Some(PathBuf::from("s.state")));
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn run_without_frames_is_none() {
        let cli = Cli::try_parse_from(["sfcrecomp", "run", "--headless", "rom.sfc"])
            .expect("arguments valides");
        match cli.command {
            Command::Run { frames, .. } => assert_eq!(frames, None),
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_recompile() {
        let cli = Cli::try_parse_from(["sfcrecomp", "recompile", "rom.sfc", "-o", "out"])
            .expect("arguments valides");
        match cli.command {
            Command::Recompile {
                rom,
                output,
                patch,
                no_patch,
                overrides,
                no_overrides,
                sym,
            } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert_eq!(output, PathBuf::from("out"));
                assert!(patch.is_none());
                assert!(!no_patch);
                assert!(overrides.is_none());
                assert!(!no_overrides);
                assert!(sym.is_none());
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_overrides_options() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "recompile",
            "rom.sfc",
            "-o",
            "out",
            "--overrides",
            "profil.json",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Recompile {
                overrides,
                no_overrides,
                ..
            } => {
                assert_eq!(overrides, Some(PathBuf::from("profil.json")));
                assert!(!no_overrides);
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "recompile",
            "rom.sfc",
            "-o",
            "out",
            "--no-overrides",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Recompile {
                overrides,
                no_overrides,
                ..
            } => {
                assert!(overrides.is_none());
                assert!(no_overrides);
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
        assert!(
            Cli::try_parse_from([
                "sfcrecomp",
                "recompile",
                "rom.sfc",
                "-o",
                "out",
                "--overrides",
                "p.json",
                "--no-overrides",
            ])
            .is_err()
        );
    }

    #[test]
    fn parses_port_devices() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--port1",
            "mouse",
            "--port2",
            "superscope",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run { port1, port2, .. } => {
                assert_eq!(port1, PortDeviceArg::Mouse);
                assert_eq!(port2, PortDeviceArg::Superscope);
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_recompiled_option() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--headless",
            "--frames",
            "2",
            "--recompiled",
            "build/game",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run { recompiled, .. } => {
                assert_eq!(recompiled, Some(PathBuf::from("build/game")));
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_scan_camera_command() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "scan-camera",
            "--frames",
            "120",
            "--input",
            "none:30 right:90",
            "--top",
            "5",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::ScanCamera {
                rom,
                frames,
                input,
                input_file,
                sym,
                top,
                patch,
                no_patch,
                recompiled,
            } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert_eq!(frames, 120);
                assert_eq!(input.as_deref(), Some("none:30 right:90"));
                assert!(input_file.is_none());
                assert!(sym.is_none());
                assert_eq!(top, 5);
                assert!(patch.is_none());
                assert!(!no_patch);
                assert!(recompiled.is_none());
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_library_command() {
        let cli = Cli::try_parse_from(["sfcrecomp", "library", "roms", "autres"])
            .expect("arguments valides");
        match cli.command {
            Command::Library { dirs } => {
                assert_eq!(dirs, vec![PathBuf::from("roms"), PathBuf::from("autres")]);
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_run_cheat_options() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--cheat",
            "par:7E001063",
            "--cheat",
            "gg:135C-7B85",
            "rom.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run {
                cheat, cheat_file, ..
            } => {
                assert_eq!(
                    cheat,
                    vec!["par:7E001063".to_string(), "gg:135C-7B85".to_string()]
                );
                assert!(cheat_file.is_none());
            }
            _ => panic!("sous-commande Run attendue"),
        }
    }

    #[test]
    fn parses_identify_command() {
        let cli = Cli::try_parse_from(["sfcrecomp", "identify", "--dat", "db.dat", "rom.sfc"])
            .expect("arguments valides");
        match cli.command {
            Command::Identify {
                rom,
                dat,
                patch,
                no_patch,
            } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert_eq!(dat, Some(PathBuf::from("db.dat")));
                assert!(patch.is_none());
                assert!(!no_patch);
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_widescreen_option() {
        let cli =
            Cli::try_parse_from(["sfcrecomp", "run", "--headless", "--widescreen", "rom.sfc"])
                .expect("arguments valides");
        match cli.command {
            Command::Run { widescreen, .. } => assert!(widescreen),
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn parses_bso_option() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--headless",
            "--bso",
            "roms/game.bso",
            "roms/game.sfc",
        ])
        .expect("arguments valides");
        match cli.command {
            Command::Run { bso, rom, .. } => {
                assert_eq!(bso, Some(PathBuf::from("roms/game.bso")));
                assert_eq!(rom, PathBuf::from("roms/game.sfc"));
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }

    #[test]
    fn rejects_unknown_subcommand() {
        let err = Cli::try_parse_from(["sfcrecomp", "frobnicate"]).expect_err("doit échouer");
        assert_eq!(err.kind(), ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn wav_header_uses_32040_hz() {
        let path =
            std::env::temp_dir().join(format!("sfcrecomp_wav_test_{}.wav", std::process::id()));
        let samples = [1i16, -1, 2, -2];
        write_wav_s16_stereo(&path, &samples, 32_040).expect("écriture WAV");
        let data = std::fs::read(&path).expect("lecture WAV");
        let _ = std::fs::remove_file(&path);
        assert_eq!(&data[0..4], b"RIFF");
        assert_eq!(&data[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(data[24..28].try_into().unwrap()), 32_040);
        // 4 octets d'en-tête data + 4 échantillons i16 stéréo (16 octets).
        assert_eq!(data.len(), 44 + samples.len() * 2);
    }

    #[test]
    fn parses_addr24_formats_and_breakpoints() {
        assert_eq!(parse_addr24("008000").unwrap(), 0x008000);
        assert_eq!(parse_addr24("00:8000").unwrap(), 0x008000);
        assert_eq!(parse_addr24("$00:8000").unwrap(), 0x008000);
        assert_eq!(parse_addr24("0x008000").unwrap(), 0x008000);
        assert_eq!(parse_addr24("12:3456").unwrap(), 0x123456);
        assert_eq!(parse_addr24("8000").unwrap(), 0x008000);
        for bad in ["", "xyz", "00:80000", "123:4567", "1000000", "00:80:00"] {
            assert!(parse_addr24(bad).is_err(), "doit rejeter {bad:?}");
        }
        let set =
            parse_breakpoints(&["00:9000,00:8003".to_string(), "0x00A000".to_string()]).unwrap();
        assert!(set.contains(&0x9000));
        assert!(set.contains(&0x8003));
        assert!(set.contains(&0xA000));
        assert_eq!(set.len(), 3);
        assert!(parse_breakpoints(&["00:8003,".to_string()]).is_err());
    }

    #[test]
    fn parses_bench_command() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "bench",
            "--frames",
            "60",
            "--warmup",
            "5",
            "--recompiled",
            "out",
            "--widescreen",
            "--json",
            "rom.sfc",
        ])
        .expect("arguments bench valides");
        match cli.command {
            Command::Bench {
                rom,
                frames,
                warmup,
                recompiled,
                widescreen,
                bso,
                patch,
                no_patch,
                json,
            } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert_eq!(frames, 60);
                assert_eq!(warmup, 5);
                assert_eq!(recompiled, Some(PathBuf::from("out")));
                assert!(widescreen);
                assert!(bso.is_none());
                assert!(patch.is_none());
                assert!(!no_patch);
                assert!(json);
            }
            _ => panic!("sous-commande Bench attendue"),
        }
    }

    #[test]
    fn parses_disasm_command_and_run_debug_options() {
        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "disasm",
            "--pc",
            "00:8000",
            "--count",
            "8",
            "--sym",
            "game.sym",
            "--no-patch",
            "--native",
            "--m16",
            "--x16",
            "rom.sfc",
        ])
        .expect("arguments disasm valides");
        match cli.command {
            Command::Disasm {
                rom,
                pc,
                count,
                sym,
                patch,
                no_patch,
                native,
                m16,
                x16,
            } => {
                assert_eq!(rom, PathBuf::from("rom.sfc"));
                assert_eq!(pc.as_deref(), Some("00:8000"));
                assert_eq!(count, 8);
                assert_eq!(sym, Some(PathBuf::from("game.sym")));
                assert!(patch.is_none());
                assert!(no_patch);
                assert!(native);
                assert!(m16);
                assert!(x16);
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }

        let cli = Cli::try_parse_from([
            "sfcrecomp",
            "run",
            "--headless",
            "--frames",
            "5",
            "--break",
            "00:9000,00:8003",
            "--break",
            "00:A000",
            "--disasm-break",
            "3",
            "--sym",
            "game.sym",
            "rom.sfc",
        ])
        .expect("arguments run debug valides");
        match cli.command {
            Command::Run {
                breakpoints,
                disasm_break,
                sym,
                ..
            } => {
                assert_eq!(breakpoints.len(), 3);
                assert!(breakpoints.contains(&"00:9000".to_string()));
                assert!(breakpoints.contains(&"00:8003".to_string()));
                assert!(breakpoints.contains(&"00:A000".to_string()));
                assert_eq!(disasm_break, Some(3));
                assert_eq!(sym, Some(PathBuf::from("game.sym")));
            }
            other => panic!("sous-commande inattendue : {other:?}"),
        }
    }
}

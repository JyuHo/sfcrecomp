//! Analyse statique et génération de C11 hybride pour 65816.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::Path;

use sfcrecomp_core::cartridge::{Cartridge, Mapping};
use sfcrecomp_core::cpu::{AddrMode, Op, decode};

use crate::overrides::SceneGate;

const FLAG_M: u8 = 0x20;
const FLAG_X: u8 = 0x10;

/// Versions du format de manifeste, de l'ABI C et du codegen C. Les profils
/// d'overrides vérifient `CODEGEN_VERSION`/`ABI_VERSION` avant application.
pub const FORMAT_VERSION: u32 = 1;
pub const ABI_VERSION: u32 = 3;
pub const CODEGEN_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mode {
    pub e: bool,
    pub m16: bool,
    pub x16: bool,
}

impl Mode {
    fn normalized(mut self) -> Self {
        if self.e {
            self.m16 = false;
            self.x16 = false;
        }
        self
    }

    pub fn bits(self) -> u32 {
        let m = self.normalized();
        (m.e as u32) | ((m.m16 as u32) << 1) | ((m.x16 as u32) << 2)
    }
}

#[derive(Debug, Clone)]
struct Instr {
    pc24: u32,
    opcode: u8,
    op: Op,
    mode: AddrMode,
    control: bool,
    successors: Vec<(u32, Mode)>,
    /// Successeur linéaire unique (hors saut/retour), pour le découpage en blocs.
    linear: Option<(u32, Mode)>,
}

#[derive(Debug, Clone)]
struct Block {
    key: (u32, Mode),
    instrs: Vec<Instr>,
    function: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BlockEntry {
    pub bank: u8,
    pub pc: u16,
    pub pc24: u32,
    pub mode: u32,
    pub function: String,
    pub source: String,
    pub instructions: u32,
}

/// Résumé du profil d'overrides appliqué au projet C (M5-C2).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OverrideSummary {
    pub profile_id: String,
    pub profile_sha256: String,
    pub format_version: u32,
    pub codegen_version: u32,
    pub abi_version: u32,
    pub features: Vec<String>,
    #[serde(default)]
    pub gates: Vec<SceneGate>,
    pub rules: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Manifest {
    pub format_version: u32,
    pub abi_version: u32,
    #[serde(default)]
    pub codegen_version: u32,
    pub rom_fnv1a64: String,
    pub rom_len: u64,
    pub title: String,
    pub library: String,
    pub blocks: Vec<BlockEntry>,
    #[serde(default)]
    pub overrides: Option<OverrideSummary>,
}

pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn rom_byte(cart: &Cartridge, addr24: u32) -> Option<u8> {
    let bank = (addr24 >> 16) as u8;
    let off = (addr24 & 0xFFFF) as u16;
    let o = cart.rom_offset(bank, off)?;
    cart.rom.get(o).copied()
}

fn fetch_bytes(cart: &Cartridge, pbr: u8, pc: u16, n: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(n);
    let mut p = pc;
    for _ in 0..n {
        let addr = ((pbr as u32) << 16) | p as u32;
        out.push(rom_byte(cart, addr)?);
        p = p.wrapping_add(1);
    }
    Some(out)
}

fn is_read_op(op: Op) -> bool {
    matches!(
        op,
        Op::Ora
            | Op::And
            | Op::Eor
            | Op::Adc
            | Op::Sbc
            | Op::Cmp
            | Op::Lda
            | Op::Ldx
            | Op::Ldy
            | Op::Cpx
            | Op::Cpy
            | Op::Bit
    )
}

fn is_store_op(op: Op) -> bool {
    matches!(op, Op::Sta | Op::Stx | Op::Sty | Op::Stz)
}

fn is_rmw_op(op: Op) -> bool {
    matches!(
        op,
        Op::Asl | Op::Rol | Op::Lsr | Op::Ror | Op::Inc | Op::Dec | Op::Tsb | Op::Trb
    )
}

fn is_branch8(op: Op) -> bool {
    matches!(
        op,
        Op::Bpl | Op::Bmi | Op::Bvc | Op::Bvs | Op::Bcc | Op::Bcs | Op::Bne | Op::Beq
    )
}

fn is_implied_supported(op: Op) -> bool {
    matches!(
        op,
        Op::Nop
            | Op::Tcs
            | Op::Tcd
            | Op::Txs
            | Op::Clc
            | Op::Sec
            | Op::Cli
            | Op::Sei
            | Op::Clv
            | Op::Cld
            | Op::Sed
            | Op::Tsc
            | Op::Tdc
            | Op::Tax
            | Op::Tay
            | Op::Txa
            | Op::Tya
            | Op::Tsx
            | Op::Txy
            | Op::Tyx
            | Op::Inx
            | Op::Dex
            | Op::Iny
            | Op::Dey
            | Op::Php
            | Op::Plp
            | Op::Pha
            | Op::Pla
            | Op::Phx
            | Op::Plx
            | Op::Phy
            | Op::Ply
            | Op::Phb
            | Op::Plb
            | Op::Phk
            | Op::Phd
            | Op::Pld
            | Op::Xce
    )
}

fn width_for_static(mode: Mode, op: Op) -> u8 {
    let width_x = matches!(
        op,
        Op::Ldx | Op::Ldy | Op::Stx | Op::Sty | Op::Cpx | Op::Cpy
    );
    if width_x {
        if mode.x16 { 2 } else { 1 }
    } else if mode.m16 {
        2
    } else {
        1
    }
}

fn all_modes() -> Vec<Mode> {
    let mut v = vec![Mode {
        e: true,
        m16: false,
        x16: false,
    }];
    for m16 in [false, true] {
        for x16 in [false, true] {
            v.push(Mode { e: false, m16, x16 });
        }
    }
    v
}

/// Scan prudent d'une table de sauts `JMP/JSR (abs,X)` : entrées 16 bits
/// dans la banque courante. Les cases vides `$FFFF` sont sautées (tables
/// indexées par kind), on s'arrête dès qu'une entrée pointe hors de la zone
/// de code proche ou hors ROM sans repli miroir, et le nombre d'entrées est
/// plafonné par `max_entries` pour éviter toute explosion.
fn scan_jump_table(
    cart: &Cartridge,
    pbr: u8,
    caller: u16,
    base: u16,
    mode: Mode,
    max_entries: usize,
    enhanced: bool,
) -> Vec<(u32, Mode)> {
    const MAX_DELTA: u16 = 0x1000;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut prev = caller;
    if !enhanced {
        // Comportement historique (conservé pour la découverte legacy et la
        // stabilité des fichiers/ancres d'overrides) : arrêt sur la première
        // entrée hors zone, sans saut des cases $FFFF ni filtre miroir.
        for i in 0..max_entries {
            let addr = ((pbr as u32) << 16) | (base.wrapping_add((i * 2) as u16) as u32);
            let Some(lo) = rom_byte(cart, addr) else {
                break;
            };
            let Some(hi) = rom_byte(cart, addr + 1) else {
                break;
            };
            let target_pc = (lo as u16) | ((hi as u16) << 8);
            if target_pc.abs_diff(prev) > MAX_DELTA {
                break;
            }
            let target = ((pbr as u32) << 16) | target_pc as u32;
            if rom_byte(cart, target).is_none() {
                break;
            }
            prev = target_pc;
            if seen.insert(target) {
                out.push((target, mode));
            }
        }
        return out;
    }
    for i in 0..max_entries {
        let off = (i * 2) as u32;
        if u32::from(base) + off + 1 > 0xFFFF {
            break;
        }
        let addr = ((pbr as u32) << 16) | (base as u32 + off);
        let Some(lo) = rom_byte_direct(cart, addr) else {
            break;
        };
        let Some(hi) = rom_byte_direct(cart, addr + 1) else {
            break;
        };
        let target_pc = (lo as u16) | ((hi as u16) << 8);
        // Les tables indexées par kind contiennent des cases vides $FFFF
        // avant les entrées remplies : on les saute au lieu d'arrêter le
        // scan, tout en gardant la borne d'entrées et l'écart maximal.
        if target_pc == 0xFFFF {
            continue;
        }
        if target_pc.abs_diff(prev) > MAX_DELTA {
            break;
        }
        let target = ((pbr as u32) << 16) | target_pc as u32;
        if rom_byte_direct(cart, target).is_none() {
            break;
        }
        prev = target_pc;
        if seen.insert(target) {
            out.push((target, mode));
        }
    }
    out
}

/// Bornes explicites de la découverte étendue des tables indexées.
///
/// La découverte stricte conserve ses limites historiques (64 entrées,
/// `MAX_DELTA = 0x1000`) pour la stabilité legacy. La découverte étendue
/// n'accepte une entrée qu'après validation de l'opcode cible ; elle couvre
/// les tables de waits de 128 mots et au-delà, avec des plafonds explicites
/// (nombre d'entrées, suite de cases vides, écart maximal dans la banque).
const EXTENDED_TABLE_MAX_ENTRIES: usize = 256;
const EXTENDED_TABLE_MAX_HOLE_RUN: usize = 40;
const EXTENDED_TABLE_MAX_DELTA: u16 = 0x8000;

/// Valide qu'une cible de table `JSR/JMP (abs,X)` est une entrée de code
/// plausible : adresse ROM directe (sans miroir) et première instruction
/// compilable par le codegen. N'explore pas les successeurs pour éviter
/// toute récursion/explosion pendant la validation.
fn valid_jump_table_target(cart: &Cartridge, pbr: u8, target_pc: u16, mode: Mode) -> bool {
    let target = ((pbr as u32) << 16) | target_pc as u32;
    rom_byte_direct(cart, target).is_some()
        && analyze_instr_impl(cart, target, mode, &[], false, false).is_some()
}

/// Scan étendu des tables `JMP/JSR (abs,X)` (découverte étendue seulement).
///
/// Complète le scan strict sans modifier ses résultats : entrées 16 bits
/// contiguës dans la banque, cases `$FFFF` sautées, cibles validées par
/// [`valid_jump_table_target`]. S'arrête sur cible invalide, dépassement de
/// banque, suite de plus de `EXTENDED_TABLE_MAX_HOLE_RUN` cases vides ou
/// plafond `EXTENDED_TABLE_MAX_ENTRIES`.
fn scan_jump_table_extended(
    cart: &Cartridge,
    pbr: u8,
    caller: u16,
    base: u16,
    mode: Mode,
) -> Vec<(u32, Mode)> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut prev = caller;
    let mut hole_run = 0usize;
    for i in 0..EXTENDED_TABLE_MAX_ENTRIES {
        let off = (i * 2) as u32;
        if u32::from(base) + off + 1 > 0xFFFF {
            break;
        }
        let addr = ((pbr as u32) << 16) | (base as u32 + off);
        let Some(lo) = rom_byte_direct(cart, addr) else {
            break;
        };
        let Some(hi) = rom_byte_direct(cart, addr + 1) else {
            break;
        };
        let target_pc = (lo as u16) | ((hi as u16) << 8);
        if target_pc == 0xFFFF {
            hole_run += 1;
            if hole_run > EXTENDED_TABLE_MAX_HOLE_RUN {
                break;
            }
            continue;
        }
        hole_run = 0;
        if target_pc.abs_diff(prev) > EXTENDED_TABLE_MAX_DELTA {
            break;
        }
        if !valid_jump_table_target(cart, pbr, target_pc, mode) {
            break;
        }
        prev = target_pc;
        let target = ((pbr as u32) << 16) | target_pc as u32;
        if seen.insert(target) {
            out.push((target, mode));
        }
    }
    out
}

/// Lecture ROM sans repli miroir : rejette les banques hors de la taille
/// réelle de la cartouche (évite de valider des pointeurs aléatoires par le
/// miroir LoROM/HiROM).
fn rom_byte_direct(cart: &Cartridge, addr24: u32) -> Option<u8> {
    let bank = (addr24 >> 16) as u8;
    let off = (addr24 & 0xFFFF) as u16;
    if bank == 0x7E || bank == 0x7F {
        return None;
    }
    let raw: u32 = match cart.mapping {
        Mapping::LoRom => {
            let direct = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
            if direct && off < 0x8000 {
                return None;
            }
            (((bank & 0x7F) as u32) << 15) | (off as u32 & 0x7FFF)
        }
        Mapping::HiRom => {
            let direct = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
            if direct && off < 0x8000 {
                return None;
            }
            (((bank & 0x3F) as u32) << 16) | off as u32
        }
        Mapping::ExLoRom => {
            if off < 0x8000 || !(bank <= 0x7D || bank >= 0x80) {
                return None;
            }
            let base = (((bank & 0x7F) as u32) << 15) | (off as u32 & 0x7FFF);
            if bank < 0x80 { 0x40_0000 + base } else { base }
        }
        Mapping::ExHiRom => {
            let upper = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
            if upper && off < 0x8000 {
                return None;
            }
            let base = (((bank & 0x3F) as u32) << 16) | off as u32;
            let second = (0x40..=0x7D).contains(&bank) || bank <= 0x3F;
            if second { 0x40_0000 + base } else { base }
        }
    };
    cart.rom.get(raw as usize).copied()
}

/// Un appel `JSL` peut être suivi d'arguments inline (motif TaskCreate/
/// TaskExec) si la routine appelée lit son adresse de retour sur la pile via
/// `TSC`+`TCD`. On ne tente l'extraction inline que pour ces routines.
fn looks_like_inline_args_callee(cart: &Cartridge, target: u32) -> bool {
    let bank = target >> 16;
    let pc = target & 0xFFFF;
    let mut prev: Option<u8> = None;
    for i in 0..12u32 {
        if pc + i > 0xFFFF {
            break;
        }
        let Some(b) = rom_byte_direct(cart, (bank << 16) | (pc + i)) else {
            break;
        };
        if prev == Some(0x3B) && b == 0x5B {
            // TSC ; TCD : la pile devient le direct page pour lire les
            // arguments inline sur l'adresse de retour.
            return true;
        }
        prev = Some(b);
    }
    false
}

/// Extrait les cibles potentielles d'un appel `JSL` suivi de données inline :
/// `dl cible` (3 octets) ou `db params` + `dl cible` (5 octets). Chaque cible
/// et l'adresse de reprise doivent être des octets ROM directs valides et
/// décoder une instruction supportée ; au plus un candidat (le plus court en
/// cas d'égalité) est retenu pour rester borné et éviter les faux positifs.
fn scan_inline_jsl(
    cart: &Cartridge,
    pbr: u8,
    next_pc: u16,
    mode: Mode,
    callee: u32,
) -> Vec<(u32, Mode)> {
    if !looks_like_inline_args_callee(cart, callee) {
        return Vec::new();
    }
    let mut chosen: Option<(u32, u32)> = None;
    for (args_len, ptr_off) in [(3u16, 0u16), (5u16, 2u16)] {
        let Some(ptr_start) = next_pc.checked_add(ptr_off) else {
            continue;
        };
        let Some(resume_pc) = next_pc.checked_add(args_len) else {
            continue;
        };
        if ptr_start.checked_add(2).is_none() {
            continue;
        }
        let mut bytes = [0u8; 3];
        let mut ok = true;
        for (i, b) in bytes.iter_mut().enumerate() {
            match rom_byte_direct(cart, ((pbr as u32) << 16) | (ptr_start + i as u16) as u32) {
                Some(v) => *b = v,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let target_pc = (bytes[0] as u16) | ((bytes[1] as u16) << 8);
        let target = ((bytes[2] as u32) << 16) | target_pc as u32;
        let resume = ((pbr as u32) << 16) | resume_pc as u32;
        if rom_byte_direct(cart, target).is_none()
            || rom_byte_direct(cart, resume).is_none()
            || analyze_instr(cart, target, mode, &[], false).is_none()
            || analyze_instr(cart, resume, mode, &[], false).is_none()
        {
            continue;
        }
        chosen = Some((target, resume));
        break;
    }
    match chosen {
        Some((target, resume)) => vec![(target, mode), (resume, mode)],
        None => Vec::new(),
    }
}

fn analyze_instr(
    cart: &Cartridge,
    pc24: u32,
    mode_state: Mode,
    p_stack: &[Option<Mode>],
    enhanced: bool,
) -> Option<Instr> {
    analyze_instr_impl(cart, pc24, mode_state, p_stack, enhanced, true)
}

fn analyze_instr_impl(
    cart: &Cartridge,
    pc24: u32,
    mode_state: Mode,
    p_stack: &[Option<Mode>],
    enhanced: bool,
    allow_indirect_tables: bool,
) -> Option<Instr> {
    let pbr = (pc24 >> 16) as u8;
    let pc = (pc24 & 0xFFFF) as u16;
    let opcode = rom_byte(cart, pc24)?;
    let (op, amode) = decode(opcode);
    let mode_state = mode_state.normalized();
    let next_pc = |len: u16| pc.wrapping_add(len);
    let next_addr = |len: u16| ((pbr as u32) << 16) | next_pc(len) as u32;

    // Opcodes non compilés (repli interpréteur).
    if matches!(op, Op::Brk | Op::Cop | Op::Wai | Op::Stp) {
        return None;
    }

    // Longueur et opérandes statiques.
    let len: u16 = match amode {
        AddrMode::Imp | AddrMode::Acc => 1,
        AddrMode::Imm => 1 + width_for_static(mode_state, op) as u16,
        AddrMode::Dp
        | AddrMode::DpX
        | AddrMode::DpY
        | AddrMode::DpS
        | AddrMode::DpInd
        | AddrMode::DpIndX
        | AddrMode::DpIndY
        | AddrMode::DpLong
        | AddrMode::DpLongY
        | AddrMode::DpSY
        | AddrMode::Rel8 => 2,
        AddrMode::Abs | AddrMode::AbsX | AddrMode::AbsY | AddrMode::Rel16 => 3,
        AddrMode::Long | AddrMode::LongX => 4,
        AddrMode::Block => 3,
        AddrMode::Special => match opcode {
            0x4C | 0x6C | 0x7C => 3, // JMP
            0x5C => 4,               // JML long
            0xDC => 3,               // JML [abs]
            0x20 => 3,               // JSR
            0x22 => 4,               // JSL
            0xFC => 3,               // JSR (abs,X)
            0xF4 => 3,               // PEA
            0xD4 => 2,               // PEI
            0x42 => 2,               // WDM
            _ => return None,
        },
    };

    // Vérification de compatibilité op/mode (sinon repli).
    if is_read_op(op)
        && matches!(
            amode,
            AddrMode::Rel8
                | AddrMode::Rel16
                | AddrMode::Block
                | AddrMode::Special
                | AddrMode::Imp
                | AddrMode::Acc
        )
    {
        return None;
    }
    if is_rmw_op(op)
        && amode == AddrMode::Acc
        && !matches!(op, Op::Asl | Op::Rol | Op::Lsr | Op::Ror)
    {
        return None;
    }

    let bytes = fetch_bytes(cart, pbr, pc, len as usize)?;
    let mut successors = Vec::new();
    let mut linear = None;
    let mut control = false;

    match op {
        Op::Bpl | Op::Bmi | Op::Bvc | Op::Bvs | Op::Bcc | Op::Bcs | Op::Bne | Op::Beq => {
            if amode != AddrMode::Rel8 {
                return None;
            }
            let rel = bytes[1] as i8 as i16 as u16;
            let npc = next_pc(2);
            let target_pc = npc.wrapping_add(rel);
            let target = ((pbr as u32) << 16) | target_pc as u32;
            successors.push((target, mode_state));
            successors.push((next_addr(2), mode_state));
            control = true;
        }
        Op::Bra => {
            let rel = bytes[1] as i8 as i16 as u16;
            let target_pc = next_pc(2).wrapping_add(rel);
            let target = ((pbr as u32) << 16) | target_pc as u32;
            successors.push((target, mode_state));
            control = true;
        }
        Op::Brl => {
            let rel = u16::from_le_bytes([bytes[1], bytes[2]]);
            let target_pc = next_pc(3).wrapping_add(rel);
            let target = ((pbr as u32) << 16) | target_pc as u32;
            successors.push((target, mode_state));
            control = true;
        }
        Op::Jmp => {
            control = true;
            if opcode == 0x4C {
                let target_pc = u16::from_le_bytes([bytes[1], bytes[2]]);
                successors.push((((pbr as u32) << 16) | target_pc as u32, mode_state));
            } else if opcode == 0x7C {
                let base = u16::from_le_bytes([bytes[1], bytes[2]]);
                if allow_indirect_tables {
                    successors.extend(scan_jump_table(
                        cart, pbr, pc, base, mode_state, 64, enhanced,
                    ));
                    if enhanced {
                        let extra = scan_jump_table_extended(cart, pbr, pc, base, mode_state);
                        for succ in extra {
                            if !successors.contains(&succ) {
                                successors.push(succ);
                            }
                        }
                    }
                }
            } else if opcode == 0x6C {
                let ptr = u16::from_le_bytes([bytes[1], bytes[2]]);
                if let (Some(lo), Some(hi)) =
                    (rom_byte(cart, ptr as u32), rom_byte(cart, (ptr as u32) + 1))
                {
                    let target_pc = (lo as u16) | ((hi as u16) << 8);
                    successors.push((((pbr as u32) << 16) | target_pc as u32, mode_state));
                }
            }
        }
        Op::Jml => {
            control = true;
            if opcode == 0x5C {
                let target_pc = u16::from_le_bytes([bytes[1], bytes[2]]);
                let bank = bytes[3];
                successors.push((((bank as u32) << 16) | target_pc as u32, mode_state));
            } else if opcode == 0xDC {
                let ptr = u16::from_le_bytes([bytes[1], bytes[2]]);
                if let (Some(lo), Some(hi), Some(bank)) = (
                    rom_byte(cart, ptr as u32),
                    rom_byte(cart, (ptr as u32) + 1),
                    rom_byte(cart, (ptr as u32) + 2),
                ) {
                    let target_pc = (lo as u16) | ((hi as u16) << 8);
                    successors.push((((bank as u32) << 16) | target_pc as u32, mode_state));
                }
            }
        }
        Op::Jsr => {
            control = true;
            let target_pc = u16::from_le_bytes([bytes[1], bytes[2]]);
            successors.push((((pbr as u32) << 16) | target_pc as u32, mode_state));
            successors.push((next_addr(3), mode_state));
        }
        Op::Jsl => {
            control = true;
            let target_pc = u16::from_le_bytes([bytes[1], bytes[2]]);
            let bank = bytes[3];
            successors.push((((bank as u32) << 16) | target_pc as u32, mode_state));
            successors.push((next_addr(4), mode_state));
            if enhanced {
                let callee = ((bank as u32) << 16) | target_pc as u32;
                successors.extend(scan_inline_jsl(cart, pbr, next_pc(4), mode_state, callee));
            }
        }
        Op::JsrIndX => {
            control = true;
            let base = u16::from_le_bytes([bytes[1], bytes[2]]);
            if allow_indirect_tables {
                successors.extend(scan_jump_table(
                    cart, pbr, pc, base, mode_state, 64, enhanced,
                ));
                if enhanced {
                    let extra = scan_jump_table_extended(cart, pbr, pc, base, mode_state);
                    for succ in extra {
                        if !successors.contains(&succ) {
                            successors.push(succ);
                        }
                    }
                }
            }
            successors.push((next_addr(3), mode_state));
        }
        Op::Rts | Op::Rtl => {
            control = true;
        }
        Op::Rti => {
            control = true;
        }
        Op::Plp => {
            control = true;
            let nxt = next_addr(1);
            match p_stack.last().copied().flatten() {
                Some(restored) => {
                    let m = Mode {
                        e: mode_state.e,
                        m16: restored.m16,
                        x16: restored.x16,
                    }
                    .normalized();
                    successors.push((nxt, m));
                }
                None => {
                    for m in all_modes() {
                        if m.e == mode_state.e {
                            successors.push((nxt, m));
                        }
                    }
                }
            }
        }
        Op::Mvn | Op::Mvp => {
            control = true;
            successors.push((pc24, mode_state));
            successors.push((next_addr(3), mode_state));
        }
        Op::Rep | Op::Sep => {
            let imm = bytes[1];
            let e = mode_state.e;
            let mut m_flag_set = !mode_state.m16;
            let mut x_flag_set = !mode_state.x16;
            if op == Op::Rep {
                m_flag_set &= imm & FLAG_M == 0;
                x_flag_set &= imm & FLAG_X == 0;
            } else {
                m_flag_set |= imm & FLAG_M != 0;
                x_flag_set |= imm & FLAG_X != 0;
            }
            if e {
                m_flag_set = true;
                x_flag_set = true;
            }
            let new_mode = Mode {
                e,
                m16: !m_flag_set,
                x16: !x_flag_set,
            }
            .normalized();
            linear = Some((next_addr(2), new_mode));
            successors = vec![(next_addr(2), new_mode)];
        }
        Op::Xce => {
            control = true;
            let nxt = next_addr(1);
            let mut m1 = Mode {
                e: true,
                m16: false,
                x16: false,
            };
            let mut m2 = if mode_state.e {
                Mode {
                    e: false,
                    m16: false,
                    x16: false,
                }
            } else {
                mode_state
            };
            m1 = m1.normalized();
            m2 = m2.normalized();
            successors.push((nxt, m1));
            if m2 != m1 {
                successors.push((nxt, m2));
            }
        }
        _ => {
            if matches!(amode, AddrMode::Rel8 | AddrMode::Rel16 | AddrMode::Block) {
                return None;
            }
            if matches!(amode, AddrMode::Special) && !matches!(op, Op::Pea | Op::Pei | Op::Wdm) {
                return None;
            }
            if !(is_read_op(op)
                || is_store_op(op)
                || is_rmw_op(op)
                || matches!(
                    op,
                    Op::IncA
                        | Op::DecA
                        | Op::Rep
                        | Op::Sep
                        | Op::Xba
                        | Op::Pea
                        | Op::Pei
                        | Op::Per
                        | Op::Wdm
                )
                || (amode == AddrMode::Imp && (is_implied_supported(op))))
            {
                return None;
            }
            if matches!(op, Op::IncA | Op::DecA) && amode != AddrMode::Acc {
                return None;
            }
            if amode == AddrMode::Acc
                && !matches!(
                    op,
                    Op::Asl | Op::Rol | Op::Lsr | Op::Ror | Op::IncA | Op::DecA
                )
            {
                return None;
            }
            linear = Some((next_addr(len), mode_state));
            successors = vec![(next_addr(len), mode_state)];
        }
    }

    Some(Instr {
        pc24,
        opcode,
        op,
        mode: amode,
        control,
        successors,
        linear,
    })
}

fn vector_u16(cart: &Cartridge, addr: u32) -> Option<u16> {
    let lo = rom_byte(cart, addr)? as u16;
    let hi = rom_byte(cart, addr + 1)? as u16;
    Some(lo | (hi << 8))
}

fn roots(cart: &Cartridge) -> Vec<(u32, Mode)> {
    let mut out = Vec::new();
    let reset = 0xFFFCu32;
    if let Some(pc) = vector_u16(cart, reset) {
        out.push((
            pc as u32,
            Mode {
                e: true,
                m16: false,
                x16: false,
            },
        ));
    }
    let native = [0xFFE4u32, 0xFFE6, 0xFFEA, 0xFFEE];
    let emu = [0xFFF4u32, 0xFFF8, 0xFFFA, 0xFFFE, 0xFFFE];
    for v in native {
        if let Some(pc) = vector_u16(cart, v) {
            for m in [
                Mode {
                    e: false,
                    m16: false,
                    x16: false,
                },
                Mode {
                    e: false,
                    m16: true,
                    x16: false,
                },
                Mode {
                    e: false,
                    m16: false,
                    x16: true,
                },
                Mode {
                    e: false,
                    m16: true,
                    x16: true,
                },
            ] {
                out.push((pc as u32, m));
            }
        }
    }
    for v in emu {
        if let Some(pc) = vector_u16(cart, v) {
            out.push((
                pc as u32,
                Mode {
                    e: true,
                    m16: false,
                    x16: false,
                },
            ));
        }
    }
    out
}

/// Effet approximatif d'une instruction sur la pile de modes P poussés par PHP.
fn stack_effect(op: Op, mode: Mode, stack: &mut Vec<Option<Mode>>) {
    match op {
        Op::Php => stack.push(Some(mode)),
        Op::Pha
        | Op::Phx
        | Op::Phy
        | Op::Phb
        | Op::Phd
        | Op::Pea
        | Op::Pei
        | Op::Per
        | Op::Jsr
        | Op::Jsl
        | Op::JsrIndX => {
            if stack.len() >= 64 {
                stack.remove(0);
            }
            stack.push(None);
        }
        Op::Plp | Op::Pla | Op::Plx | Op::Ply | Op::Plb | Op::Pld | Op::Rts | Op::Rtl | Op::Rti => {
            stack.pop();
        }
        _ => {}
    }
}

type NodeKey = (u32, Mode);
type Nodes = HashMap<NodeKey, Instr>;
type Leaders = BTreeSet<NodeKey>;

fn discover_with(cart: &Cartridge, enhanced: bool) -> (Nodes, Leaders) {
    let mut nodes: Nodes = HashMap::new();
    let mut leaders: Leaders = BTreeSet::new();
    let mut queue: VecDeque<(u32, Mode, Vec<Option<Mode>>)> = VecDeque::new();
    for (addr, m) in roots(cart) {
        let m = m.normalized();
        if leaders.insert((addr, m)) {
            queue.push_back((addr, m, Vec::new()));
        }
    }
    const MAX_NODES: usize = 60_000;
    while let Some((addr, m, p_stack)) = queue.pop_front() {
        let key = (addr, m);
        if nodes.contains_key(&key) {
            continue;
        }
        if nodes.len() >= MAX_NODES {
            break;
        }
        let Some(info) = analyze_instr(cart, addr, m, &p_stack, enhanced) else {
            continue;
        };
        let succs = info.successors.clone();
        let op = info.op;
        nodes.insert(key, info);
        let mut stack_after = p_stack;
        stack_effect(op, m, &mut stack_after);
        for (saddr, sm) in succs {
            if !nodes.contains_key(&(saddr, sm)) {
                queue.push_back((saddr, sm, stack_after.clone()));
            }
        }
    }
    // Les cibles de sauts/appels et les retours de JSR/JSL sont des leaders.
    for info in nodes.values() {
        if info.control {
            for &succ in &info.successors {
                if nodes.contains_key(&succ) {
                    leaders.insert(succ);
                }
            }
        }
    }
    // Tout nœud avec plusieurs prédécesseurs (entrées multiples) est un leader.
    let mut pred_count: HashMap<(u32, Mode), u32> = HashMap::new();
    for (key, info) in &nodes {
        for &succ in &info.successors {
            if succ != *key {
                *pred_count.entry(succ).or_insert(0) += 1;
            }
        }
    }
    for (key, count) in pred_count {
        if count > 1 && nodes.contains_key(&key) {
            leaders.insert(key);
        }
    }
    (nodes, leaders)
}

fn build_blocks(nodes: &Nodes, leaders: &Leaders) -> Vec<Block> {
    let mut blocks = Vec::new();
    for &start in leaders {
        if !nodes.contains_key(&start) {
            continue;
        }
        let mut instrs = Vec::new();
        let mut cur_key = start;
        let bank = (start.0 >> 16) as u8;
        let pc = (start.0 & 0xFFFF) as u16;
        let function = format!("sfc_blk_{:02x}_{:04x}_{:x}", bank, pc, start.1.bits());
        let mut guard = 0;
        while let Some(info) = nodes.get(&cur_key) {
            instrs.push(info.clone());
            if info.control {
                break;
            }
            let Some(next) = info.linear else {
                break;
            };
            if leaders.contains(&next) {
                break;
            }
            if !nodes.contains_key(&next) {
                break;
            }
            cur_key = next;
            guard += 1;
            if guard > 100_000 {
                break;
            }
        }
        if !instrs.is_empty() {
            blocks.push(Block {
                key: start,
                instrs,
                function,
            });
        }
    }
    blocks
}

fn c_op(op: Op) -> &'static str {
    match op {
        Op::Brk => "SFC_OP_BRK",
        Op::Cop => "SFC_OP_COP",
        Op::Wdm => "SFC_OP_WDM",
        Op::Ora => "SFC_OP_ORA",
        Op::And => "SFC_OP_AND",
        Op::Eor => "SFC_OP_EOR",
        Op::Adc => "SFC_OP_ADC",
        Op::Sbc => "SFC_OP_SBC",
        Op::Cmp => "SFC_OP_CMP",
        Op::Lda => "SFC_OP_LDA",
        Op::Sta => "SFC_OP_STA",
        Op::Asl => "SFC_OP_ASL",
        Op::Rol => "SFC_OP_ROL",
        Op::Lsr => "SFC_OP_LSR",
        Op::Ror => "SFC_OP_ROR",
        Op::Inc => "SFC_OP_INC",
        Op::Dec => "SFC_OP_DEC",
        Op::IncA => "SFC_OP_INCA",
        Op::DecA => "SFC_OP_DECA",
        Op::Bit => "SFC_OP_BIT",
        Op::Tsb => "SFC_OP_TSB",
        Op::Trb => "SFC_OP_TRB",
        Op::Stz => "SFC_OP_STZ",
        Op::Ldx => "SFC_OP_LDX",
        Op::Ldy => "SFC_OP_LDY",
        Op::Stx => "SFC_OP_STX",
        Op::Sty => "SFC_OP_STY",
        Op::Cpx => "SFC_OP_CPX",
        Op::Cpy => "SFC_OP_CPY",
        Op::Bpl => "SFC_OP_BPL",
        Op::Bmi => "SFC_OP_BMI",
        Op::Bvc => "SFC_OP_BVC",
        Op::Bvs => "SFC_OP_BVS",
        Op::Bcc => "SFC_OP_BCC",
        Op::Bcs => "SFC_OP_BCS",
        Op::Bne => "SFC_OP_BNE",
        Op::Beq => "SFC_OP_BEQ",
        Op::Bra => "SFC_OP_BRA",
        Op::Brl => "SFC_OP_BRL",
        Op::Clc => "SFC_OP_CLC",
        Op::Sec => "SFC_OP_SEC",
        Op::Cli => "SFC_OP_CLI",
        Op::Sei => "SFC_OP_SEI",
        Op::Clv => "SFC_OP_CLV",
        Op::Cld => "SFC_OP_CLD",
        Op::Sed => "SFC_OP_SED",
        Op::Rep => "SFC_OP_REP",
        Op::Sep => "SFC_OP_SEP",
        Op::Nop => "SFC_OP_NOP",
        Op::Xba => "SFC_OP_XBA",
        Op::Xce => "SFC_OP_XCE",
        Op::Php => "SFC_OP_PHP",
        Op::Plp => "SFC_OP_PLP",
        Op::Pha => "SFC_OP_PHA",
        Op::Pla => "SFC_OP_PLA",
        Op::Phx => "SFC_OP_PHX",
        Op::Plx => "SFC_OP_PLX",
        Op::Phy => "SFC_OP_PHY",
        Op::Ply => "SFC_OP_PLY",
        Op::Phb => "SFC_OP_PHB",
        Op::Plb => "SFC_OP_PLB",
        Op::Phk => "SFC_OP_PHK",
        Op::Phd => "SFC_OP_PHD",
        Op::Pld => "SFC_OP_PLD",
        Op::Pea => "SFC_OP_PEA",
        Op::Pei => "SFC_OP_PEI",
        Op::Per => "SFC_OP_PER",
        Op::Jmp => "SFC_OP_JMP",
        Op::Jml => "SFC_OP_JML",
        Op::Jsr => "SFC_OP_JSR",
        Op::Jsl => "SFC_OP_JSL",
        Op::Rts => "SFC_OP_RTS",
        Op::Rtl => "SFC_OP_RTL",
        Op::Rti => "SFC_OP_RTI",
        Op::JsrIndX => "SFC_OP_JSRINDX",
        Op::Wai => "SFC_OP_WAI",
        Op::Stp => "SFC_OP_STP",
        Op::Inx => "SFC_OP_INX",
        Op::Dex => "SFC_OP_DEX",
        Op::Iny => "SFC_OP_INY",
        Op::Dey => "SFC_OP_DEY",
        Op::Tcs => "SFC_OP_TCS",
        Op::Tsc => "SFC_OP_TSC",
        Op::Tcd => "SFC_OP_TCD",
        Op::Tdc => "SFC_OP_TDC",
        Op::Tax => "SFC_OP_TAX",
        Op::Txa => "SFC_OP_TXA",
        Op::Tay => "SFC_OP_TAY",
        Op::Tya => "SFC_OP_TYA",
        Op::Tsx => "SFC_OP_TSX",
        Op::Txs => "SFC_OP_TXS",
        Op::Txy => "SFC_OP_TXY",
        Op::Tyx => "SFC_OP_TYX",
        Op::Mvn => "SFC_OP_MVN",
        Op::Mvp => "SFC_OP_MVP",
    }
}

fn c_mode(mode: AddrMode) -> &'static str {
    match mode {
        AddrMode::Imp => "SFC_MODE_IMP",
        AddrMode::Acc => "SFC_MODE_ACC",
        AddrMode::Imm => "SFC_MODE_IMM",
        AddrMode::Dp => "SFC_MODE_DP",
        AddrMode::DpX => "SFC_MODE_DPX",
        AddrMode::DpY => "SFC_MODE_DPY",
        AddrMode::DpS => "SFC_MODE_DPS",
        AddrMode::DpInd => "SFC_MODE_DPIND",
        AddrMode::DpIndX => "SFC_MODE_DPINDX",
        AddrMode::DpIndY => "SFC_MODE_DPINDY",
        AddrMode::DpLong => "SFC_MODE_DPLONG",
        AddrMode::DpLongY => "SFC_MODE_DPLONGY",
        AddrMode::DpSY => "SFC_MODE_DPSY",
        AddrMode::Abs => "SFC_MODE_ABS",
        AddrMode::AbsX => "SFC_MODE_ABSX",
        AddrMode::AbsY => "SFC_MODE_ABSY",
        AddrMode::Long => "SFC_MODE_LONG",
        AddrMode::LongX => "SFC_MODE_LONGX",
        AddrMode::Rel8 => "SFC_MODE_REL8",
        AddrMode::Rel16 => "SFC_MODE_REL16",
        AddrMode::Block => "SFC_MODE_BLOCK",
        AddrMode::Special => "SFC_MODE_SPECIAL",
    }
}

fn emit_call(instr: &Instr) -> Option<String> {
    let op = instr.op;
    if is_read_op(op) {
        return Some(format!(
            "sfc_exec_readop(cpu, rt, {}, {});",
            c_op(op),
            c_mode(instr.mode)
        ));
    }
    if is_store_op(op) {
        return Some(format!(
            "sfc_exec_store(cpu, rt, {}, {});",
            c_op(op),
            c_mode(instr.mode)
        ));
    }
    if is_rmw_op(op) {
        if instr.mode == AddrMode::Acc {
            return Some(format!("sfc_exec_acc(cpu, rt, {});", c_op(op)));
        }
        return Some(format!(
            "sfc_exec_rmw(cpu, rt, {}, {});",
            c_op(op),
            c_mode(instr.mode)
        ));
    }
    if is_branch8(op) {
        return Some(format!("sfc_exec_branch(cpu, rt, {});", c_op(op)));
    }
    let line = match op {
        Op::IncA | Op::DecA => format!("sfc_exec_incdec_a(cpu, rt, {});", c_op(op)),
        Op::Bra => "sfc_exec_bra(cpu, rt);".to_string(),
        Op::Brl => "sfc_exec_brl(cpu, rt);".to_string(),
        Op::Rep | Op::Sep => format!("sfc_exec_rep_sep(cpu, rt, {});", c_op(op)),
        Op::Xba => "sfc_exec_xba(cpu, rt);".to_string(),
        Op::Pea => "sfc_exec_pea(cpu, rt);".to_string(),
        Op::Pei => "sfc_exec_pei(cpu, rt);".to_string(),
        Op::Per => "sfc_exec_per(cpu, rt);".to_string(),
        Op::Jmp => format!("sfc_exec_jmp(cpu, rt, 0x{:02X});", instr.opcode),
        Op::Jml => format!("sfc_exec_jml(cpu, rt, 0x{:02X});", instr.opcode),
        Op::Jsr => "sfc_exec_jsr(cpu, rt);".to_string(),
        Op::Jsl => "sfc_exec_jsl(cpu, rt);".to_string(),
        Op::JsrIndX => "sfc_exec_jsr_indx(cpu, rt);".to_string(),
        Op::Rts => "sfc_exec_rts(cpu, rt);".to_string(),
        Op::Rtl => "sfc_exec_rtl(cpu, rt);".to_string(),
        Op::Rti => "sfc_exec_rti(cpu, rt);".to_string(),
        Op::Mvn | Op::Mvp => format!("sfc_exec_block_move(cpu, rt, {});", c_op(op)),
        Op::Wdm => "sfc_exec_wdm(cpu, rt);".to_string(),
        _ if is_implied_supported(op) => {
            format!("sfc_exec_implied(cpu, rt, {});", c_op(op))
        }
        _ => return None,
    };
    Some(line)
}

pub fn generate_c(
    cart: &Cartridge,
    out_dir: &Path,
    library_name: &str,
) -> Result<Manifest, String> {
    // Découverte legacy d'abord : ses blocs gardent exactement leur ordre et
    // leur fichier `bank_XX_N.c` d'origine (ancres d'overrides stables). Les
    // blocs supplémentaires issus de la découverte étendue sont ajoutés
    // après, sans renuméroter les fichiers existants.
    let (legacy_nodes, legacy_leaders) = discover_with(cart, false);
    let legacy_blocks = build_blocks(&legacy_nodes, &legacy_leaders);
    let legacy_keys: BTreeSet<(u32, Mode)> = legacy_blocks.iter().map(|b| b.key).collect();
    let (nodes, leaders) = discover_with(cart, true);
    let enhanced_blocks = build_blocks(&nodes, &leaders);
    let mut blocks = legacy_blocks;
    for block in enhanced_blocks {
        if !legacy_keys.contains(&block.key) {
            blocks.push(block);
        }
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("création {}: {e}", out_dir.display()))?;
    let abi_h = include_str!("../assets/sfc_abi.h");
    let helpers_h = include_str!("../assets/sfc_cpu_helpers.h");
    std::fs::write(out_dir.join("sfc_abi.h"), abi_h)
        .map_err(|e| format!("écriture sfc_abi.h: {e}"))?;
    std::fs::write(out_dir.join("sfc_cpu_helpers.h"), helpers_h)
        .map_err(|e| format!("écriture sfc_cpu_helpers.h: {e}"))?;
    let overrides_h = include_str!("../assets/sfc_overrides.h");
    std::fs::write(out_dir.join("sfc_overrides.h"), overrides_h)
        .map_err(|e| format!("écriture sfc_overrides.h: {e}"))?;

    let mut by_bank: BTreeMap<u8, Vec<&Block>> = BTreeMap::new();
    for b in &blocks {
        let bank = (b.key.0 >> 16) as u8;
        by_bank.entry(bank).or_default().push(b);
    }
    let mut manifest_blocks = Vec::new();

    let mut gen_h = format!(
        "#ifndef SFC_GENERATED_H\n#define SFC_GENERATED_H\n#include \"sfc_abi.h\"\n#include \"sfc_overrides.h\"\n#define SFC_CODEGEN_VERSION {}u\n",
        CODEGEN_VERSION
    );
    for b in &blocks {
        writeln!(
            gen_h,
            "void {}(SfcCpuState *cpu, SfcRuntimeApi *rt);",
            b.function
        )
        .unwrap();
    }
    gen_h.push_str("#endif\n");
    std::fs::write(out_dir.join("sfc_generated.h"), gen_h)
        .map_err(|e| format!("écriture sfc_generated.h: {e}"))?;

    let mut compiled_files = vec!["dispatch.c".to_string()];
    const BLOCKS_PER_FILE: usize = 512;
    for (bank, bank_blocks) in &by_bank {
        for (chunk_idx, chunk) in bank_blocks.chunks(BLOCKS_PER_FILE).enumerate() {
            let filename = format!("bank_{:02x}_{}.c", bank, chunk_idx);
            let mut c = String::new();
            c.push_str("#include \"sfc_generated.h\"\n#include \"sfc_cpu_helpers.h\"\n\n");
            for b in chunk {
                manifest_blocks.push(BlockEntry {
                    bank: *bank,
                    pc: (b.key.0 & 0xFFFF) as u16,
                    pc24: b.key.0,
                    mode: b.key.1.bits(),
                    function: b.function.clone(),
                    source: filename.clone(),
                    instructions: b.instrs.len() as u32,
                });
                writeln!(
                    c,
                    "void {}(SfcCpuState *cpu, SfcRuntimeApi *rt) {{",
                    b.function
                )
                .unwrap();
                let is_emu = b.key.1.e;
                for instr in &b.instrs {
                    let Some(call) = emit_call(instr) else {
                        return Err(format!(
                            "instruction non supportée à {:06x} ({:?} {:?})",
                            instr.pc24, instr.op, instr.mode
                        ));
                    };
                    writeln!(
                        c,
                        "    /* {:06x}: {:02x} {:?} {:?} */",
                        instr.pc24, instr.opcode, instr.op, instr.mode
                    )
                    .unwrap();
                    writeln!(c, "    {}", call).unwrap();
                    if is_emu || instr.op == Op::Xce {
                        writeln!(c, "    sfc_finish_instr(cpu);").unwrap();
                    }
                    if matches!(instr.op, Op::Cli | Op::Sei | Op::Rep | Op::Sep) {
                        writeln!(
                            c,
                            "    *rt->cpu_i_flag = (uint8_t)((cpu->p & 0x04u) != 0u);"
                        )
                        .unwrap();
                    }
                    writeln!(
                        c,
                        "    if (*rt->nmi_pending != 0u || *rt->irq_pending != 0u) {{ if (rt->boundary(rt->ctx, cpu)) return; }}"
                    )
                    .unwrap();
                }
                c.push_str("}\n\n");
            }
            std::fs::write(out_dir.join(&filename), c)
                .map_err(|e| format!("écriture {filename}: {e}"))?;
            compiled_files.push(filename);
        }
    }
    manifest_blocks.sort_by_key(|b| (b.pc24, b.mode));

    let mut dispatch = String::new();
    dispatch.push_str("#include \"sfc_generated.h\"\n\n");
    dispatch.push_str("typedef struct SfcBlockEntry {\n");
    dispatch.push_str("    uint32_t key;\n");
    dispatch.push_str("    uint32_t insns;\n");
    dispatch.push_str("    void (*fn)(SfcCpuState *cpu, SfcRuntimeApi *rt);\n");
    dispatch.push_str("} SfcBlockEntry;\n\n");
    let table_size = (blocks.len().max(1) * 2).next_power_of_two().max(2);
    let mut slots: Vec<Option<&Block>> = vec![None; table_size];
    for b in &blocks {
        let key = b.key.0 | (b.key.1.bits() << 24);
        let mut idx = (key.wrapping_mul(2654435761) as usize) & (table_size - 1);
        loop {
            match slots[idx] {
                None => {
                    slots[idx] = Some(b);
                    break;
                }
                Some(existing) => {
                    let ekey = existing.key.0 | (existing.key.1.bits() << 24);
                    if ekey == key {
                        return Err(format!("clé de bloc dupliquée : {key:#x}"));
                    }
                    idx = (idx + 1) & (table_size - 1);
                }
            }
        }
    }
    writeln!(
        dispatch,
        "static const SfcBlockEntry sfc_blocks[{}] = {{",
        table_size
    )
    .unwrap();
    for slot in slots {
        match slot {
            Some(b) => {
                let key = b.key.0 | (b.key.1.bits() << 24);
                writeln!(
                    dispatch,
                    "    {{ 0x{:08X}u, {}u, {} }},",
                    key,
                    b.instrs.len(),
                    b.function
                )
                .unwrap();
            }
            None => dispatch.push_str("    { 0u, 0u, 0 },\n"),
        }
    }
    dispatch.push_str("};\n\n");
    writeln!(dispatch, "#define SFC_BLOCKS_SIZE {}u", table_size).unwrap();
    dispatch.push_str("SFC_EXPORT uint32_t sfc_abi_version(void) { return SFC_ABI_VERSION; }\n\n");
    dispatch.push_str("static uint32_t sfc_override_flags_state = 0xFFFFFFFFu;\n");
    dispatch.push_str("static uint32_t sfc_wide_margin_state = 0u;\n");
    dispatch.push_str("SFC_EXPORT void sfc_set_override_flags(uint32_t mask) { sfc_override_flags_state = mask; }\n");
    dispatch.push_str(
        "SFC_EXPORT uint32_t sfc_get_override_flags(void) { return sfc_override_flags_state; }\n",
    );
    dispatch.push_str("SFC_EXPORT void sfc_set_wide_margin(uint32_t margin) { sfc_wide_margin_state = margin > 128u ? 128u : margin; }\n");
    dispatch.push_str(
        "SFC_EXPORT uint32_t sfc_get_wide_margin(void) { return sfc_wide_margin_state; }\n\n",
    );
    dispatch.push_str(
        "SFC_EXPORT uint32_t sfc_try_run(uint32_t pc24, uint32_t mode_bits, SfcCpuState *cpu, SfcRuntimeApi *rt) {\n",
    );
    dispatch.push_str("    uint32_t key = (pc24 & 0x00FFFFFFu) | ((mode_bits & 7u) << 24);\n");
    dispatch.push_str("    uint32_t idx = (key * 2654435761u) & (SFC_BLOCKS_SIZE - 1u);\n");
    dispatch.push_str("    for (uint32_t probe = 0u; probe < SFC_BLOCKS_SIZE; probe++) {\n");
    dispatch.push_str("        const SfcBlockEntry *e = &sfc_blocks[idx];\n");
    dispatch.push_str("        if (e->fn == 0) { return 0u; }\n");
    dispatch.push_str("        if (e->key == key) { e->fn(cpu, rt); return e->insns; }\n");
    dispatch.push_str("        idx = (idx + 1u) & (SFC_BLOCKS_SIZE - 1u);\n");
    dispatch.push_str("    }\n    return 0u;\n}\n");
    std::fs::write(out_dir.join("dispatch.c"), dispatch)
        .map_err(|e| format!("écriture dispatch.c: {e}"))?;

    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        abi_version: ABI_VERSION,
        codegen_version: CODEGEN_VERSION,
        rom_fnv1a64: format!("{:016x}", fnv1a64(&cart.rom)),
        rom_len: cart.rom.len() as u64,
        title: cart.title.clone(),
        library: library_name.to_string(),
        blocks: manifest_blocks,
        overrides: None,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("sérialisation manifeste: {e}"))?;
    std::fs::write(out_dir.join("manifest.json"), manifest_json)
        .map_err(|e| format!("écriture manifest.json: {e}"))?;
    let _ = compiled_files;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_cart() -> Cartridge {
        let mut rom = vec![0u8; 0x8000];
        let h = &mut rom[0x7FC0..0x8000];
        h[..8].copy_from_slice(b"CG TEST!");
        h[0x15] = 0x20; // LoROM
        h[0x17] = 0x05;
        h[0x19] = 0x01;
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        Cartridge::from_bytes(rom).expect("cartouche synthétique valide")
    }

    fn write(cart: &mut Cartridge, bank: u8, pc: u16, bytes: &[u8]) {
        let off = (((bank & 0x7F) as usize) << 15) | (pc as usize & 0x7FFF);
        cart.rom[off..off + bytes.len()].copy_from_slice(bytes);
    }

    fn write16(cart: &mut Cartridge, bank: u8, pc: u16, val: u16) {
        write(cart, bank, pc, &val.to_le_bytes());
    }

    #[test]
    fn rom_byte_direct_rejects_mirror_wrap() {
        let cart = synth_cart();
        assert!(rom_byte_direct(&cart, 0x009000).is_some());
        assert!(rom_byte_direct(&cart, 0x809000).is_some());
        assert!(rom_byte_direct(&cart, 0x449000).is_none());
        assert!(rom_byte_direct(&cart, 0xC09000).is_none());
        assert!(rom_byte_direct(&cart, 0x7E9000).is_none());
    }

    #[test]
    fn inline_jsl_requires_signature_and_bounds_candidates() {
        let mut cart = synth_cart();
        // Routine appelée avec TSC ; TCD puis RTL.
        write(&mut cart, 0, 0x9000, &[0x3B, 0x5B, 0x6B]);
        // Entrée de tâche cible et instruction de reprise.
        write(&mut cart, 0, 0x9100, &[0xEA, 0x60]);
        write(&mut cart, 0, 0x8010, &[0x60]);
        assert!(looks_like_inline_args_callee(&cart, 0x009000));

        let mode = Mode {
            e: false,
            m16: false,
            x16: false,
        };
        // Appel JSL + 5 octets inline (params puis dl cible) -> reprise 5 octets plus loin.
        let mut caller = synth_cart();
        write(&mut caller, 0, 0x9000, &[0x3B, 0x5B, 0x6B]);
        write(&mut caller, 0, 0x9100, &[0xEA, 0x60]);
        write(&mut caller, 0, 0x8010, &[0x60]);
        // next_pc = 0x8004 : [params 18,04][cible 00 91 80][reprise 60]
        write(
            &mut caller,
            0,
            0x8004,
            &[0x18, 0x04, 0x00, 0x91, 0x80, 0x60],
        );
        let out = scan_inline_jsl(&caller, 0, 0x8004, mode, 0x009000);
        assert_eq!(out, vec![(0x809100, mode), (0x008009, mode)]);

        // 3 octets inline (dl cible seulement) -> reprise 3 octets plus loin.
        write(&mut caller, 0, 0x8004, &[0x00, 0x91, 0x80, 0x60]);
        let out = scan_inline_jsl(&caller, 0, 0x8004, mode, 0x009000);
        assert_eq!(out, vec![(0x809100, mode), (0x008007, mode)]);

        // Signature absente : aucun candidat même avec des octets qui ressemblent à un pointeur.
        let mut no_sig = synth_cart();
        write(&mut no_sig, 0, 0x9000, &[0x3B, 0xEA, 0x5B, 0x6B]);
        write(&mut no_sig, 0, 0x9100, &[0x60]);
        write(&mut no_sig, 0, 0x8004, &[0x00, 0x91, 0x80, 0x60]);
        assert!(!looks_like_inline_args_callee(&no_sig, 0x009000));
        assert!(scan_inline_jsl(&no_sig, 0, 0x8004, mode, 0x009000).is_empty());

        // Pointeur vers une banque hors ROM (miroir) : rejeté sans repli.
        write(
            &mut caller,
            0,
            0x8004,
            &[0x00, 0x91, 0x44, 0x60, 0x60, 0x60],
        );
        assert!(scan_inline_jsl(&caller, 0, 0x8004, mode, 0x009000).is_empty());

        // Cible sur opcode non supporté (BRK) : rejetée.
        write(&mut caller, 0, 0x9100, &[0x00, 0x60]);
        write(&mut caller, 0, 0x8004, &[0x00, 0x91, 0x80, 0x60]);
        assert!(scan_inline_jsl(&caller, 0, 0x8004, mode, 0x009000).is_empty());

        // Deux candidats valides (3 et 5 octets) : seul le plus court est retenu.
        let mut both = synth_cart();
        write(&mut both, 0, 0x9000, &[0x3B, 0x5B, 0x6B]);
        write(&mut both, 0, 0x9100, &[0x60]);
        write(&mut both, 0, 0xEA80, &[0x60]);
        // 3 octets : cible 80:9100, reprise 00:8007 (NOP).
        // 5 octets : cible 80:EA80, reprise 00:8009 (RTS).
        write(
            &mut both,
            0,
            0x8004,
            &[0x00, 0x91, 0x80, 0xEA, 0x80, 0x60, 0x60],
        );
        assert_eq!(
            scan_inline_jsl(&both, 0, 0x8004, mode, 0x009000),
            vec![(0x809100, mode), (0x008007, mode)]
        );

        // Appel en fin de banque : pas de lecture qui déborde dans la banque
        // suivante par repli u16, ni de reprise hors banque.
        let mut edge = synth_cart();
        write(&mut edge, 0, 0x9000, &[0x3B, 0x5B, 0x6B]);
        write(&mut edge, 0, 0x9100, &[0x60]);
        assert!(scan_inline_jsl(&edge, 0, 0xFFFD, mode, 0x009000).is_empty());
        assert!(scan_inline_jsl(&edge, 0, 0xFFFF, mode, 0x009000).is_empty());
    }

    #[test]
    fn inline_jsl_targets_and_resume_are_discovered() {
        let mut cart = synth_cart();
        // $8000 : JSL $009000 ; octets inline (5) ; RTS
        write(
            &mut cart,
            0,
            0x8000,
            &[0x22, 0x00, 0x90, 0x00, 0x18, 0x04, 0x00, 0x91, 0x80, 0x60],
        );
        write(&mut cart, 0, 0x9000, &[0x3B, 0x5B, 0x6B]);
        write(&mut cart, 0, 0x9100, &[0xEA, 0x60]);
        let (nodes, leaders) = discover_with(&cart, true);
        let mode = Mode {
            e: true,
            m16: false,
            x16: false,
        };
        assert!(nodes.contains_key(&(0x809100, mode)));
        assert!(nodes.contains_key(&(0x008009, mode)));
        assert!(leaders.contains(&(0x809100, mode)));
        assert!(leaders.contains(&(0x008009, mode)));
    }

    #[test]
    fn jump_table_skips_holes_and_stays_bounded() {
        let mut cart = synth_cart();
        let mode = Mode {
            e: false,
            m16: false,
            x16: false,
        };
        // Table avec cases vides $FFFF : les cibles valides après les trous
        // doivent être découvertes.
        write(
            &mut cart,
            0,
            0x8100,
            &[0xFF, 0xFF, 0x20, 0x80, 0xFF, 0xFF, 0x40, 0x80, 0xFF, 0xFF],
        );
        write(&mut cart, 0, 0x8020, &[0x60]);
        write(&mut cart, 0, 0x8040, &[0x60]);
        let out = scan_jump_table(&cart, 0, 0x8000, 0x8100, mode, 64, true);
        assert_eq!(
            out,
            vec![(0x008020, mode), (0x008040, mode)],
            "trous $FFFF sautés"
        );

        // Borne max_entries : 64 entrées valides, la 65e ne doit pas être lue.
        let mut big = synth_cart();
        for i in 0..64u16 {
            write16(&mut big, 0, 0x8100 + i * 2, 0x9000 + i * 2);
            write(&mut big, 0, 0x9000 + i * 2, &[0x60]);
        }
        // 65e entrée dans la table voisine (doit rester hors borne).
        write16(&mut big, 0, 0x8100 + 64 * 2, 0x9200);
        write(&mut big, 0, 0x9200, &[0x60]);
        let out = scan_jump_table(&big, 0, 0x8000, 0x8100, mode, 64, true);
        assert_eq!(out.len(), 64);
        assert!(out.contains(&(0x009000, mode)));
        assert!(!out.contains(&(0x009200, mode)));
        let out8 = scan_jump_table(&big, 0, 0x8000, 0x8100, mode, 8, true);
        assert_eq!(out8.len(), 8);

        // Pointeur hors ROM (miroir) : arrêt propre, pas d'ajout.
        let mut bad = synth_cart();
        write16(&mut bad, 0, 0x8100, 0x8020);
        write16(&mut bad, 0, 0x8102, 0x1234); // LoROM $0000-$7FFF invalide
        write16(&mut bad, 0, 0x8104, 0x8040);
        write(&mut bad, 0, 0x8020, &[0x60]);
        let out = scan_jump_table(&bad, 0, 0x8000, 0x8100, mode, 64, true);
        assert_eq!(out, vec![(0x008020, mode)]);

        // Écart > MAX_DELTA : arrêt propre.
        let mut far = synth_cart();
        write16(&mut far, 0, 0x8100, 0x8020);
        write16(&mut far, 0, 0x8102, 0xA000); // > 0x1000 de $8020
        write16(&mut far, 0, 0x8104, 0x8040);
        write(&mut far, 0, 0x8020, &[0x60]);
        write(&mut far, 0, 0xA000, &[0x60]);
        let out = scan_jump_table(&far, 0, 0x8000, 0x8100, mode, 64, true);
        assert_eq!(out, vec![(0x008020, mode)]);
    }

    #[test]
    fn extended_jump_table_covers_beyond_64_entries() {
        let mut cart = synth_cart();
        let mode = Mode {
            e: false,
            m16: false,
            x16: false,
        };
        // Table de 80 entrées valides, au-delà de la borne stricte de 64.
        for i in 0..80u16 {
            let target = 0x9000 + i * 2;
            write16(&mut cart, 0, 0x8100 + i * 2, target);
            write(&mut cart, 0, target, &[0x60]); // RTS
        }
        let strict = scan_jump_table(&cart, 0, 0x8000, 0x8100, mode, 64, true);
        assert_eq!(strict.len(), 64);
        let extended = scan_jump_table_extended(&cart, 0, 0x8000, 0x8100, mode);
        assert_eq!(extended.len(), 80);
        assert_eq!(extended[63], (0x009000 + 63 * 2, mode));
        assert_eq!(extended[64], (0x009000 + 64 * 2, mode));
        assert_eq!(extended[79], (0x009000 + 79 * 2, mode));
    }

    #[test]
    fn extended_jump_table_covers_more_than_128_entries() {
        let mut cart = synth_cart();
        let mode = Mode {
            e: true,
            m16: false,
            x16: false,
        };
        // Table de 160 entrées (waits >128 mots).
        for i in 0..160u16 {
            let target = 0x9000 + i * 2;
            write16(&mut cart, 0, 0x8200 + i * 2, target);
            write(&mut cart, 0, target, &[0x60]);
        }
        let extended = scan_jump_table_extended(&cart, 0, 0x8000, 0x8200, mode);
        assert_eq!(extended.len(), 160);
        assert_eq!(extended[127], (0x009000 + 127 * 2, mode));
        assert_eq!(extended[128], (0x009000 + 128 * 2, mode));
        assert_eq!(extended[159], (0x009000 + 159 * 2, mode));
    }

    #[test]
    fn extended_jump_table_allows_delta_above_legacy_bound() {
        let mut cart = synth_cart();
        let mode = Mode {
            e: false,
            m16: false,
            x16: false,
        };
        write16(&mut cart, 0, 0x8300, 0x8020);
        write16(&mut cart, 0, 0x8302, 0xA000); // écart > 0x1000
        write16(&mut cart, 0, 0x8304, 0x8050);
        for &target in &[0x8020u16, 0xA000, 0x8050] {
            write(&mut cart, 0, target, &[0x60]);
        }
        let strict = scan_jump_table(&cart, 0, 0x8000, 0x8300, mode, 64, true);
        assert_eq!(strict, vec![(0x008020, mode)], "borne stricte inchangée");
        let extended = scan_jump_table_extended(&cart, 0, 0x8000, 0x8300, mode);
        assert_eq!(
            extended,
            vec![(0x008020, mode), (0x00A000, mode), (0x008050, mode)]
        );
    }

    #[test]
    fn extended_jump_table_rejects_invalid_opcodes_and_caps_scan() {
        let mode = Mode {
            e: false,
            m16: false,
            x16: false,
        };
        // Opcodes non compilables en entrée de cible (BRK/COP/WAI/STP) :
        // rejetés et le scan s'arrête fail-closed avant l'entrée suivante.
        for invalid in [0x00u8, 0x02, 0xCB, 0xDB] {
            let mut cart = synth_cart();
            write16(&mut cart, 0, 0x8100, 0x9000);
            write16(&mut cart, 0, 0x8102, 0x9002);
            write16(&mut cart, 0, 0x8104, 0x9004);
            write(&mut cart, 0, 0x9000, &[0x60]);
            write(&mut cart, 0, 0x9002, &[invalid]);
            write(&mut cart, 0, 0x9004, &[0x60]);
            assert!(!valid_jump_table_target(&cart, 0, 0x9002, mode));
            let out = scan_jump_table_extended(&cart, 0, 0x8000, 0x8100, mode);
            assert_eq!(out, vec![(0x009000, mode)], "opcode {invalid:#04x}");
        }

        // Des trous courts sont sautés et les cibles suivantes acceptées.
        let mut short_holes = synth_cart();
        write16(&mut short_holes, 0, 0x8100, 0x9000);
        for i in 1..=5u16 {
            write16(&mut short_holes, 0, 0x8100 + i * 2, 0xFFFF);
        }
        write16(&mut short_holes, 0, 0x8100 + 6 * 2, 0x9002);
        write(&mut short_holes, 0, 0x9000, &[0x60]);
        write(&mut short_holes, 0, 0x9002, &[0x60]);
        let out = scan_jump_table_extended(&short_holes, 0, 0x8000, 0x8100, mode);
        assert_eq!(out, vec![(0x009000, mode), (0x009002, mode)]);

        // Une suite de plus de 40 cases $FFFF arrête le scan (pas de lecture
        // de cible ultérieure arbitraire).
        let mut holes = synth_cart();
        write16(&mut holes, 0, 0x8100, 0x9000);
        for i in 1..=41u16 {
            write16(&mut holes, 0, 0x8100 + i * 2, 0xFFFF);
        }
        write16(&mut holes, 0, 0x8100 + 42 * 2, 0x9002);
        write(&mut holes, 0, 0x9000, &[0x60]);
        write(&mut holes, 0, 0x9002, &[0x60]);
        let out = scan_jump_table_extended(&holes, 0, 0x8000, 0x8100, mode);
        assert_eq!(out, vec![(0x009000, mode)]);

        // Plafond explicite de 256 entrées : la 257e reste hors borne.
        let mut big = synth_cart();
        for i in 0..260u16 {
            let target = 0x9000 + i * 2;
            write16(&mut big, 0, 0x8200 + i * 2, target);
            write(&mut big, 0, target, &[0x60]);
        }
        let out = scan_jump_table_extended(&big, 0, 0x8000, 0x8200, mode);
        assert_eq!(out.len(), EXTENDED_TABLE_MAX_ENTRIES);
        assert_eq!(
            out[EXTENDED_TABLE_MAX_ENTRIES - 1],
            (0x009000 + 255 * 2, mode)
        );
        assert!(!out.contains(&(0x009000 + 256 * 2, mode)));
    }

    #[test]
    fn extended_discovery_is_integrated_and_deterministic() {
        let mut cart = synth_cart();
        let mode = Mode {
            e: true,
            m16: false,
            x16: false,
        };
        // Point d'entrée reset $8000 : JMP ($8100,X), table de 80 cibles.
        write(&mut cart, 0, 0x8000, &[0x7C, 0x00, 0x81]);
        for i in 0..80u16 {
            let target = 0x9000 + i * 2;
            write16(&mut cart, 0, 0x8100 + i * 2, target);
            write(&mut cart, 0, target, &[0x60]);
        }
        let legacy = discover_with(&cart, false);
        let (enh_a, lead_a) = discover_with(&cart, true);
        let (enh_b, lead_b) = discover_with(&cart, true);
        assert!(!legacy.0.contains_key(&(0x009000 + 64 * 2, mode)));
        assert!(enh_a.contains_key(&(0x009000 + 64 * 2, mode)));
        assert!(lead_a.contains(&(0x009000 + 64 * 2, mode)));
        assert!(enh_a.contains_key(&(0x009000 + 79 * 2, mode)));
        let keys_a: Vec<_> = {
            let mut v: Vec<_> = enh_a.keys().copied().collect();
            v.sort();
            v
        };
        let keys_b: Vec<_> = {
            let mut v: Vec<_> = enh_b.keys().copied().collect();
            v.sort();
            v
        };
        assert_eq!(keys_a, keys_b);
        assert_eq!(lead_a, lead_b);
    }

    #[test]
    fn generate_c_is_deterministic_and_keeps_legacy_blocks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT_TMP: AtomicUsize = AtomicUsize::new(0);

        assert_eq!(CODEGEN_VERSION, 1);
        let mut cart = synth_cart();
        // JMP ($8100,X) + 70 cibles : 64 en legacy, 70 en étendu.
        write(&mut cart, 0, 0x8000, &[0x7C, 0x00, 0x81]);
        for i in 0..70u16 {
            let target = 0x9000 + i * 2;
            write16(&mut cart, 0, 0x8100 + i * 2, target);
            write(&mut cart, 0, target, &[0x60]);
        }
        let mode = Mode {
            e: true,
            m16: false,
            x16: false,
        };
        let (legacy_nodes, legacy_leaders) = discover_with(&cart, false);
        let legacy_blocks = build_blocks(&legacy_nodes, &legacy_leaders);
        assert!(!legacy_nodes.contains_key(&(0x009000 + 64 * 2, mode)));
        assert!(
            !legacy_blocks
                .iter()
                .any(|b| b.key == (0x009000 + 64 * 2, mode))
        );

        let root = std::env::temp_dir().join(format!(
            "sfcrecomp-codegen-det-{}-{}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, Ordering::Relaxed)
        ));
        let d1 = root.join("a");
        let d2 = root.join("b");
        let m1 = generate_c(&cart, &d1, "libsfc_game.so").expect("génération 1");
        let m2 = generate_c(&cart, &d2, "libsfc_game.so").expect("génération 2");
        assert!(
            m1.blocks
                .iter()
                .any(|b| b.pc24 == 0x009000 + 64 * 2 && b.mode == mode.bits()),
            "cible étendue dans le manifeste"
        );
        // Les blocs legacy gardent leur fonction et leur nombre d'instructions.
        for lb in &legacy_blocks {
            let entry = m1
                .blocks
                .iter()
                .find(|b| b.pc24 == lb.key.0 && b.mode == lb.key.1.bits())
                .expect("bloc legacy présent");
            assert_eq!(entry.function, lb.function);
            assert_eq!(entry.instructions as usize, lb.instrs.len());
        }
        // Deux générations produisent exactement les mêmes fichiers C.
        let mut f1: Vec<_> = std::fs::read_dir(&d1)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let mut f2: Vec<_> = std::fs::read_dir(&d2)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        f1.sort();
        f2.sort();
        assert_eq!(f1, f2);
        for name in f1 {
            assert_eq!(
                std::fs::read(d1.join(&name)).unwrap(),
                std::fs::read(d2.join(&name)).unwrap(),
                "fichier {name:?} déterministe"
            );
        }
        assert_eq!(
            serde_json::to_value(&m1).unwrap(),
            serde_json::to_value(&m2).unwrap()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

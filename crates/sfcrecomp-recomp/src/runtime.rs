//! Chargement de la bibliothèque générée et runtime ABI C ↔ Rust.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use libloading::Library;
use sfcrecomp_core::bus::Bus;
use sfcrecomp_core::cartridge::Cartridge;
use sfcrecomp_core::cpu::{
    Cpu, CpuBus, CpuState, FLAG_I, FLAG_M, FLAG_X, VECTOR_IRQ_EMULATION, VECTOR_IRQ_NATIVE,
    VECTOR_NMI_EMULATION, VECTOR_NMI_NATIVE,
};
use sfcrecomp_core::widescreen::WorldTileProvider;
use sfcrecomp_core::{RecompiledBackend, Snes};

use crate::codegen::{ABI_VERSION, CODEGEN_VERSION, FORMAT_VERSION, Manifest, fnv1a64};
use crate::overrides::{
    ENV_OVERRIDES_ALIAS, ENV_OVERRIDES_GLOBAL, ENV_WIDE_MARGIN, GateCondition, GateOp, WRAM_SIZE,
    feature_env_var, parse_wram_addr,
};

#[repr(C)]
struct SfcRuntimeApi {
    abi_version: u32,
    ctx: *mut c_void,
    nmi_pending: *mut u8,
    irq_pending: *mut u8,
    cpu_i_flag: *mut u8,
    read8: Option<unsafe extern "C" fn(*mut c_void, u32) -> u8>,
    write8: Option<unsafe extern "C" fn(*mut c_void, u32, u8)>,
    idle_cycle: Option<unsafe extern "C" fn(*mut c_void, u32, u8)>,
    boundary: Option<unsafe extern "C" fn(*mut c_void, *mut CpuState) -> u8>,
}

struct RuntimeBridge {
    bus: *mut Bus,
    cycles: u64,
}

unsafe extern "C" fn cb_read8(ctx: *mut c_void, addr: u32) -> u8 {
    let br = unsafe { &mut *(ctx as *mut RuntimeBridge) };
    let bus = unsafe { &mut *br.bus };
    br.cycles += 1;
    let v = CpuBus::cpu_read(bus, addr & 0x00FF_FFFF);
    CpuBus::cpu_cycle(bus, 1);
    v
}

unsafe extern "C" fn cb_write8(ctx: *mut c_void, addr: u32, value: u8) {
    let br = unsafe { &mut *(ctx as *mut RuntimeBridge) };
    let bus = unsafe { &mut *br.bus };
    br.cycles += 1;
    CpuBus::cpu_write(bus, addr & 0x00FF_FFFF, value);
    CpuBus::cpu_cycle(bus, 1);
}

unsafe extern "C" fn cb_idle(ctx: *mut c_void, addr: u32, idle_or_read: u8) {
    let br = unsafe { &mut *(ctx as *mut RuntimeBridge) };
    let bus = unsafe { &mut *br.bus };
    br.cycles += 1;
    if idle_or_read != 0 {
        let _ = CpuBus::cpu_idle_or_read(bus, addr & 0x00FF_FFFF);
    }
    CpuBus::cpu_cycle(bus, 1);
}

unsafe extern "C" fn cb_boundary(ctx: *mut c_void, state_ptr: *mut CpuState) -> u8 {
    let br = unsafe { &mut *(ctx as *mut RuntimeBridge) };
    let state = unsafe { &mut *state_ptr };
    // Normalisation de fin d'instruction (Exec::finish).
    if state.e & 1 != 0 {
        state.s = 0x0100 | (state.s & 0x00FF);
        state.p |= FLAG_M | FLAG_X;
        state.x &= 0x00FF;
        state.y &= 0x00FF;
    }
    let bus = unsafe { &mut *br.bus };
    bus.cpu_i_flag = state.p & FLAG_I != 0;
    bus.cpu_pbr = state.pbr;
    let vectors = if bus.take_need_nmi() {
        Some((VECTOR_NMI_NATIVE, VECTOR_NMI_EMULATION))
    } else if bus.prev_irq() {
        Some((VECTOR_IRQ_NATIVE, VECTOR_IRQ_EMULATION))
    } else {
        None
    };
    let Some((vn, ve)) = vectors else {
        // Fin de frame : rendre la main à la même instruction que l'interpréteur.
        return bus.recomp_exit() as u8;
    };
    let mut tmp = Cpu::new();
    tmp.state = *state;
    let cyc = tmp.interrupt(bus, vn, ve);
    *state = tmp.state;
    br.cycles = br.cycles.wrapping_add(cyc as u64);
    1
}

type TryRunFn =
    unsafe extern "C" fn(u32, u32, *mut sfcrecomp_core::cpu::CpuState, *mut SfcRuntimeApi) -> u32;
type AbiVersionFn = unsafe extern "C" fn() -> u32;
type SetFlagsFn = unsafe extern "C" fn(u32);
type SetMarginFn = unsafe extern "C" fn(u32);
type C5TileFn = unsafe extern "C" fn(u32, i32, i32, *mut u32) -> u32;
type C5ResetFn = unsafe extern "C" fn();

/// Nom de fonctionnalité du profil local qui porte la shadow C5 et sert de
/// kill-switch (`SFCRECOMP_WS_C5_SHADOW=0`) ainsi que de porte de scène.
const C5_SHADOW_FEATURE: &str = "c5_shadow";

/// Pont optionnel vers la shadow tilemap monde capturée par la bibliothèque
/// générée (C5, option B). Les symboles `sfc_c5_world_tile` et
/// `sfc_c5_reset_state` sont facultatifs : sans eux le comportement PPU
/// existant (anneau/backdrop) reste strictement inchangé.
struct RuntimeWorldTileProvider {
    /// Garde la bibliothèque chargée tant que le fournisseur vit (le PPU peut
    /// survivre au programme recompilé dans un test ou un changement de backend).
    _lib: Option<Arc<Library>>,
    query: C5TileFn,
    enabled: AtomicBool,
}

impl std::fmt::Debug for RuntimeWorldTileProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeWorldTileProvider")
            .field("enabled", &self.enabled.load(Ordering::Relaxed))
            .finish()
    }
}

impl WorldTileProvider for RuntimeWorldTileProvider {
    fn tile_word(&self, layer: usize, tile_x: i32, tile_y: i32) -> Option<u16> {
        if !self.enabled.load(Ordering::Relaxed) || layer > 3 {
            return None;
        }
        let mut word: u32 = 0;
        // Sûreté : `query` provient de la bibliothèque gardée vivante par
        // `_lib` ; le pointeur de sortie est valide pour la durée de l'appel.
        let ok = unsafe { (self.query)(layer as u32, tile_x, tile_y, &mut word as *mut u32) };
        if ok != 0 {
            Some((word & 0xFFFF) as u16)
        } else {
            None
        }
    }
}

impl RuntimeWorldTileProvider {
    #[cfg(test)]
    fn for_test(query: C5TileFn) -> Self {
        Self {
            _lib: None,
            query,
            enabled: AtomicBool::new(false),
        }
    }
}

fn env_is_off(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "off" | "no" | "disabled"
            )
        })
        .unwrap_or(false)
}

fn override_flags_from_env(features: &[String]) -> u32 {
    let global_on = !(env_is_off(ENV_OVERRIDES_GLOBAL) || env_is_off(ENV_OVERRIDES_ALIAS));
    let mut mask = if global_on { u32::MAX } else { 0u32 };
    if global_on {
        for (i, feature) in features.iter().enumerate().take(32) {
            if env_is_off(&feature_env_var(feature)) {
                mask &= !(1u32 << i);
            }
        }
    }
    mask
}

fn wide_margin_from_env() -> Result<Option<u32>, String> {
    match std::env::var(ENV_WIDE_MARGIN) {
        Ok(v) => {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                return Ok(Some(0));
            }
            let parsed = trimmed.parse::<u32>().map_err(|_| {
                format!("{ENV_WIDE_MARGIN} invalide `{trimmed}` (entier 0..=128 attendu)")
            })?;
            Ok(Some(parsed.min(crate::overrides::MAX_WIDE_MARGIN)))
        }
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err(format!("{ENV_WIDE_MARGIN} invalide (encodage non UTF-8)"))
        }
    }
}

#[derive(Debug, Clone)]
enum RuntimeCond {
    Wram8 {
        offset: usize,
        op: GateOp,
        value: u8,
    },
    Wram16 {
        offset: usize,
        op: GateOp,
        value: u16,
    },
    BgMode {
        op: GateOp,
        value: u8,
    },
}

#[derive(Debug, Clone)]
struct RuntimeGate {
    bit: u32,
    all: Vec<RuntimeCond>,
}

fn compile_gate_cond(cond: &GateCondition) -> Result<RuntimeCond, String> {
    match cond {
        GateCondition::Wram8 { addr, op, value } => {
            let offset = parse_wram_addr(addr).map_err(|e| format!("porte de scène : {e}"))?;
            if offset >= WRAM_SIZE {
                return Err(format!(
                    "porte de scène : adresse WRAM hors bornes `{addr}`"
                ));
            }
            Ok(RuntimeCond::Wram8 {
                offset,
                op: *op,
                value: *value,
            })
        }
        GateCondition::Wram16 { addr, op, value } => {
            let offset = parse_wram_addr(addr).map_err(|e| format!("porte de scène : {e}"))?;
            if offset + 1 >= WRAM_SIZE {
                return Err(format!("porte de scène : mot 16 bits hors bornes `{addr}`"));
            }
            Ok(RuntimeCond::Wram16 {
                offset,
                op: *op,
                value: *value,
            })
        }
        GateCondition::BgMode { op, value } => {
            if *value > 7 {
                return Err(format!("porte de scène : mode BG invalide {value}"));
            }
            Ok(RuntimeCond::BgMode {
                op: *op,
                value: *value,
            })
        }
    }
}

fn compile_gates(manifest: &Manifest) -> Result<Vec<RuntimeGate>, String> {
    let Some(ov) = &manifest.overrides else {
        return Ok(Vec::new());
    };
    let mut gates = Vec::with_capacity(ov.gates.len());
    for gate in &ov.gates {
        let Some(bit) = ov.features.iter().position(|f| f == &gate.feature) else {
            return Err(format!(
                "porte de scène : fonctionnalité `{}` absente du manifeste",
                gate.feature
            ));
        };
        if bit >= 32 {
            return Err("porte de scène : plus de 32 fonctionnalités".to_string());
        }
        if gate.all.is_empty() {
            return Err(format!("porte de scène `{}` sans condition", gate.feature));
        }
        let mut all = Vec::with_capacity(gate.all.len());
        for cond in &gate.all {
            all.push(compile_gate_cond(cond)?);
        }
        gates.push(RuntimeGate {
            bit: bit as u32,
            all,
        });
    }
    Ok(gates)
}

fn eval_cond(cond: &RuntimeCond, wram: &[u8], bgmode: u8) -> bool {
    match cond {
        RuntimeCond::Wram8 { offset, op, value } => wram
            .get(*offset)
            .is_some_and(|actual| op.eval(*actual, *value)),
        RuntimeCond::Wram16 { offset, op, value } => {
            match (wram.get(*offset).copied(), wram.get(*offset + 1).copied()) {
                (Some(lo), Some(hi)) => op.eval(u16::from_le_bytes([lo, hi]), *value),
                _ => false,
            }
        }
        RuntimeCond::BgMode { op, value } => op.eval(bgmode & 7, *value),
    }
}

pub struct RecompiledProgram {
    _lib: Arc<Library>,
    try_run: TryRunFn,
    manifest: Manifest,
    compiled_blocks: u64,
    compiled_insns: u64,
    misses: u64,
    stats: bool,
    miss_pcs: HashMap<u32, u64>,
    hit_modes: [u64; 8],
    miss_modes: [u64; 8],
    bank_modes: [u8; 256],
    set_margin: Option<SetMarginFn>,
    margin_fixed: bool,
    margin_current: u32,
    set_flags: Option<SetFlagsFn>,
    base_flags: u32,
    current_flags: u32,
    gates: Vec<RuntimeGate>,
    last_gate_frame: Option<u64>,
    world_tile_provider: Option<Arc<RuntimeWorldTileProvider>>,
    world_tile_feature: Option<u32>,
    world_tile_reset: Option<C5ResetFn>,
}

impl RecompiledProgram {
    pub fn load_dir(dir: &Path, cart: &Cartridge) -> Result<Self, String> {
        let manifest_path = dir.join("manifest.json");
        let json = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("lecture {}: {e}", manifest_path.display()))?;
        let manifest: Manifest = serde_json::from_str(&json)
            .map_err(|e| format!("manifeste invalide {}: {e}", manifest_path.display()))?;
        if manifest.format_version != FORMAT_VERSION || manifest.abi_version != ABI_VERSION {
            return Err(format!(
                "version de manifeste/ABI non supportée ({}/{})",
                manifest.format_version, manifest.abi_version
            ));
        }
        if manifest.codegen_version != 0 && manifest.codegen_version != CODEGEN_VERSION {
            return Err(format!(
                "codegen du projet recompilé non supporté : {} (attendu {CODEGEN_VERSION})",
                manifest.codegen_version
            ));
        }
        let expected_hash = format!("{:016x}", fnv1a64(&cart.rom));
        if manifest.rom_fnv1a64 != expected_hash || manifest.rom_len != cart.rom.len() as u64 {
            return Err(format!(
                "ROM incompatible avec le projet recompilé (attendu {} / {}, obtenu {} / {})",
                manifest.rom_fnv1a64,
                manifest.rom_len,
                expected_hash,
                cart.rom.len()
            ));
        }
        let lib_path = dir.join(&manifest.library);
        let lib = Arc::new(
            unsafe { Library::new(&lib_path) }
                .map_err(|e| format!("chargement {}: {e}", lib_path.display()))?,
        );
        let abi: AbiVersionFn = unsafe {
            *lib.get(b"sfc_abi_version\0")
                .map_err(|e| format!("symbole sfc_abi_version: {e}"))?
        };
        let version = unsafe { abi() };
        if version != ABI_VERSION {
            return Err(format!(
                "ABI de la bibliothèque générée non supportée : {version}"
            ));
        }
        let try_run: TryRunFn = unsafe {
            *lib.get(b"sfc_try_run\0")
                .map_err(|e| format!("symbole sfc_try_run: {e}"))?
        };
        let set_flags: Option<SetFlagsFn> = unsafe {
            lib.get::<SetFlagsFn>(b"sfc_set_override_flags\0")
                .ok()
                .map(|s| *s)
        };
        let set_margin: Option<SetMarginFn> = unsafe {
            lib.get::<SetMarginFn>(b"sfc_set_wide_margin\0")
                .ok()
                .map(|s| *s)
        };
        if manifest.overrides.is_some() && set_flags.is_none() {
            return Err(
                "le manifeste déclare un profil d'overrides mais la bibliothèque générée \
                 n'exporte pas sfc_set_override_flags (projet incohérent, recompilez-le)"
                    .to_string(),
            );
        }
        let features: &[String] = manifest
            .overrides
            .as_ref()
            .map(|o| o.features.as_slice())
            .unwrap_or(&[]);
        let world_tile_feature = features
            .iter()
            .position(|f| f == C5_SHADOW_FEATURE)
            .map(|i| i as u32);
        let mut world_tile_provider = None;
        let mut world_tile_reset = None;
        if world_tile_feature.is_some() {
            let query = unsafe { lib.get::<C5TileFn>(b"sfc_c5_world_tile\0").ok().map(|s| *s) };
            let reset = unsafe {
                lib.get::<C5ResetFn>(b"sfc_c5_reset_state\0")
                    .ok()
                    .map(|s| *s)
            };
            if let (Some(query), Some(reset)) = (query, reset) {
                world_tile_provider = Some(Arc::new(RuntimeWorldTileProvider {
                    _lib: Some(Arc::clone(&lib)),
                    query,
                    enabled: AtomicBool::new(false),
                }));
                world_tile_reset = Some(reset);
            }
        }
        let gates = compile_gates(&manifest)?;
        let base_flags = override_flags_from_env(features);
        let mut flags = base_flags;
        for gate in &gates {
            flags &= !(1u32 << gate.bit);
        }
        if let Some(set_flags) = set_flags {
            unsafe { set_flags(flags) };
        }
        let env_margin = wide_margin_from_env()?;
        let margin_fixed = env_margin.is_some();
        let margin = env_margin.unwrap_or(0);
        if let Some(set_margin) = set_margin {
            unsafe { set_margin(margin) };
        }
        if std::env::var_os("SFCRECOMP_RECOMP_STATS").is_some() {
            if let Some(ov) = &manifest.overrides {
                eprintln!(
                    "sfcrecomp: overrides: profil={} regles={} portes={} flags=0x{:08X} marge={}{}",
                    ov.profile_id,
                    ov.rules.len(),
                    ov.gates.len(),
                    flags,
                    margin,
                    if margin_fixed {
                        " (fixe par env)"
                    } else {
                        " (synchronisée sur frame_margin PPU)"
                    }
                );
            } else if margin != 0 {
                eprintln!("sfcrecomp: overrides: marge={margin} (aucun profil)");
            }
        }
        let mut bank_modes = [0u8; 256];
        for block in &manifest.blocks {
            bank_modes[block.bank as usize] |= 1u8 << (block.mode & 7);
        }
        Ok(Self {
            _lib: lib,
            try_run,
            manifest,
            compiled_blocks: 0,
            compiled_insns: 0,
            misses: 0,
            stats: std::env::var_os("SFCRECOMP_RECOMP_STATS").is_some(),
            miss_pcs: HashMap::new(),
            hit_modes: [0; 8],
            miss_modes: [0; 8],
            bank_modes,
            set_margin,
            margin_fixed,
            margin_current: margin,
            set_flags,
            base_flags,
            current_flags: flags,
            gates,
            last_gate_frame: None,
            world_tile_provider,
            world_tile_feature,
            world_tile_reset,
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
}

impl RecompiledBackend for RecompiledProgram {
    fn try_step(&mut self, cpu: &mut Cpu, bus: &mut Bus) -> Option<u32> {
        // Portes de scène : réévaluées une fois par frame PPU, fail-closed
        // (une porte fausse coupe sa fonctionnalité même si l'env l'autorise).
        if let Some(set_flags) = self.set_flags {
            if !self.gates.is_empty() && self.last_gate_frame != Some(bus.frames) {
                self.last_gate_frame = Some(bus.frames);
                let mut mask = self.base_flags;
                let bgmode = bus.ppu.bgmode & 7;
                let wram: &[u8] = &bus.wram[..];
                for gate in &self.gates {
                    if !gate.all.iter().all(|cond| eval_cond(cond, wram, bgmode)) {
                        mask &= !(1u32 << gate.bit);
                    }
                }
                if mask != self.current_flags {
                    unsafe { set_flags(mask) };
                    self.current_flags = mask;
                }
            }
        }
        // Pont C5 optionnel : le fournisseur monde n'est actif que si sa
        // fonctionnalité (porte + kill-switch) est ouverte ; un PPU neuf
        // (chargement d'état) est réamorcé de façon déterministe via le reset
        // C avant réinstallation du fournisseur.
        if let Some(provider) = &self.world_tile_provider {
            let bit = self.world_tile_feature.unwrap_or(u32::MAX);
            let active = bit < 32 && (self.current_flags & (1u32 << bit)) != 0;
            provider.enabled.store(active, Ordering::Relaxed);
            if !bus.ppu.has_world_tile_provider() {
                if let Some(reset) = self.world_tile_reset {
                    unsafe { reset() };
                }
                bus.ppu.set_world_tile_provider(Some(
                    Arc::clone(provider) as Arc<dyn WorldTileProvider>
                ));
            }
        }
        // Marge réelle de la trame PPU courante (0 en 4:3 strict) transmise
        // aux hooks C ; `SFCRECOMP_WS_MARGIN` fixe une valeur d'auteur.
        if !self.margin_fixed {
            let m = (bus.ppu.frame_margin() as u32).min(crate::overrides::MAX_WIDE_MARGIN);
            if m != self.margin_current {
                if let Some(set_margin) = self.set_margin {
                    unsafe { set_margin(m) };
                }
                self.margin_current = m;
            }
        }
        let pc24 = ((cpu.state.pbr as u32) << 16) | cpu.state.pc as u32;
        let m16 = cpu.state.p & FLAG_M == 0;
        let x16 = cpu.state.p & FLAG_X == 0;
        let mode = (cpu.state.e & 1) as u32 | ((m16 as u32) << 1) | ((x16 as u32) << 2);
        if self.bank_modes[cpu.state.pbr as usize] & (1u8 << (mode & 7)) == 0
            || !bus.recomp_bank_valid(cpu.state.pbr)
        {
            self.misses += 1;
            if self.stats {
                *self.miss_pcs.entry(pc24).or_insert(0) += 1;
                self.miss_modes[(mode & 7) as usize] += 1;
            }
            return None;
        }
        bus.cpu_pbr = cpu.state.pbr;
        bus.cpu_i_flag = cpu.state.p & FLAG_I != 0;
        let state_ptr = &mut cpu.state as *mut CpuState;
        let bus_ptr = bus as *mut Bus;
        let (nmi_pending, irq_pending) = bus.recomp_interrupt_pointers();
        let cpu_i_flag = unsafe { std::ptr::addr_of_mut!((*bus_ptr).cpu_i_flag) as *mut u8 };
        let mut bridge = RuntimeBridge {
            bus: bus_ptr,
            cycles: 0,
        };
        let mut api = SfcRuntimeApi {
            abi_version: 3,
            ctx: &mut bridge as *mut RuntimeBridge as *mut c_void,
            nmi_pending,
            irq_pending,
            cpu_i_flag,
            read8: Some(cb_read8),
            write8: Some(cb_write8),
            idle_cycle: Some(cb_idle),
            boundary: Some(cb_boundary),
        };
        let ran = unsafe { (self.try_run)(pc24, mode, state_ptr, &mut api as *mut SfcRuntimeApi) };
        if ran == 0 {
            self.misses += 1;
            if self.stats {
                *self.miss_pcs.entry(pc24).or_insert(0) += 1;
                self.miss_modes[(mode & 7) as usize] += 1;
            }
            None
        } else {
            self.compiled_blocks += 1;
            self.compiled_insns += ran as u64;
            if self.stats {
                self.hit_modes[(mode & 7) as usize] += 1;
            }
            cpu.cycles = cpu.cycles.wrapping_add(bridge.cycles);
            Some(bridge.cycles as u32)
        }
    }
}

impl Drop for RecompiledProgram {
    fn drop(&mut self) {
        if self.stats {
            eprintln!(
                "sfcrecomp: stats recompilé: blocs={} instructions_compilées={} replis={}",
                self.compiled_blocks, self.compiled_insns, self.misses
            );
            eprintln!(
                "  hits modes={:?} misses modes={:?}",
                self.hit_modes, self.miss_modes
            );
            let mut bank_totals: HashMap<u32, u64> = HashMap::new();
            for (pc, c) in &self.miss_pcs {
                *bank_totals.entry(pc >> 16).or_insert(0) += *c;
            }
            let mut bt: Vec<_> = bank_totals.into_iter().collect();
            bt.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
            eprintln!("  misses par banque (top10)={:?}", &bt[..bt.len().min(10)]);
            let mut v: Vec<_> = self.miss_pcs.iter().collect();
            v.sort_by_key(|(_, c)| std::cmp::Reverse(**c));
            let has_pc = |pc: u32| self.manifest.blocks.iter().any(|b| b.pc24 == pc);
            for (pc, count) in v.into_iter().take(50) {
                eprintln!(
                    "  miss {:06x} count={} bloc_autre_mode={}",
                    pc,
                    count,
                    has_pc(*pc)
                );
            }
        }
    }
}

/// Attache un projet recompilé à une machine `Snes`.
pub fn attach_recompiled(snes: &mut Snes, dir: &Path) -> Result<(), String> {
    let cart = snes.bus.cart.clone();
    let program = RecompiledProgram::load_dir(dir, &cart)?;
    snes.recompiled = Some(Box::new(program));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn eval_cond_ops_and_endianness() {
        let mut wram = vec![0u8; WRAM_SIZE];
        wram[0x10] = 5;
        wram[0x2040] = 0x34;
        wram[0x2041] = 0x12;
        let w8 = RuntimeCond::Wram8 {
            offset: 0x10,
            op: GateOp::Eq,
            value: 5,
        };
        assert!(eval_cond(&w8, &wram, 0));
        let w8_ge = RuntimeCond::Wram8 {
            offset: 0x10,
            op: GateOp::Ge,
            value: 6,
        };
        assert!(!eval_cond(&w8_ge, &wram, 0));
        let w16 = RuntimeCond::Wram16 {
            offset: 0x2040,
            op: GateOp::Eq,
            value: 0x1234,
        };
        assert!(eval_cond(&w16, &wram, 0));
        let w16_ne = RuntimeCond::Wram16 {
            offset: 0x2040,
            op: GateOp::Ne,
            value: 0x1234,
        };
        assert!(!eval_cond(&w16_ne, &wram, 0));
        let bg = RuntimeCond::BgMode {
            op: GateOp::Eq,
            value: 7,
        };
        assert!(eval_cond(&bg, &wram, 0xFF)); // bgmode & 7 == 7
        assert!(!eval_cond(&bg, &wram, 1));
        // Hors bornes → faux (fail-closed).
        let oob = RuntimeCond::Wram16 {
            offset: WRAM_SIZE - 1,
            op: GateOp::Eq,
            value: 0,
        };
        assert!(!eval_cond(&oob, &wram, 0));
        // Adresses WRAM 24 bits / offsets.
        assert_eq!(parse_wram_addr("7E0010").unwrap(), 0x10);
        assert_eq!(parse_wram_addr("$7E:0010").unwrap(), 0x10);
        assert_eq!(parse_wram_addr("7F0000").unwrap(), 0x10000);
        assert_eq!(parse_wram_addr("0010").unwrap(), 0x10);
        assert!(parse_wram_addr("7D0000").is_err());
        assert!(parse_wram_addr("7E10000").is_err());
    }

    static C5_QUERY_CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn fake_c5_query(layer: u32, tx: i32, ty: i32, out_word: *mut u32) -> u32 {
        C5_QUERY_CALLS.fetch_add(1, Ordering::Relaxed);
        if layer == 0 && tx == 63 && ty == 31 {
            unsafe { *out_word = 0x4321 };
            1
        } else {
            0
        }
    }

    #[test]
    fn c5_runtime_provider_respects_enable_layer_and_coords() {
        let provider = RuntimeWorldTileProvider::for_test(fake_c5_query);
        assert_eq!(provider.tile_word(0, 63, 31), None);
        assert_eq!(
            C5_QUERY_CALLS.load(Ordering::Relaxed),
            0,
            "désactivé = 0 appel C"
        );
        provider.enabled.store(true, Ordering::Relaxed);
        assert_eq!(provider.tile_word(0, 63, 31), Some(0x4321));
        assert_eq!(C5_QUERY_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(provider.tile_word(0, 64, 31), None);
        assert_eq!(provider.tile_word(4, 63, 31), None);
        assert_eq!(
            C5_QUERY_CALLS.load(Ordering::Relaxed),
            2,
            "couche > 3 filtrée"
        );
        provider.enabled.store(false, Ordering::Relaxed);
        assert_eq!(provider.tile_word(0, 63, 31), None);
        assert_eq!(
            C5_QUERY_CALLS.load(Ordering::Relaxed),
            2,
            "extinction immédiate"
        );
    }
}

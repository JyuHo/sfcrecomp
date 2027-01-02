//! Bus mémoire et sous-système matériel de la SNES.
//!
//! Jalon M2 : WRAM 128 Ko + miroirs, ROM LoROM/HiROM, SRAM, open bus,
//! registres I/O, PPU complet (`ppu::Ppu`), DMA/HDMA, timers/IRQ H/V, NMI et
//! VBlank réels, lecture auto des joypads, timing master-clock avec vitesses
//! d'accès CPU variables (6/8/12 clocks) et pause DRAM refresh.

use std::ops::Range;

use crate::Region;
use crate::apu::Apu;
use crate::cartridge::{Cartridge, Coprocessor, Dsp1Port, mirror_offset};
use crate::cheats::CheatSet;
use crate::cpu::CpuBus;
use crate::dsp1::Dsp1;
use crate::necdsp::NecDsp;
use crate::ppu::Ppu;
use crate::sa1::Sa1;
use crate::state::{
    StateReader, StateWriter, coprocessor_from_u8, coprocessor_to_u8, fnv1a64, mapping_from_u8,
    mapping_to_u8, region_from_u8, region_to_u8,
};

const WRAM_SIZE: usize = 0x20000;

#[derive(Debug, Clone, Copy, Default)]
struct HdmaChannel {
    do_transfer: bool,
    finished: bool,
    /// Octet compteur/répétition ($43xA) : bit7 = repeat, bits 6..0 = compteur.
    line_counter_and_repeat: u8,
    table_addr: u16,
    table_bank: u8,
    transfer_size: u16,
    indirect: bool,
    indirect_bank: u8,
}

fn geometry(region: Region, overscan: bool) -> (u16, u16, u16) {
    // Retourne (lignes visibles, début VBlank, lignes totales).
    // Comme Mesen : 224 lignes actives par défaut (centrées dans une sortie
    // 239 lignes avec 7+8 lignes noires), 239 lignes actives si SETINI.2
    // (overscan) est activé ; le nombre total de lignes dépend de la région.
    let total = match region {
        Region::Ntsc => 262,
        Region::Pal => 312,
    };
    if overscan {
        (239, 240, total)
    } else {
        (224, 225, total)
    }
}

fn pattern_len(pattern: u8) -> usize {
    match pattern & 7 {
        0 => 1,
        1 | 2 | 6 => 2,
        _ => 4,
    }
}

fn pattern_offset(pattern: u8, index: usize) -> u8 {
    match pattern & 7 {
        0 => 0,
        1 => index as u8,
        2 | 6 => 0,
        3 | 7 => match index {
            0 | 1 => 0,
            _ => 1,
        },
        4 => index as u8,
        5 => (index & 1) as u8,
        _ => 0,
    }
}

/// Convertit le masque interne (bits 0..11 = B,Y,Select,Start,Up,Down,Left,
/// Right,A,X,L,R) en mot 16 bits des registres auto $4218/$4219, où le
/// premier bit transféré (B) occupe le bit 15.
pub fn auto_joy_word(mask: u16) -> u16 {
    let mut word = 0u16;
    for bit in 0..12u16 {
        if mask & (1 << bit) != 0 {
            word |= 1 << (15 - bit);
        }
    }
    word
}

/// Type de périphérique branché sur un port manette SNES.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputDevice {
    #[default]
    Standard,
    Mouse,
    Multitap,
    SuperScope,
    None,
}

#[derive(Debug, Clone, Copy, Default)]
struct MouseState {
    left: bool,
    right: bool,
    dx: i16,
    dy: i16,
    sensitivity: u8,
    up_flag: u8,
    left_flag: u8,
    buffer: u32,
    strobe: bool,
}

/// Entrée SuperScope : coordonnées écran et boutons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SuperScopeInput {
    pub x: i16,
    pub y: i16,
    pub fire: bool,
    pub cursor: bool,
    pub turbo: bool,
    pub pause: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct SuperScopeState {
    fire: bool,
    cursor: bool,
    turbo: bool,
    pause: bool,
    x: i16,
    y: i16,
    turbo_on: bool,
    prev_fire: bool,
    prev_turbo: bool,
    prev_pause: bool,
    buffer: u16,
    strobe: bool,
}

fn input_device_to_u8(device: InputDevice) -> u8 {
    match device {
        InputDevice::Standard => 0,
        InputDevice::Mouse => 1,
        InputDevice::Multitap => 2,
        InputDevice::SuperScope => 3,
        InputDevice::None => 4,
    }
}

fn input_device_from_u8(v: u8) -> Result<InputDevice, String> {
    match v {
        0 => Ok(InputDevice::Standard),
        1 => Ok(InputDevice::Mouse),
        2 => Ok(InputDevice::Multitap),
        3 => Ok(InputDevice::SuperScope),
        4 => Ok(InputDevice::None),
        other => Err(format!(
            "état invalide : périphérique d'entrée inconnu ({other})"
        )),
    }
}

fn write_hdma_channel(w: &mut StateWriter, c: &HdmaChannel) {
    w.bool(c.do_transfer);
    w.bool(c.finished);
    w.u8(c.line_counter_and_repeat);
    w.u16(c.table_addr);
    w.u8(c.table_bank);
    w.u16(c.transfer_size);
    w.bool(c.indirect);
    w.u8(c.indirect_bank);
}

fn read_hdma_channel(r: &mut StateReader) -> Result<HdmaChannel, String> {
    Ok(HdmaChannel {
        do_transfer: r.bool()?,
        finished: r.bool()?,
        line_counter_and_repeat: r.u8()?,
        table_addr: r.u16()?,
        table_bank: r.u8()?,
        transfer_size: r.u16()?,
        indirect: r.bool()?,
        indirect_bank: r.u8()?,
    })
}

fn write_mouse_state(w: &mut StateWriter, m: &MouseState) {
    w.bool(m.left);
    w.bool(m.right);
    w.i16(m.dx);
    w.i16(m.dy);
    w.u8(m.sensitivity);
    w.u8(m.up_flag);
    w.u8(m.left_flag);
    w.u32(m.buffer);
    w.bool(m.strobe);
}

fn read_mouse_state(r: &mut StateReader) -> Result<MouseState, String> {
    Ok(MouseState {
        left: r.bool()?,
        right: r.bool()?,
        dx: r.i16()?,
        dy: r.i16()?,
        sensitivity: r.u8()?,
        up_flag: r.u8()?,
        left_flag: r.u8()?,
        buffer: r.u32()?,
        strobe: r.bool()?,
    })
}

fn write_scope_state(w: &mut StateWriter, s: &SuperScopeState) {
    w.bool(s.fire);
    w.bool(s.cursor);
    w.bool(s.turbo);
    w.bool(s.pause);
    w.i16(s.x);
    w.i16(s.y);
    w.bool(s.turbo_on);
    w.bool(s.prev_fire);
    w.bool(s.prev_turbo);
    w.bool(s.prev_pause);
    w.u16(s.buffer);
    w.bool(s.strobe);
}

fn read_scope_state(r: &mut StateReader) -> Result<SuperScopeState, String> {
    Ok(SuperScopeState {
        fire: r.bool()?,
        cursor: r.bool()?,
        turbo: r.bool()?,
        pause: r.bool()?,
        x: r.i16()?,
        y: r.i16()?,
        turbo_on: r.bool()?,
        prev_fire: r.bool()?,
        prev_turbo: r.bool()?,
        prev_pause: r.bool()?,
        buffer: r.u16()?,
        strobe: r.bool()?,
    })
}

/// État décodé du bus (hors cartouche immuable) prêt à être appliqué de
/// façon transactionnelle à un `Bus` existant.
pub(crate) struct BusState {
    ppu: Ppu,
    apu: Apu,
    dsp1: Option<Dsp1>,
    necdsp: Option<NecDsp>,
    sa1: Option<Sa1>,
    wram: Box<[u8; WRAM_SIZE]>,
    sram: Vec<u8>,
    sram_dirty: bool,
    open_bus: u8,
    dma_regs: [u8; 0x80],
    dma_active: u8,
    hdma_enable: u8,
    memsel: bool,
    wrio: u8,
    joypad_strobe: u8,
    wmadd: u32,
    mul_a: u8,
    mul_b: u8,
    div_dividend: u16,
    div_divisor: u8,
    rddiv: u16,
    rdmpy: u16,
    htime: u16,
    vtime: u16,
    joypad1: u16,
    joypad2: u16,
    joypad_enable: bool,
    controller_data: [u16; 4],
    auto_read_strobe: bool,
    auto_read_clock_start: u64,
    auto_read_next_clock: u64,
    auto_read_active: bool,
    auto_read_disabled: bool,
    auto_read_port1_value: u8,
    auto_read_port2_value: u8,
    joy_shift: [u16; 2],
    joy_strobe: [bool; 2],
    input_devices: [InputDevice; 2],
    multitap_masks: [[u16; 4]; 2],
    multitap_shift: [[u16; 4]; 2],
    multitap_strobe: [bool; 2],
    mouse_state: [MouseState; 2],
    scope_state: [SuperScopeState; 2],
    nmi_enable: bool,
    nmi_flag: bool,
    need_nmi: bool,
    nmi_flag_counter: u8,
    irq_flag: bool,
    irq_source: bool,
    irq_h_enable: bool,
    irq_v_enable: bool,
    irq_enabled: bool,
    hcounter: u16,
    vcounter: u16,
    need_irq: u8,
    irq_level: bool,
    prev_irq: bool,
    irq_lock: bool,
    wai_over: bool,
    region: Region,
    master_cycles: u64,
    frames: u64,
    v_line: u16,
    h_dot: u16,
    dot_phase: u8,
    refresh_done: bool,
    refresh_position: u16,
    odd_frame: bool,
    vblank: bool,
    total_lines: u16,
    frame_visible_lines: u16,
    frame_vblank_start: u16,
    cycle_cost: u32,
    access_advanced: bool,
    cpu_speed: u8,
    cpu_i_flag: bool,
    hdma_init_due: bool,
    hdma_init_position: u16,
    hdma: [HdmaChannel; 8],
    hdma_pending: bool,
    hdma_init_pending: bool,
    dma_pending: bool,
    dma_start_delay: bool,
    dma_clock_counter: u32,
    cpu_pbr: u8,
    record_hashes: bool,
    frame_hashes: Vec<u64>,
}

/// Bus mémoire, PPU et contrôleurs matériels de la SNES.
pub struct Bus {
    pub cart: Cartridge,
    pub ppu: Ppu,
    /// DSP-1 HLE, utilisé seulement si aucun firmware n'est attaché.
    pub dsp1: Option<Dsp1>,
    /// µPD77C25 exécutant le firmware fourni par l'utilisateur.
    pub necdsp: Option<NecDsp>,
    /// SA-1 (cartouches à second 65816).
    pub sa1: Option<Sa1>,
    /// Ligne IRQ pilotée par le SA-1, recalculée après chaque exécution.
    sa1_irq: bool,
    pub wram: Box<[u8; WRAM_SIZE]>,
    pub sram: Vec<u8>,
    pub sram_dirty: bool,
    pub open_bus: u8,
    /// Codes de triche actifs (Game Genie : substitution en lecture ;
    /// Pro Action Replay : écritures au début de chaque trame). Non
    /// sérialisés dans les save states et conservés au reset/chargement.
    pub cheats: CheatSet,

    // I/O divers.
    pub apu: Apu,
    pub dma_regs: [u8; 0x80],
    pub dma_active: u8,
    pub hdma_enable: u8,
    pub memsel: bool,
    pub wrio: u8,
    pub joypad_strobe: u8,
    pub wmadd: u32,
    pub mul_a: u8,
    pub mul_b: u8,
    pub div_dividend: u16,
    pub div_divisor: u8,
    pub rddiv: u16,
    pub rdmpy: u16,
    pub htime: u16,
    pub vtime: u16,

    // Entrées (état brut des manettes, format interne : B,Y,Select,Start,
    // Up,Down,Left,Right,A,X,L,R).
    pub joypad1: u16,
    pub joypad2: u16,
    pub joypad_enable: bool,
    // Auto-joypad et contrôleurs standard (modèle Mesen).
    controller_data: [u16; 4],
    auto_read_strobe: bool,
    auto_read_clock_start: u64,
    auto_read_next_clock: u64,
    auto_read_active: bool,
    auto_read_disabled: bool,
    auto_read_port1_value: u8,
    auto_read_port2_value: u8,
    joy_shift: [u16; 2],
    joy_strobe: [bool; 2],
    pub input_devices: [InputDevice; 2],
    multitap_masks: [[u16; 4]; 2],
    multitap_shift: [[u16; 4]; 2],
    multitap_strobe: [bool; 2],
    mouse_state: [MouseState; 2],
    scope_state: [SuperScopeState; 2],

    // Interruptions (modèle Mesen : source IRQ CPU, compteur NMI, échantillon
    // PrevIrqSource/NmiFlagCounter au début de chaque cycle CPU).
    pub nmi_enable: bool,
    pub nmi_flag: bool,
    need_nmi: bool,
    nmi_flag_counter: u8,
    pub irq_flag: bool,
    irq_source: bool,
    irq_h_enable: bool,
    irq_v_enable: bool,
    irq_enabled: bool,
    hcounter: u16,
    vcounter: u16,
    need_irq: u8,
    irq_level: bool,
    prev_irq: bool,
    irq_lock: bool,
    pub wai_over: bool,

    // Timing vidéo / master clock.
    pub region: Region,
    pub master_cycles: u64,
    pub frames: u64,
    /// Le bloc recompilé courant doit rendre la main à la prochaine
    /// instruction : fin de frame, ou banque ROM du SA-1 remplacée.
    recomp_exit: bool,
    /// Drapeau lu par le code recompilé à chaque frontière d'instruction :
    /// `need_nmi || recomp_exit` (non sérialisé, dérivé).
    recomp_attention: bool,
    pub v_line: u16,
    pub h_dot: u16,
    /// Prochain dot de la ligne à faire exécuter au PPU (voir `sync_ppu`).
    ppu_dot: u16,
    /// Horloge master avant laquelle l'APU n'a rien à exécuter (voir `run_apu`).
    apu_wake: u64,
    dot_phase: u8,
    refresh_done: bool,
    refresh_position: u16,
    odd_frame: bool,
    pub vblank: bool,
    total_lines: u16,
    frame_visible_lines: u16,
    frame_vblank_start: u16,

    // CPU access timing.
    cycle_cost: u32,
    access_advanced: bool,
    cpu_speed: u8,
    pub cpu_i_flag: bool,

    // Événements de scanline (modèle SnesMemoryManager::ProcessEvent).
    hdma_init_due: bool,
    hdma_init_position: u16,

    // DMA/HDMA (modèle SnesDmaController).
    hdma: [HdmaChannel; 8],
    hdma_pending: bool,
    hdma_init_pending: bool,
    dma_pending: bool,
    dma_start_delay: bool,
    dma_clock_counter: u32,
    /// Banque programme courante du CPU.
    pub cpu_pbr: u8,

    // Enregistrement optionnel des hashes de frames (harnais de comparaison).
    pub record_hashes: bool,
    pub frame_hashes: Vec<u64>,
}

impl Bus {
    /// Sérialise l'état du bus pour un save state (M5-D) : identité de
    /// cartouche (empreinte FNV-1a 64 + métadonnées, la ROM n'est pas
    /// dupliquée), SRAM, WRAM, DMA/HDMA, entrées/contrôleurs, timers/IRQ,
    /// horloge/trame, puis PPU et APU complets.
    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        // Identité de cartouche : la ROM est immuable, on ne l'embarque pas.
        w.u64(fnv1a64(&self.cart.rom));
        w.u64(self.cart.rom.len() as u64);
        w.u8(mapping_to_u8(self.cart.mapping));
        w.u32(self.cart.header_offset as u32);
        w.u16(self.cart.checksum);
        w.u8(self.cart.version);
        w.u8(region_to_u8(self.cart.region));
        w.u8(coprocessor_to_u8(self.cart.coprocessor));
        // Moteur du coprocesseur (v4) : 0 absent, 1 HLE, 2 µPD77C25, 3 SA-1 (v6).
        if self.cart.coprocessor != Coprocessor::None {
            if let Some(dsp) = &self.necdsp {
                w.u8(2);
                dsp.write_state(w);
            } else if let Some(dsp1) = &self.dsp1 {
                w.u8(1);
                dsp1.write_state(w);
            } else if let Some(sa1) = &self.sa1 {
                w.u8(3);
                sa1.write_state(w);
            } else {
                w.u8(0);
            }
        }

        w.bytes_prefixed(&self.sram);
        // L'état enregistré est celui d'un PPU à jour.
        if self.ppu_dot < self.h_dot {
            let mut ppu = self.ppu.clone();
            Self::render_dots(
                &mut ppu,
                self.v_line,
                self.frame_vblank_start,
                self.frame_visible_lines,
                self.ppu_dot..self.h_dot,
            );
            ppu.write_state(w);
        } else {
            self.ppu.write_state(w);
        }
        self.apu.write_state(w);

        w.bytes(&self.wram[..]);
        w.bool(self.sram_dirty);
        w.u8(self.open_bus);
        w.bytes(&self.dma_regs);
        w.u8(self.dma_active);
        w.u8(self.hdma_enable);
        w.bool(self.memsel);
        w.u8(self.wrio);
        w.u8(self.joypad_strobe);
        w.u32(self.wmadd);
        w.u8(self.mul_a);
        w.u8(self.mul_b);
        w.u16(self.div_dividend);
        w.u8(self.div_divisor);
        w.u16(self.rddiv);
        w.u16(self.rdmpy);
        w.u16(self.htime);
        w.u16(self.vtime);
        w.u16(self.joypad1);
        w.u16(self.joypad2);
        w.bool(self.joypad_enable);
        w.u16_slice(&self.controller_data);
        w.bool(self.auto_read_strobe);
        w.u64(self.auto_read_clock_start);
        w.u64(self.auto_read_next_clock);
        w.bool(self.auto_read_active);
        w.bool(self.auto_read_disabled);
        w.u8(self.auto_read_port1_value);
        w.u8(self.auto_read_port2_value);
        w.u16_slice(&self.joy_shift);
        for &v in &self.joy_strobe {
            w.bool(v);
        }
        for &d in &self.input_devices {
            w.u8(input_device_to_u8(d));
        }
        for tap in &self.multitap_masks {
            w.u16_slice(tap);
        }
        for tap in &self.multitap_shift {
            w.u16_slice(tap);
        }
        for &v in &self.multitap_strobe {
            w.bool(v);
        }
        for m in &self.mouse_state {
            write_mouse_state(w, m);
        }
        for s in &self.scope_state {
            write_scope_state(w, s);
        }
        w.bool(self.nmi_enable);
        w.bool(self.nmi_flag);
        w.bool(self.need_nmi);
        w.u8(self.nmi_flag_counter);
        w.bool(self.irq_flag);
        w.bool(self.irq_source);
        w.bool(self.irq_h_enable);
        w.bool(self.irq_v_enable);
        w.bool(self.irq_enabled);
        w.u16(self.hcounter);
        w.u16(self.vcounter);
        w.u8(self.need_irq);
        w.bool(self.irq_level);
        w.bool(self.prev_irq);
        w.bool(self.irq_lock);
        w.bool(self.wai_over);
        w.u8(region_to_u8(self.region));
        w.u64(self.master_cycles);
        w.u64(self.frames);
        w.u16(self.v_line);
        w.u16(self.h_dot);
        w.u8(self.dot_phase);
        w.bool(self.refresh_done);
        w.u16(self.refresh_position);
        w.bool(self.odd_frame);
        w.bool(self.vblank);
        w.u16(self.total_lines);
        w.u16(self.frame_visible_lines);
        w.u16(self.frame_vblank_start);
        w.u32(self.cycle_cost);
        w.bool(self.access_advanced);
        w.u8(self.cpu_speed);
        w.bool(self.cpu_i_flag);
        w.bool(self.hdma_init_due);
        w.u16(self.hdma_init_position);
        for channel in &self.hdma {
            write_hdma_channel(w, channel);
        }
        w.bool(self.hdma_pending);
        w.bool(self.hdma_init_pending);
        w.bool(self.dma_pending);
        w.bool(self.dma_start_delay);
        w.u32(self.dma_clock_counter);
        w.u8(self.cpu_pbr);
        w.bool(self.record_hashes);
        w.u32(self.frame_hashes.len() as u32);
        w.u64_slice(&self.frame_hashes);
    }

    /// Décode et valide un état de bus depuis un save state. La cartouche
    /// fournie doit correspondre (empreinte, taille, mapping, métadonnées) et
    /// la SRAM restaurée doit avoir la taille attendue.
    pub(crate) fn read_state(
        r: &mut StateReader,
        cart: &Cartridge,
        region: Region,
    ) -> Result<BusState, String> {
        let rom_fnv = r.u64()?;
        let rom_len = r.u64()?;
        let mapping = mapping_from_u8(r.u8()?)?;
        let header_offset = r.u32()? as usize;
        let checksum = r.u16()?;
        let version = r.u8()?;
        let cart_region = region_from_u8(r.u8()?)?;
        let actual_fnv = fnv1a64(&cart.rom);
        if rom_fnv != actual_fnv
            || rom_len != cart.rom.len() as u64
            || mapping != cart.mapping
            || header_offset != cart.header_offset
            || checksum != cart.checksum
            || version != cart.version
            || cart_region != cart.region
        {
            return Err(
                "état incompatible avec la cartouche chargée (ROM, taille, mapping ou métadonnées différentes)"
                    .to_string(),
            );
        }
        let coprocessor = coprocessor_from_u8(r.u8()?)?;
        if coprocessor != cart.coprocessor {
            return Err(format!(
                "état incompatible : coprocesseur {coprocessor:?} != {:?}",
                cart.coprocessor
            ));
        }
        let (mut dsp1, mut necdsp, mut sa1) = (None, None, None);
        if coprocessor != Coprocessor::None {
            let engine = r.u8()?;
            let expected = match &cart.firmware {
                _ if coprocessor == Coprocessor::Sa1 => 3,
                Some(_) => 2,
                None if coprocessor == Coprocessor::Dsp1 => 1,
                None => 0,
            };
            if engine != expected {
                return Err(format!(
                    "état incompatible : {coprocessor} enregistré {} firmware, machine {} firmware",
                    if engine == 2 { "avec" } else { "sans" },
                    if expected == 2 { "avec" } else { "sans" }
                ));
            }
            match &cart.firmware {
                _ if engine == 3 => sa1 = Some(Sa1::read_state(r, region)?),
                Some(firmware) => necdsp = Some(NecDsp::read_state(r, firmware.clone())?),
                None if engine == 1 => dsp1 = Some(Dsp1::read_state(r)?),
                None => {}
            }
        }
        let sram = r.vec_u8()?;
        if sram.len() != cart.sram_size() {
            return Err(format!(
                "état incompatible : SRAM de {} octets, cartouche {} octets",
                sram.len(),
                cart.sram_size()
            ));
        }
        let ppu = Ppu::read_state(r, region)?;
        let apu = Apu::read_state(r)?;

        let mut wram = Box::new([0u8; WRAM_SIZE]);
        r.fill_u8(&mut wram[..])?;
        let sram_dirty = r.bool()?;
        let open_bus = r.u8()?;
        let mut dma_regs = [0u8; 0x80];
        r.fill_u8(&mut dma_regs)?;
        let dma_active = r.u8()?;
        let hdma_enable = r.u8()?;
        let memsel = r.bool()?;
        let wrio = r.u8()?;
        let joypad_strobe = r.u8()?;
        let wmadd = r.u32()?;
        let mul_a = r.u8()?;
        let mul_b = r.u8()?;
        let div_dividend = r.u16()?;
        let div_divisor = r.u8()?;
        let rddiv = r.u16()?;
        let rdmpy = r.u16()?;
        let htime = r.u16()?;
        let vtime = r.u16()?;
        let joypad1 = r.u16()?;
        let joypad2 = r.u16()?;
        let joypad_enable = r.bool()?;
        let mut controller_data = [0u16; 4];
        r.fill_u16(&mut controller_data)?;
        let auto_read_strobe = r.bool()?;
        let auto_read_clock_start = r.u64()?;
        let auto_read_next_clock = r.u64()?;
        let auto_read_active = r.bool()?;
        let auto_read_disabled = r.bool()?;
        let auto_read_port1_value = r.u8()?;
        let auto_read_port2_value = r.u8()?;
        let mut joy_shift = [0u16; 2];
        r.fill_u16(&mut joy_shift)?;
        let mut joy_strobe = [false; 2];
        r.fill_bool(&mut joy_strobe)?;
        let input_devices = [
            input_device_from_u8(r.u8()?)?,
            input_device_from_u8(r.u8()?)?,
        ];
        let mut multitap_masks = [[0u16; 4]; 2];
        for tap in &mut multitap_masks {
            r.fill_u16(tap)?;
        }
        let mut multitap_shift = [[0u16; 4]; 2];
        for tap in &mut multitap_shift {
            r.fill_u16(tap)?;
        }
        let mut multitap_strobe = [false; 2];
        r.fill_bool(&mut multitap_strobe)?;
        let mouse_state = [read_mouse_state(r)?, read_mouse_state(r)?];
        let scope_state = [read_scope_state(r)?, read_scope_state(r)?];
        let nmi_enable = r.bool()?;
        let nmi_flag = r.bool()?;
        let need_nmi = r.bool()?;
        let nmi_flag_counter = r.u8()?;
        let irq_flag = r.bool()?;
        let irq_source = r.bool()?;
        let irq_h_enable = r.bool()?;
        let irq_v_enable = r.bool()?;
        let irq_enabled = r.bool()?;
        let hcounter = r.u16()?;
        let vcounter = r.u16()?;
        let need_irq = r.u8()?;
        let irq_level = r.bool()?;
        let prev_irq = r.bool()?;
        let irq_lock = r.bool()?;
        let wai_over = r.bool()?;
        let bus_region = region_from_u8(r.u8()?)?;
        if bus_region != region {
            return Err(format!(
                "état incompatible : région bus {bus_region:?} != {region:?}"
            ));
        }
        let master_cycles = r.u64()?;
        let frames = r.u64()?;
        let v_line = r.u16()?;
        let h_dot = r.u16()?;
        let dot_phase = r.u8()?;
        let refresh_done = r.bool()?;
        let refresh_position = r.u16()?;
        let odd_frame = r.bool()?;
        let vblank = r.bool()?;
        let total_lines = r.u16()?;
        let frame_visible_lines = r.u16()?;
        let frame_vblank_start = r.u16()?;
        if total_lines == 0
            || total_lines > 400
            || frame_visible_lines > 239
            || frame_vblank_start > total_lines
        {
            return Err(format!(
                "état invalide : géométrie de trame ({total_lines} lignes, {frame_visible_lines} visibles, vblank {frame_vblank_start})"
            ));
        }
        let cycle_cost = r.u32()?;
        let access_advanced = r.bool()?;
        let cpu_speed = r.u8()?;
        let cpu_i_flag = r.bool()?;
        let hdma_init_due = r.bool()?;
        let hdma_init_position = r.u16()?;
        let mut hdma = [HdmaChannel::default(); 8];
        for channel in &mut hdma {
            *channel = read_hdma_channel(r)?;
        }
        let hdma_pending = r.bool()?;
        let hdma_init_pending = r.bool()?;
        let dma_pending = r.bool()?;
        let dma_start_delay = r.bool()?;
        let dma_clock_counter = r.u32()?;
        let cpu_pbr = r.u8()?;
        let record_hashes = r.bool()?;
        let frame_hashes = r.vec_u64()?;
        Ok(BusState {
            ppu,
            apu,
            dsp1,
            necdsp,
            sa1,
            wram,
            sram,
            sram_dirty,
            open_bus,
            dma_regs,
            dma_active,
            hdma_enable,
            memsel,
            wrio,
            joypad_strobe,
            wmadd,
            mul_a,
            mul_b,
            div_dividend,
            div_divisor,
            rddiv,
            rdmpy,
            htime,
            vtime,
            joypad1,
            joypad2,
            joypad_enable,
            controller_data,
            auto_read_strobe,
            auto_read_clock_start,
            auto_read_next_clock,
            auto_read_active,
            auto_read_disabled,
            auto_read_port1_value,
            auto_read_port2_value,
            joy_shift,
            joy_strobe,
            input_devices,
            multitap_masks,
            multitap_shift,
            multitap_strobe,
            mouse_state,
            scope_state,
            nmi_enable,
            nmi_flag,
            need_nmi,
            nmi_flag_counter,
            irq_flag,
            irq_source,
            irq_h_enable,
            irq_v_enable,
            irq_enabled,
            hcounter,
            vcounter,
            need_irq,
            irq_level,
            prev_irq,
            irq_lock,
            wai_over,
            region: bus_region,
            master_cycles,
            frames,
            v_line,
            h_dot,
            dot_phase,
            refresh_done,
            refresh_position,
            odd_frame,
            vblank,
            total_lines,
            frame_visible_lines,
            frame_vblank_start,
            cycle_cost,
            access_advanced,
            cpu_speed,
            cpu_i_flag,
            hdma_init_due,
            hdma_init_position,
            hdma,
            hdma_pending,
            hdma_init_pending,
            dma_pending,
            dma_start_delay,
            dma_clock_counter,
            cpu_pbr,
            record_hashes,
            frame_hashes,
        })
    }

    /// Applique un état de bus décodé (commit après validation complète) ;
    /// la cartouche (`cart`) n'est jamais remplacée.
    pub(crate) fn apply_state(&mut self, st: BusState) {
        self.ppu = st.ppu;
        self.apu = st.apu;
        self.dsp1 = st.dsp1;
        self.necdsp = st.necdsp;
        self.sa1_irq = st.sa1.as_ref().is_some_and(Sa1::snes_irq);
        self.sa1 = st.sa1;
        self.wram = st.wram;
        self.sram = st.sram;
        self.sram_dirty = st.sram_dirty;
        self.open_bus = st.open_bus;
        self.dma_regs = st.dma_regs;
        self.dma_active = st.dma_active;
        self.hdma_enable = st.hdma_enable;
        self.memsel = st.memsel;
        self.wrio = st.wrio;
        self.joypad_strobe = st.joypad_strobe;
        self.wmadd = st.wmadd;
        self.mul_a = st.mul_a;
        self.mul_b = st.mul_b;
        self.div_dividend = st.div_dividend;
        self.div_divisor = st.div_divisor;
        self.rddiv = st.rddiv;
        self.rdmpy = st.rdmpy;
        self.htime = st.htime;
        self.vtime = st.vtime;
        self.joypad1 = st.joypad1;
        self.joypad2 = st.joypad2;
        self.joypad_enable = st.joypad_enable;
        self.controller_data = st.controller_data;
        self.auto_read_strobe = st.auto_read_strobe;
        self.auto_read_clock_start = st.auto_read_clock_start;
        self.auto_read_next_clock = st.auto_read_next_clock;
        self.auto_read_active = st.auto_read_active;
        self.auto_read_disabled = st.auto_read_disabled;
        self.auto_read_port1_value = st.auto_read_port1_value;
        self.auto_read_port2_value = st.auto_read_port2_value;
        self.joy_shift = st.joy_shift;
        self.joy_strobe = st.joy_strobe;
        self.input_devices = st.input_devices;
        self.multitap_masks = st.multitap_masks;
        self.multitap_shift = st.multitap_shift;
        self.multitap_strobe = st.multitap_strobe;
        self.mouse_state = st.mouse_state;
        self.scope_state = st.scope_state;
        self.nmi_enable = st.nmi_enable;
        self.nmi_flag = st.nmi_flag;
        self.need_nmi = st.need_nmi;
        self.nmi_flag_counter = st.nmi_flag_counter;
        self.irq_flag = st.irq_flag;
        self.irq_source = st.irq_source;
        self.irq_h_enable = st.irq_h_enable;
        self.irq_v_enable = st.irq_v_enable;
        self.irq_enabled = st.irq_enabled;
        self.hcounter = st.hcounter;
        self.vcounter = st.vcounter;
        self.need_irq = st.need_irq;
        self.irq_level = st.irq_level;
        self.prev_irq = st.prev_irq;
        self.irq_lock = st.irq_lock;
        self.wai_over = st.wai_over;
        self.region = st.region;
        self.master_cycles = st.master_cycles;
        self.frames = st.frames;
        self.v_line = st.v_line;
        self.h_dot = st.h_dot;
        self.ppu_dot = st.h_dot;
        self.apu_wake = 0;
        self.dot_phase = st.dot_phase;
        self.refresh_done = st.refresh_done;
        self.refresh_position = st.refresh_position;
        self.odd_frame = st.odd_frame;
        self.vblank = st.vblank;
        self.total_lines = st.total_lines;
        self.frame_visible_lines = st.frame_visible_lines;
        self.frame_vblank_start = st.frame_vblank_start;
        self.cycle_cost = st.cycle_cost;
        self.access_advanced = st.access_advanced;
        self.cpu_speed = st.cpu_speed;
        self.cpu_i_flag = st.cpu_i_flag;
        self.hdma_init_due = st.hdma_init_due;
        self.hdma_init_position = st.hdma_init_position;
        self.hdma = st.hdma;
        self.hdma_pending = st.hdma_pending;
        self.hdma_init_pending = st.hdma_init_pending;
        self.dma_pending = st.dma_pending;
        self.dma_start_delay = st.dma_start_delay;
        self.dma_clock_counter = st.dma_clock_counter;
        self.cpu_pbr = st.cpu_pbr;
        self.record_hashes = st.record_hashes;
        self.frame_hashes = st.frame_hashes;
    }

    pub fn new(cart: Cartridge, region: Region) -> Self {
        let sram_size = cart.sram_size();
        let sa1 = (cart.coprocessor == Coprocessor::Sa1).then(|| Sa1::new(region));
        let necdsp = match (&cart.firmware, cart.coprocessor) {
            (None, _) | (_, Coprocessor::None | Coprocessor::Sa1) => None,
            (Some(firmware), _) => Some(NecDsp::new(firmware.clone())),
        };
        let dsp1 = (necdsp.is_none() && cart.coprocessor == Coprocessor::Dsp1).then(Dsp1::new);
        let ppu = Ppu::new(region);
        let (visible, vbstart, total) = geometry(region, false);
        let mut bus = Self {
            cart,
            ppu,
            dsp1,
            necdsp,
            sa1,
            sa1_irq: false,
            wram: Box::new([0u8; WRAM_SIZE]),
            sram: vec![0u8; sram_size],
            sram_dirty: false,
            open_bus: 0,
            cheats: CheatSet::new(),
            apu: Apu::new(),
            dma_regs: [0; 0x80],
            dma_active: 0,
            hdma_enable: 0,
            memsel: false,
            wrio: 0xFF,
            joypad_strobe: 0,
            wmadd: 0,
            mul_a: 0,
            mul_b: 0,
            div_dividend: 0,
            div_divisor: 0,
            rddiv: 0,
            rdmpy: 0,
            htime: 0,
            vtime: 0,
            joypad1: 0,
            joypad2: 0,
            joypad_enable: false,
            controller_data: [0; 4],
            auto_read_strobe: false,
            auto_read_clock_start: 0,
            auto_read_next_clock: 0,
            auto_read_active: false,
            auto_read_disabled: true,
            auto_read_port1_value: 0,
            auto_read_port2_value: 0,
            joy_shift: [0; 2],
            joy_strobe: [false; 2],
            input_devices: [InputDevice::Standard; 2],
            multitap_masks: [[0; 4]; 2],
            multitap_shift: [[0; 4]; 2],
            multitap_strobe: [false; 2],
            mouse_state: [MouseState::default(); 2],
            scope_state: [SuperScopeState::default(); 2],
            nmi_enable: false,
            nmi_flag: false,
            need_nmi: false,
            nmi_flag_counter: 0,
            irq_flag: false,
            irq_source: false,
            irq_h_enable: false,
            irq_v_enable: false,
            irq_enabled: false,
            hcounter: 0,
            vcounter: 0,
            need_irq: 0,
            irq_level: false,
            prev_irq: false,
            irq_lock: false,
            wai_over: false,
            region,
            master_cycles: 0,
            frames: 0,
            recomp_exit: false,
            recomp_attention: false,
            v_line: 0,
            h_dot: 0,
            ppu_dot: 0,
            apu_wake: 0,
            dot_phase: 0,
            refresh_done: false,
            refresh_position: 538,
            odd_frame: false,
            vblank: false,
            total_lines: total,
            frame_visible_lines: visible,
            frame_vblank_start: vbstart,
            cycle_cost: 6,
            access_advanced: false,
            cpu_speed: 8,
            cpu_i_flag: true,
            hdma_init_due: false,
            hdma_init_position: 0,
            hdma: [HdmaChannel::default(); 8],
            hdma_pending: false,
            hdma_init_pending: false,
            dma_pending: false,
            dma_start_delay: false,
            dma_clock_counter: 0,
            cpu_pbr: 0,
            record_hashes: false,
            frame_hashes: Vec::new(),
        };
        bus.ppu.begin_frame(visible as usize, false);
        bus
    }

    pub fn region(&self) -> Region {
        self.region
    }

    pub fn visible_lines(&self) -> u16 {
        self.frame_visible_lines
    }

    /// Charge la SRAM depuis un fichier `.srm` (les octets manquants restent à zéro).
    pub fn load_sram(&mut self, data: &[u8]) {
        let n = data.len().min(self.sram.len());
        self.sram[..n].copy_from_slice(&data[..n]);
        self.sram_dirty = false;
    }

    pub fn sram(&self) -> &[u8] {
        &self.sram
    }

    /// Renvoie vrai si la SRAM a été modifiée depuis le dernier appel.
    pub fn take_sram_dirty(&mut self) -> bool {
        let dirty = self.sram_dirty;
        self.sram_dirty = false;
        dirty
    }

    /// Réinitialise l'état matériel (reset machine), hors carte/SRAM.
    pub fn reset_machine(&mut self) {
        self.ppu.reset();
        if let Some(dsp1) = &mut self.dsp1 {
            dsp1.reset();
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.reset();
        }
        self.sa1_irq = false;
        if let Some(dsp) = &mut self.necdsp {
            dsp.reset();
        }
        self.v_line = 0;
        self.h_dot = 0;
        self.ppu_dot = 0;
        self.apu_wake = 0;
        self.dot_phase = 0;
        self.refresh_done = false;
        self.refresh_position = 538;
        self.odd_frame = false;
        self.master_cycles = 0;
        self.frames = 0;
        self.vblank = false;
        self.nmi_enable = false;
        self.nmi_flag = false;
        self.need_nmi = false;
        self.nmi_flag_counter = 0;
        self.irq_flag = false;
        self.irq_source = false;
        self.irq_h_enable = false;
        self.irq_v_enable = false;
        self.irq_enabled = false;
        self.hcounter = 0;
        self.vcounter = 0;
        self.need_irq = 0;
        self.irq_level = false;
        self.prev_irq = false;
        self.irq_lock = false;
        self.wai_over = false;
        self.joypad_enable = false;
        self.joypad_strobe = 0;
        // Valeur d'allumage de WRIO.7 = 1 (MesenCE IoPortOutput = 0xFF) :
        // autorise le latch H/V par SLHV tant que le programme n'y touche pas.
        self.wrio = 0xFF;
        self.controller_data = [0; 4];
        self.auto_read_strobe = false;
        self.auto_read_clock_start = 0;
        self.auto_read_next_clock = 0;
        self.auto_read_active = false;
        self.auto_read_disabled = true;
        self.auto_read_port1_value = 0;
        self.auto_read_port2_value = 0;
        self.joy_shift = [0; 2];
        self.joy_strobe = [false; 2];
        // Les périphériques configurés (input_devices, multitap_masks) et
        // les codes de triche (`cheats`) survivent au reset machine.
        self.multitap_shift = [[0; 4]; 2];
        self.multitap_strobe = [false; 2];
        self.mouse_state = [MouseState::default(); 2];
        self.scope_state = [SuperScopeState::default(); 2];
        self.memsel = false;
        self.dma_active = 0;
        self.hdma_enable = 0;
        self.dma_regs.fill(0);
        self.hdma = [HdmaChannel::default(); 8];
        self.hdma_pending = false;
        self.hdma_init_pending = false;
        self.dma_pending = false;
        self.dma_start_delay = false;
        self.dma_clock_counter = 0;
        self.hdma_init_due = false;
        self.hdma_init_position = 0;
        self.cpu_pbr = 0;
        self.cycle_cost = 6;
        self.access_advanced = false;
        self.cpu_speed = 8;
        self.cpu_i_flag = true;
        self.apu.reset();
        self.frame_hashes.clear();
        let (visible, vbstart, total) = geometry(self.region, false);
        self.frame_visible_lines = visible;
        self.frame_vblank_start = vbstart;
        self.total_lines = total;
        self.ppu.begin_frame(visible as usize, false);
        self.apply_par_cheats();
        // Alignement power-on CPU/PPU de Mesen : la première instruction CPU
        // démarre 192 clocks master après le début de la trame PPU (48 dots).
        self.advance_master(186);
    }

    pub fn take_need_nmi(&mut self) -> bool {
        let p = self.need_nmi;
        self.need_nmi = false;
        self.recomp_attention = self.recomp_exit;
        p
    }

    /// Vrai si la banque montre la ROM pour laquelle le code a été recompilé :
    /// toujours, sauf si le Super MMC d'un SA-1 a changé de banque.
    pub fn recomp_bank_valid(&self, bank: u8) -> bool {
        match &self.sa1 {
            Some(sa1) => {
                let len = self.cart.rom.len() as u32;
                let current = sa1.rom_offset(bank, 0x8000).map(|o| mirror_offset(o, len));
                current == self.cart.rom_offset(bank, 0x8000)
            }
            None => true,
        }
    }

    /// Vrai si une frame s'est terminée depuis l'entrée dans le bloc recompilé
    /// courant : le bloc doit rendre la main comme l'interpréteur, sinon les
    /// entrées de la frame suivante arrivent après l'auto-lecture des joypads.
    /// Vrai aussi après un changement de banque ROM par le SA-1.
    pub fn recomp_exit(&self) -> bool {
        self.recomp_exit
    }

    /// Pointeurs bruts (octets 0/1) vers les drapeaux NMI ou fin de frame / IRQ
    /// lus par le code recompilé à chaque frontière d'instruction. À appeler à
    /// chaque entrée de bloc (réarme la détection de fin de frame).
    pub fn recomp_interrupt_pointers(&mut self) -> (*mut u8, *mut u8) {
        self.recomp_exit = false;
        self.recomp_attention = self.need_nmi;
        (
            (&mut self.recomp_attention as *mut bool) as *mut u8,
            (&mut self.prev_irq as *mut bool) as *mut u8,
        )
    }

    /// Avance le temps de `cpu_cycles` cycles 65816 inactifs (WAI), au coût
    /// interne de 6 clocks master par cycle.
    pub fn idle_cpu_cycles(&mut self, cpu_cycles: u32) {
        for _ in 0..cpu_cycles {
            self.cpu_speed = 6;
            self.cpu_cycle_start();
            self.advance_master(6);
        }
    }

    /// Début de cycle CPU (modèle Mesen SnesCpu::ProcessCpuCycle) :
    /// traitement éventuel des transferts DMA/HDMA en attente, puis
    /// échantillonnage du signal NMI (NmiFlagCounter) et de la ligne IRQ
    /// (PrevIrqSource).
    fn cpu_cycle_start(&mut self) {
        self.irq_lock = if self.has_pending_transfer() {
            self.process_pending_transfers()
        } else {
            false
        };
        if self.nmi_flag_counter != 0 {
            self.nmi_flag_counter -= 1;
            if self.nmi_flag_counter == 0 {
                if !self.irq_lock {
                    self.need_nmi = true;
                    self.recomp_attention = true;
                    self.wai_over = true;
                } else {
                    self.nmi_flag_counter = 1;
                    self.need_nmi = false;
                    self.recomp_attention = self.recomp_exit;
                }
            }
        }
        if !self.irq_lock {
            let irq_masked = self.cpu_irq_masked();
            let irq = self.irq_source || self.sa1_irq;
            self.prev_irq = irq && !irq_masked;
            if irq {
                // WAI se termine même si I est à 1 (sans saut vers le handler).
                self.wai_over = true;
            }
        } else {
            self.prev_irq = false;
        }
    }

    /// Condition de `SnesCpu::IdleOrRead` (Mesen) : l'état IRQ/NMI est
    /// évalué sur le cycle précédent (irq_lock, prev_irq, compteur NMI).
    fn idle_or_read_pending(&self) -> bool {
        (!self.irq_lock && ((self.irq_source || self.sa1_irq || self.prev_irq) && !self.cpu_i_flag))
            || self.nmi_flag_counter == 1
            || self.need_nmi
    }

    /// I flag courant vu par le bus (mis à jour par system avant chaque cycle).
    fn cpu_irq_masked(&self) -> bool {
        self.cpu_i_flag
    }

    pub fn prev_irq(&self) -> bool {
        self.prev_irq
    }

    // ------------------------------------------------------ timing master

    fn current_h_clock(&self) -> u16 {
        self.h_dot * 4 + self.dot_phase as u16
    }

    fn update_irq_level(&mut self, h_clock: u16) {
        if !self.irq_enabled {
            self.irq_level = false;
            return;
        }
        let level = (!self.irq_h_enable || ((self.htime & 0x1FF) == self.hcounter))
            && (!self.irq_v_enable || ((self.vtime & 0x1FF) == self.vcounter));
        if !self.irq_level && level {
            if self.irq_h_enable && h_clock == 6 {
                self.need_irq = 3;
            } else {
                self.need_irq = 2;
            }
        }
        self.irq_level = level;
    }

    fn set_irq_flag(&mut self, on: bool) {
        self.irq_flag = on && self.irq_enabled;
        if !self.irq_flag {
            self.irq_source = false;
        }
    }

    /// Compteurs H/V et circuit de retard IRQ (modèle Mesen, tick à
    /// hClock = 2, 6, 10, … soit un tick tous les 4 clocks master).
    fn process_irq_counters(&mut self, h_clock: u16) {
        if self.need_irq > 0 {
            self.need_irq -= 1;
            if self.need_irq == 1 {
                self.set_irq_flag(true);
            } else if self.need_irq == 0 {
                self.irq_source = self.irq_flag;
            }
        }
        if h_clock > 10 {
            self.hcounter = self.hcounter.wrapping_add(1);
        } else if h_clock == 10 {
            self.hcounter = 0;
        } else if h_clock == 6 {
            self.hcounter = 0;
            if self.v_line > 0 {
                self.vcounter = self.vcounter.wrapping_add(1);
            }
            if self.nmi_enable && self.v_line == self.frame_vblank_start {
                // SetNmiFlag(1) : l'edge NMI est détecté au prochain cycle CPU.
                self.nmi_flag_counter = 1;
            }
        } else if h_clock == 2 {
            self.hcounter = self.hcounter.wrapping_add(1);
            if self.v_line == self.frame_vblank_start {
                self.nmi_flag = true;
            } else if self.v_line == 0 {
                self.nmi_flag = false;
                self.vcounter = 0;
            }
        }
        self.update_irq_level(h_clock);
    }

    fn post_exec_check(&mut self) {
        if self.dot_phase == 2 {
            let h_clock = self.h_dot * 4 + 2;
            self.process_irq_counters(h_clock);
        } else if self.dot_phase == 4 {
            self.dot_phase = 0;
            self.process_dot();
            self.h_dot += 1;
            // Le PPU rattrape son retard au prochain accès ou en fin de ligne.
            // Les tuiles monde, modifiables hors du bus, imposent un rendu
            // immédiat.
            let end_of_line = self.h_dot == self.current_line_dots();
            if end_of_line || self.ppu.has_world_tile_provider() {
                self.sync_ppu();
            }
            if end_of_line {
                self.h_dot = 0;
                self.ppu_dot = 0;
                self.end_of_line();
            }
        }
    }

    /// Avance l'horloge master de `delta` clocks (PPU, HDMA, IRQ, VBlank,
    /// APU…).
    pub fn advance_master(&mut self, delta: u32) {
        if !self.advance_quiet(delta) {
            self.advance_stepwise(delta);
        }
        self.run_apu();
        if let Some(sa1) = &mut self.sa1
            && sa1.clock() < self.master_cycles
        {
            let fast = self.cpu_speed == 6;
            sa1.run_until(self.master_cycles, fast, &self.cart.rom, &mut self.sram);
            self.sa1_changed();
        }
    }

    /// Signale la donnée que le SNES échange sur le bus A. Sa mémoire reste
    /// occupée jusqu'à l'échange suivant, cycles internes compris.
    fn sa1_access(&mut self, addr: u32) {
        if let Some(sa1) = &mut self.sa1 {
            sa1.set_snes_access(addr);
        }
    }

    /// Reporte vers la console les effets d'un accès ou d'une exécution du SA-1.
    fn sa1_changed(&mut self) {
        if let Some(sa1) = &mut self.sa1 {
            self.sa1_irq = sa1.snes_irq();
            self.sram_dirty |= sa1.take_bwram_dirty();
        }
    }

    /// Avance l'horloge master de `delta` clocks en pas de 2 clocks comme
    /// Mesen (PPU aux multiples de 4, compteurs IRQ aux 2 mod 4). La pause
    /// DRAM refresh (40 clocks) démarre à hClock = 538 - (masterClock & 7)
    /// et ajoute un tick IRQ dupliqué en fin de pause quand elle démarre en
    /// phase 2 (comportement Mesen).
    fn advance_stepwise(&mut self, mut delta: u32) {
        while delta > 0 {
            if delta == 1 {
                self.dot_phase += 1;
                self.master_cycles = self.master_cycles.wrapping_add(1);
                delta = 0;
                self.post_exec_check();
                continue;
            }
            self.dot_phase += 2;
            self.master_cycles = self.master_cycles.wrapping_add(2);
            delta -= 2;
            let hc = self.h_dot * 4 + self.dot_phase as u16;
            if self.hdma_init_due && hc == self.hdma_init_position {
                // Événement HdmaInit de Mesen (scanline 0) : BeginHdmaInit.
                self.hdma_init_due = false;
                self.hdma_init_pending = true;
                self.dma_start_delay = true;
            }
            if hc == self.refresh_position && !self.refresh_done {
                self.refresh_done = true;
                if self.dot_phase == 4 {
                    // Le cycle PPU de ce dot est traité avant la pause (rendu
                    // équivalent à Mesen qui le fusionne avec le suivant).
                    self.post_exec_check();
                }
                for _ in 0..20 {
                    self.dot_phase += 2;
                    self.master_cycles = self.master_cycles.wrapping_add(2);
                    self.post_exec_check();
                }
                if self.dot_phase == 2 {
                    let hc_dup = self.h_dot * 4 + 2;
                    self.process_irq_counters(hc_dup);
                }
            } else {
                self.post_exec_check();
            }
        }
    }

    /// Avance d'un bloc quand aucun événement ne tombe dans les `delta`
    /// prochains clocks : mêmes effets que la boucle d'`advance_master`, où
    /// seul `hcounter` changerait. Renvoie `false`, sans rien modifier, sinon.
    fn advance_quiet(&mut self, delta: u32) -> bool {
        let start = u32::from(self.current_h_clock());
        let end = start + delta;
        // Début de ligne (compteurs V, NMI), pause DRAM refresh, départ HDMA
        // (hClock 1104) puis fin de ligne.
        let limit = if !self.refresh_done {
            self.refresh_position
        } else if start < 1104 {
            1104
        } else {
            self.current_line_dots() * 4
        };
        if start < 10
            || end >= u32::from(limit)
            || (start | delta) & 1 != 0
            || self.need_irq != 0
            || self.hdma_init_due
            || self.ppu.has_world_tile_provider()
        {
            return false;
        }
        let ticks = ((end + 2) / 4 - (start + 2) / 4) as u16;
        if ticks != 0 {
            // Le niveau d'IRQ ne doit ni monter ni dépendre du dot exact.
            let htime = self.htime & 0x1FF;
            let h_match = htime.wrapping_sub(self.hcounter).wrapping_sub(1) < ticks;
            let level = self.irq_enabled
                && !self.irq_h_enable
                && (!self.irq_v_enable || (self.vtime & 0x1FF) == self.vcounter);
            if (self.irq_enabled && self.irq_h_enable && h_match) || (level && !self.irq_level) {
                return false;
            }
            self.irq_level = level;
            self.hcounter = self.hcounter.wrapping_add(ticks);
        }
        self.master_cycles = self.master_cycles.wrapping_add(u64::from(delta));
        self.h_dot = (end / 4) as u16;
        self.dot_phase = (end % 4) as u8;
        true
    }

    /// Nombre de dots d'une ligne. Comme Mesen (et le matériel), la ligne 240
    /// des frames impaires sans entrelacement est raccourcie de 4 clocks master
    /// (340 dots au lieu de 341) : ceci aligne la grille PPU PAL sur Mesen.
    fn current_line_dots(&self) -> u16 {
        if self.v_line == 240 && self.odd_frame && (self.ppu.setini & 1) == 0 {
            340
        } else {
            341
        }
    }

    /// Exécute l'APU jusqu'à l'horloge courante.
    fn run_apu(&mut self) {
        if self.master_cycles < self.apu_wake {
            return;
        }
        let master_hz = match self.region {
            Region::Ntsc => 21_477_270u64,
            Region::Pal => 21_281_370u64,
        };
        // MesenCE (SpcClockSpeedAdjustment par défaut) : 32040 Hz * 32 =
        // 1 025 280 cycles SPC/s, soit un ratio de 0,0954758 unités/clock.
        const SPC_HZ: u64 = 1_025_280;
        let target = Self::scale_clock(self.master_cycles, SPC_HZ, master_hz, false);
        let next = self.apu.run_until(target);
        self.apu_wake = Self::scale_clock(next, master_hz, SPC_HZ, true);
    }

    /// `clock * num / den`, arrondi vers le bas ou vers le haut. Le produit
    /// tient sur 64 bits pendant environ dix jours d'émulation.
    fn scale_clock(clock: u64, num: u64, den: u64, round_up: bool) -> u64 {
        let bias = if round_up { den - 1 } else { 0 };
        match clock.checked_mul(num).and_then(|p| p.checked_add(bias)) {
            Some(product) => product / den,
            None => ((clock as u128 * num as u128 + bias as u128) / den as u128) as u64,
        }
    }

    /// Conversion hClock master -> cycle PPU (`GetCycle` de MesenCE) : les
    /// dots 323 et 327 durent 6 clocks master au lieu de 4.
    fn ppu_cycle_from_h_clock(hc: u16) -> u16 {
        if hc <= 1292 {
            hc >> 2
        } else if hc <= 1310 {
            (hc - 2) >> 2
        } else {
            (hc - 4) >> 2
        }
    }

    /// Position horizontale PPU (GetCycle de Mesen) pour le dot `h` :
    /// process_dot(h) s'exécute à hClock = 4*(h+1).
    fn ppu_cycle_for_dot(h: u16) -> u16 {
        Self::ppu_cycle_from_h_clock(h.wrapping_mul(4).wrapping_add(4))
    }

    /// Fait exécuter au PPU les dots déjà écoulés de la ligne courante. À
    /// appeler avant tout accès à ses registres : entre deux accès, son état
    /// est constant et la portion de ligne se dessine d'un bloc.
    fn sync_ppu(&mut self) {
        let dots = self.ppu_dot..self.h_dot;
        self.ppu_dot = self.h_dot;
        Self::render_dots(
            &mut self.ppu,
            self.v_line,
            self.frame_vblank_start,
            self.frame_visible_lines,
            dots,
        );
    }

    fn render_dots(ppu: &mut Ppu, v: u16, vblank_start: u16, visible_lines: u16, dots: Range<u16>) {
        if dots.is_empty() || v >= vblank_start {
            return;
        }
        // Prélecture BG/sprites, y compris sur la ligne 0 cachée.
        ppu.line_tick(v, Self::ppu_cycle_for_dot(dots.end - 1));

        // Pixels visibles : dots 21..=276 des lignes 1..=N (un pixel x est prêt
        // à hClock = 4*(x+22) comme Mesen, à la fin du dot x+21).
        if v >= 1 && v <= visible_lines {
            let row = (v - 1) as usize;
            if dots.contains(&21) {
                ppu.prepare_line(v, row);
            }
            let x = |dot: u16| usize::from(dot.clamp(21, 277) - 21);
            ppu.render_span(x(dots.start)..x(dots.end), row);
        }
    }

    fn process_dot(&mut self) {
        let v = self.v_line;
        let h = self.h_dot;

        // Événement HdmaStart de Mesen à hClock 1104 (process_dot(275)
        // s'exécute à hClock = 4*(275+1) = 1104) : BeginHdmaTransfer verrouille
        // HDMAEN ; le transfert est exécuté au prochain cycle CPU.
        if v < self.frame_vblank_start && h == 275 && self.hdma_enable != 0 {
            self.hdma_pending = true;
            self.dma_start_delay = true;
        }
    }

    fn end_of_line(&mut self) {
        self.refresh_done = false;
        self.refresh_position = 538 - (self.master_cycles & 7) as u16;
        if self.v_line <= self.frame_visible_lines {
            self.ppu.finish_scanline(self.v_line);
        }
        let next = if self.v_line + 1 >= self.total_lines {
            0
        } else {
            self.v_line + 1
        };
        self.v_line = next;
        self.process_auto_joypad();
        if next == 0 {
            // Fin de trame : Mesen programme l'événement HdmaInit au début de
            // la scanline 0 (hClock = 12 + (masterClock & 7)).
            self.hdma_init_due = true;
            self.hdma_init_position = 12 + (self.master_cycles & 7) as u16;
            self.begin_new_frame();
        }
        if next == self.frame_vblank_start {
            self.enter_vblank();
        }
    }

    /// Applique les écritures Pro Action Replay actives (utilisé au début de
    /// chaque trame et après reset/chargement d'état).
    pub fn apply_par_cheats(&mut self) {
        if !self.cheats.has_par() {
            return;
        }
        for (addr, value) in self.cheats.par_writes() {
            self.write_byte(addr, value);
        }
    }

    fn begin_new_frame(&mut self) {
        self.apply_par_cheats();
        self.odd_frame = !self.odd_frame;
        let overscan = self.ppu.setini & 0x04 != 0;
        let (visible, vbstart, mut total) = geometry(self.region, overscan);
        if self.ppu.setini & 0x01 != 0 && !self.odd_frame {
            // Entrelacement : trames de 263/313 lignes pour $213f.7=0.
            total = total.saturating_add(1);
        }
        self.frame_visible_lines = visible;
        self.frame_vblank_start = vbstart;
        self.total_lines = total;
        // STAT78.7 / parité de trame : alterne à chaque trame (comme
        // _oddFrame de Mesen), indépendamment du mode entrelacé.
        self.ppu.field = self.odd_frame;
        self.vblank = false;
        self.ppu.vblank = false;
        self.ppu.begin_frame(visible as usize, overscan);
    }

    fn enter_vblank(&mut self) {
        self.vblank = true;
        self.ppu.vblank = true;
        self.ppu.on_vblank_start();
        self.frames = self.frames.wrapping_add(1);
        self.recomp_exit = true;
        self.recomp_attention = true;
        if self.record_hashes {
            let h = self.ppu.frame_hash();
            self.frame_hashes.push(h);
        }
        // SendFrame de Mesen intervient après l'événement EndFrame (hash).
        self.ppu.send_frame();
        // SnesConsole::ProcessEndOfFrame (Mesen) : programme le cycle de
        // l'auto-lecture des joypads pour la trame suivante.
        self.schedule_auto_joypad_read();
    }

    fn schedule_auto_joypad_read(&mut self) {
        // L'auto-lecture démarre au premier multiple de 256 clocks master
        // suivant le dot 32,5 (hClock 130) ; le strobe commence 128 clocks
        // avant (formule d'InternalRegisters::SetAutoJoypadReadClock).
        let range_start = self.master_cycles.wrapping_add(130);
        let rounded = if range_start & 0xFF != 0 {
            (range_start & !0xFF) + 256
        } else {
            range_start
        };
        self.auto_read_clock_start = rounded.saturating_sub(128);
        self.auto_read_next_clock = self.auto_read_clock_start;
        self.auto_read_disabled = false;
    }

    fn refresh_joy_shift(&mut self, port: usize) {
        // Rapport standard : B,Y,Select,Start,Up,Down,Left,Right,A,X,L,R
        // puis 4 zéros ; les lectures suivantes renvoient 1 (SnesController).
        let mask = if port == 0 {
            self.joypad1
        } else {
            self.joypad2
        };
        self.joy_shift[port] = mask & 0x0FFF;
    }

    fn refresh_mouse_buffer(&mut self, port: usize) {
        const LUT: [[u8; 8]; 2] = [[0, 1, 2, 3, 8, 10, 12, 21], [0, 1, 4, 9, 12, 20, 24, 28]];
        let m = &mut self.mouse_state[port];
        let raw_dx = m.dx as i32;
        let raw_dy = m.dy as i32;
        if raw_dx != 0 {
            m.left_flag = if raw_dx < 0 { 0x80 } else { 0 };
        }
        if raw_dy != 0 {
            m.up_flag = if raw_dy < 0 { 0x80 } else { 0 };
        }
        let mut dx = raw_dx.abs().min(127) as usize;
        let mut dy = raw_dy.abs().min(127) as usize;
        if m.sensitivity > 0 {
            let s = (m.sensitivity - 1).min(1) as usize;
            dx = LUT[s][dx.min(7)] as usize;
            dy = LUT[s][dy.min(7)] as usize;
        }
        let byte2 = 0x01
            | ((m.sensitivity & 0x03) << 4)
            | if m.left { 0x40 } else { 0 }
            | if m.right { 0x80 } else { 0 };
        let byte3 = dy as u8 | m.up_flag;
        let byte4 = dx as u8 | m.left_flag;
        m.buffer = ((byte2 as u32) << 16) | ((byte3 as u32) << 8) | byte4 as u32;
    }

    fn refresh_scope_buffer(&mut self, port: usize) {
        let s = &mut self.scope_state[port];
        let mut output = 0xFF00u16;
        if !s.prev_turbo && s.turbo {
            s.turbo_on = !s.turbo_on;
        }
        if (s.turbo_on || !s.prev_fire) && s.fire {
            output |= 0x01;
        }
        if s.cursor {
            output |= 0x02;
        }
        if s.turbo_on {
            output |= 0x04;
        }
        if !s.prev_pause && s.pause {
            output |= 0x08;
        }
        if s.x < 0 || s.y < 0 {
            output |= 0x40;
        }
        s.buffer = output;
        s.prev_fire = s.fire;
        s.prev_turbo = s.turbo;
        s.prev_pause = s.pause;
    }

    fn set_port_strobe(&mut self, port: usize, line: bool) {
        match self.input_devices[port] {
            InputDevice::Standard => {
                let prev = self.joy_strobe[port];
                self.joy_strobe[port] = line;
                if prev && !line {
                    self.refresh_joy_shift(port);
                }
            }
            InputDevice::Mouse => {
                let prev = self.mouse_state[port].strobe;
                self.mouse_state[port].strobe = line;
                if prev && !line {
                    self.refresh_mouse_buffer(port);
                }
            }
            InputDevice::Multitap => {
                let prev = self.multitap_strobe[port];
                self.multitap_strobe[port] = line;
                if prev && !line {
                    for slot in 0..4 {
                        self.multitap_shift[port][slot] = self.multitap_masks[port][slot] & 0x0FFF;
                    }
                }
            }
            InputDevice::SuperScope => {
                let prev = self.scope_state[port].strobe;
                self.scope_state[port].strobe = line;
                if prev && !line {
                    self.refresh_scope_buffer(port);
                }
            }
            InputDevice::None => {}
        }
    }

    fn update_joy_strobe_line(&mut self) {
        let line = (self.joypad_strobe & 1 != 0) || self.auto_read_strobe;
        for port in 0..2 {
            self.set_port_strobe(port, line);
        }
    }

    fn set_auto_read_strobe(&mut self, strobe: bool) {
        if self.auto_read_strobe != strobe {
            self.auto_read_strobe = strobe;
            self.update_joy_strobe_line();
        }
    }

    fn write_joypad_strobe(&mut self, val: u8) {
        if self.joypad_strobe != val {
            self.process_auto_joypad();
            self.joypad_strobe = val;
            self.update_joy_strobe_line();
        }
    }

    fn read_multitap_sub(&mut self, port: usize, slot: usize) -> u8 {
        let bit = (self.multitap_shift[port][slot] & 1) as u8;
        self.multitap_shift[port][slot] = (self.multitap_shift[port][slot] >> 1) | 0x8000;
        bit
    }

    fn read_joypad_port(&mut self, addr: u16, for_auto_read: bool) -> u8 {
        if !for_auto_read {
            self.process_auto_joypad();
        }
        let port = (addr - 0x4016) as usize;
        let mut value = self.open_bus & if addr == 0x4016 { 0xFC } else { 0xE0 };
        let bits = match self.input_devices[port] {
            InputDevice::None => 0,
            InputDevice::Standard => {
                if self.joy_strobe[port] {
                    self.refresh_joy_shift(port);
                }
                let bit = (self.joy_shift[port] & 1) as u8;
                self.joy_shift[port] = (self.joy_shift[port] >> 1) | 0x8000;
                bit & 0x01
            }
            InputDevice::Mouse => {
                if self.mouse_state[port].strobe {
                    self.refresh_mouse_buffer(port);
                }
                if self.mouse_state[port].strobe {
                    self.mouse_state[port].sensitivity =
                        (self.mouse_state[port].sensitivity + 1) % 3;
                }
                let bit = ((self.mouse_state[port].buffer >> 31) & 1) as u8;
                self.mouse_state[port].buffer = (self.mouse_state[port].buffer << 1) | 1;
                bit
            }
            InputDevice::Multitap => {
                if self.multitap_strobe[port] {
                    0x02
                } else {
                    let select_bit = 0x80u8 >> if port == 0 { 1 } else { 0 };
                    let sel = if self.wrio & select_bit != 0 { 0 } else { 2 };
                    let b0 = self.read_multitap_sub(port, sel);
                    let b1 = self.read_multitap_sub(port, sel + 1);
                    (b0 & 0x01) | ((b1 & 0x01) << 1)
                }
            }
            InputDevice::SuperScope => {
                if self.scope_state[port].strobe {
                    self.refresh_scope_buffer(port);
                }
                let bit = (self.scope_state[port].buffer & 1) as u8;
                self.scope_state[port].buffer = (self.scope_state[port].buffer >> 1) | 0x8000;
                bit
            }
        };
        value |= bits & 0x03;
        if addr == 0x4017 {
            value |= 0x1C;
        }
        value
    }

    /// Configure le périphérique branché sur un port (0 ou 1).
    pub fn set_port_device(&mut self, port: usize, device: InputDevice) {
        if port < 2 {
            self.input_devices[port] = device;
            self.joy_strobe[port] = false;
            self.multitap_strobe[port] = false;
            self.mouse_state[port] = MouseState::default();
            self.scope_state[port] = SuperScopeState::default();
            match device {
                InputDevice::Standard => self.refresh_joy_shift(port),
                InputDevice::Multitap => {
                    // Le premier sous-port reprend la manette standard du port.
                    self.multitap_masks[port][0] = if port == 0 {
                        self.joypad1
                    } else {
                        self.joypad2
                    };
                    self.multitap_masks[port][1..].fill(0);
                    self.multitap_shift[port] = self.multitap_masks[port];
                }
                _ => {}
            }
        }
    }

    /// État d'une manette standard sur un sous-port de multitap.
    pub fn set_multitap_joypad(&mut self, port: usize, slot: usize, mask: u16) {
        if port < 2 && slot < 4 {
            self.multitap_masks[port][slot] = mask & 0x0FFF;
        }
    }

    /// Met à jour le mouvement/les boutons d'une souris SNES (port 0 ou 1).
    pub fn set_mouse_state(&mut self, port: usize, left: bool, right: bool, dx: i16, dy: i16) {
        if port < 2 {
            let m = &mut self.mouse_state[port];
            m.left = left;
            m.right = right;
            m.dx = dx;
            m.dy = dy;
        }
    }

    /// Met à jour le SuperScope (coordonnées écran et boutons).
    pub fn set_superscope_state(&mut self, port: usize, input: SuperScopeInput) {
        if port < 2 {
            let s = &mut self.scope_state[port];
            s.x = input.x;
            s.y = input.y;
            s.fire = input.fire;
            s.cursor = input.cursor;
            s.turbo = input.turbo;
            s.pause = input.pause;
            if (input.fire || input.cursor) && input.x >= 0 && input.y >= 0 {
                let latch_x = (input.x as i32 + 10).clamp(0, 0x1FF) as u16;
                let latch_y = (input.y as i32 - 3).max(0).clamp(0, 0x1FF) as u16;
                self.ppu.latch_counters(latch_x, latch_y);
            }
        }
    }

    fn read_auto_joy(&mut self, idx: usize) -> u8 {
        self.process_auto_joypad();
        let word = self.controller_data[(idx >> 1) & 3];
        if idx & 1 == 0 {
            word as u8
        } else {
            (word >> 8) as u8
        }
    }

    fn process_auto_joypad(&mut self) {
        let master = self.master_cycles;
        if master < self.auto_read_clock_start {
            return;
        }
        if self.auto_read_disabled {
            if master - self.auto_read_clock_start >= 256 {
                self.set_auto_read_strobe(false);
            }
            return;
        }
        while self.auto_read_next_clock <= master {
            let clock = self.auto_read_next_clock;
            self.auto_read_next_clock = clock.wrapping_add(128);
            let mut step = (clock - self.auto_read_clock_start) / 128;
            match step {
                0 => {
                    let enabled = self.joypad_enable;
                    self.set_auto_read_strobe(enabled);
                }
                1 => {
                    if !self.joypad_enable {
                        self.auto_read_disabled = true;
                        self.auto_read_active = false;
                    } else {
                        self.auto_read_active = true;
                        self.controller_data = [0; 4];
                    }
                }
                2 => self.set_auto_read_strobe(false),
                _ => {
                    if !self.joypad_enable {
                        step = 34;
                    } else if step & 1 == 1 {
                        self.auto_read_port1_value = self.read_joypad_port(0x4016, true);
                        self.auto_read_port2_value = self.read_joypad_port(0x4017, true);
                    } else {
                        let p1 = self.auto_read_port1_value;
                        let p2 = self.auto_read_port2_value;
                        for d in &mut self.controller_data {
                            *d <<= 1;
                        }
                        self.controller_data[0] |= (p1 & 0x01) as u16;
                        self.controller_data[1] |= (p2 & 0x01) as u16;
                        self.controller_data[2] |= ((p1 & 0x02) >> 1) as u16;
                        self.controller_data[3] |= ((p2 & 0x02) >> 1) as u16;
                    }
                }
            }
            if step >= 34 {
                self.auto_read_disabled = true;
                self.auto_read_active = false;
                self.set_auto_read_strobe(false);
                return;
            }
        }
        if !self.joypad_enable && master - self.auto_read_clock_start >= 128 * 3 {
            self.auto_read_disabled = true;
            self.auto_read_active = false;
            self.set_auto_read_strobe(false);
        }
    }

    // -------------------------------------------------------- DMA / HDMA

    fn has_pending_transfer(&self) -> bool {
        self.hdma_pending || self.hdma_init_pending || self.dma_start_delay || self.dma_pending
    }

    fn has_active_dma_channel(&self) -> bool {
        self.dma_active != 0
    }

    fn sync_start_dma(&mut self) {
        // "after the pause, wait 2-8 master cycles to reach a whole multiple
        // of 8 master cycles since reset"
        let wait = 8 - (self.master_cycles & 7) as u32;
        self.dma_clock_counter = wait;
        self.advance_master(wait);
    }

    fn sync_end_dma(&mut self) {
        // "Then wait 2-8 master cycles to reach a whole number of CPU Clock
        // cycles since the pause"
        let cpu_speed = self.cpu_speed as u32;
        let wait = cpu_speed - (self.dma_clock_counter % cpu_speed);
        self.advance_master(wait);
    }

    /// ProcessPendingTransfers de Mesen : exécute DMA/HDMA/init en attente au
    /// début d'un cycle CPU ; retourne vrai si un transfert a effectivement
    /// avancé l'horloge (ce qui verrouille IRQ/NMI pour ce cycle).
    fn process_pending_transfers(&mut self) -> bool {
        if !self.has_pending_transfer() {
            return false;
        }
        if self.dma_start_delay {
            self.dma_start_delay = false;
            return false;
        }
        if self.hdma_pending {
            return self.process_hdma_channels();
        } else if self.hdma_init_pending {
            return self.init_hdma_channels();
        } else if self.dma_pending {
            self.dma_pending = false;
            self.sync_start_dma();
            self.advance_master(8);
            self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
            self.process_pending_transfers();
            for ch in 0..8 {
                if self.dma_active & (1 << ch) != 0 {
                    self.run_dma_channel(ch);
                }
            }
            self.sync_end_dma();
            return true;
        }
        false
    }

    /// InitHdmaChannels (Mesen) : début de trame (scanline 0).
    fn init_hdma_channels(&mut self) -> bool {
        self.hdma_init_pending = false;
        for c in &mut self.hdma {
            c.finished = false;
            c.do_transfer = false;
        }
        if self.hdma_enable == 0 {
            return false;
        }
        let need_sync = !self.has_active_dma_channel();
        if need_sync {
            self.sync_start_dma();
        }
        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
        self.advance_master(8);

        for ch in 0..8 {
            let base = ch * 16;
            let mut c = self.hdma[ch];
            // Tous les canaux reçoivent DoTransfer=true dès qu'un canal HDMA
            // est actif (comportement Mesen/hardware).
            c.do_transfer = true;
            if self.hdma_enable & (1 << ch) != 0 {
                c.table_addr =
                    self.dma_regs[base + 2] as u16 | ((self.dma_regs[base + 3] as u16) << 8);
                c.table_bank = self.dma_regs[base + 4];
                c.indirect = self.dma_regs[base] & 0x40 != 0;
                c.indirect_bank = self.dma_regs[base + 7];
                self.dma_active &= !(1 << ch);
                let bank = c.table_bank as u32;

                let addr = c.table_addr;
                // ReadDma(forBusA=true) : 4 clocks avant, open bus mis à
                // jour, puis 4 clocks après (comme MesenCE HDMA).
                let lcr = self.dma_read((bank << 16) | addr as u32, true);
                self.advance_master(4);
                self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
                c.line_counter_and_repeat = lcr;
                c.table_addr = addr.wrapping_add(1);
                if lcr == 0 {
                    c.finished = true;
                }
                if c.indirect {
                    let addr = c.table_addr;
                    let lsb = self.dma_read((bank << 16) | addr as u32, true);
                    self.advance_master(4);
                    self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
                    c.table_addr = addr.wrapping_add(1);
                    if !c.finished {
                        let addr = c.table_addr;
                        let msb = self.dma_read((bank << 16) | addr as u32, true);
                        self.advance_master(4);
                        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
                        c.table_addr = addr.wrapping_add(1);
                        c.transfer_size = ((msb as u16) << 8) | lsb as u16;
                    } else {
                        c.transfer_size = (lsb as u16) << 8;
                    }
                }
            }
            self.hdma[ch] = c;
        }
        if need_sync {
            self.sync_end_dma();
        }
        true
    }

    fn is_last_active_hdma_channel(&self, channel: usize) -> bool {
        for i in (channel + 1)..8 {
            if self.hdma_enable & (1 << i) != 0 && !self.hdma[i].finished {
                return false;
            }
        }
        true
    }

    /// RunHdmaTransfer (Mesen) : transfert des octets d'un canal.
    fn run_hdma_transfer(&mut self, ch: usize) {
        let base = ch * 16;
        let dmap = self.dma_regs[base];
        let bbad = self.dma_regs[base + 1];
        let pattern = dmap & 7;
        let len = pattern_len(pattern);
        let invert = dmap & 0x80 != 0;
        let mut i = 0usize;
        while i < len {
            let off = pattern_offset(pattern, i) as u16;
            let dst = 0x2100u32 | ((bbad as u16) + off) as u32;
            let src = if self.hdma[ch].indirect {
                ((self.hdma[ch].indirect_bank as u32) << 16) | self.hdma[ch].transfer_size as u32
            } else {
                ((self.hdma[ch].table_bank as u32) << 16) | self.hdma[ch].table_addr as u32
            };
            self.copy_dma_byte(src, dst, invert);
            if self.hdma[ch].indirect {
                self.hdma[ch].transfer_size = self.hdma[ch].transfer_size.wrapping_add(1);
            } else {
                self.hdma[ch].table_addr = self.hdma[ch].table_addr.wrapping_add(1);
            }
            i += 1;
        }
        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8 * i as u32);
    }

    /// ProcessHdmaChannels (Mesen) : un scanline de HDMA.
    fn process_hdma_channels(&mut self) -> bool {
        self.hdma_pending = false;
        if self.hdma_enable == 0 {
            return false;
        }
        let need_sync = !self.has_active_dma_channel();
        if need_sync {
            self.sync_start_dma();
        }
        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
        self.advance_master(8);

        for ch in 0..8 {
            if self.hdma_enable & (1 << ch) == 0 {
                continue;
            }
            self.dma_active &= !(1 << ch);
            if self.hdma[ch].finished {
                continue;
            }
            if self.hdma[ch].do_transfer {
                self.run_hdma_transfer(ch);
            }
        }

        for ch in 0..8 {
            if self.hdma_enable & (1 << ch) == 0 || self.hdma[ch].finished {
                continue;
            }
            let lcr = self.hdma[ch].line_counter_and_repeat.wrapping_sub(1);
            self.hdma[ch].line_counter_and_repeat = lcr;
            self.hdma[ch].do_transfer = (lcr & 0x80) != 0;

            let src_bank = self.hdma[ch].table_bank as u32;
            let addr = self.hdma[ch].table_addr;
            let new_counter = self.dma_read((src_bank << 16) | addr as u32, true);
            self.advance_master(4);
            self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);

            if lcr & 0x7F == 0 {
                self.hdma[ch].line_counter_and_repeat = new_counter;
                self.hdma[ch].table_addr = addr.wrapping_add(1);
                if self.hdma[ch].indirect {
                    let last = self.is_last_active_hdma_channel(ch);
                    let a = self.hdma[ch].table_addr;
                    if new_counter == 0 && last {
                        let msb = self.dma_read((src_bank << 16) | a as u32, true);
                        self.advance_master(4);
                        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
                        self.hdma[ch].table_addr = a.wrapping_add(1);
                        self.hdma[ch].transfer_size = (msb as u16) << 8;
                    } else {
                        let lsb = self.dma_read((src_bank << 16) | a as u32, true);
                        self.advance_master(4);
                        let a2 = a.wrapping_add(1);
                        let msb = self.dma_read((src_bank << 16) | a2 as u32, true);
                        self.advance_master(4);
                        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(16);
                        self.hdma[ch].table_addr = a2.wrapping_add(1);
                        self.hdma[ch].transfer_size = ((msb as u16) << 8) | lsb as u16;
                    }
                }
                if self.hdma[ch].line_counter_and_repeat == 0 {
                    self.hdma[ch].finished = true;
                }
                self.hdma[ch].do_transfer = true;
            }
        }

        if need_sync {
            self.sync_end_dma();
        }
        true
    }

    fn is_work_ram(&self, addr: u32) -> bool {
        let bank = ((addr >> 16) & 0xFF) as u8;
        let off = (addr & 0xFFFF) as u16;
        if bank == 0x7E || bank == 0x7F {
            return true;
        }
        (bank <= 0x3F || (0x80..=0xBF).contains(&bank)) && off < 0x2000
    }

    fn dma_read(&mut self, addr: u32, for_bus_a: bool) -> u8 {
        self.advance_master(4);
        if for_bus_a {
            self.sa1_access(addr);
        }
        let a = addr & 0x00FF_FFFF;
        let bank = (a >> 16) as u8;
        let off = a as u16;
        let low_bank = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
        let is_bus_b_reg = low_bank && (off & 0xFF00) == 0x2100;
        let is_bus_a_reg = low_bank && (0x4000..0x5000).contains(&off);
        let value = if for_bus_a && is_bus_b_reg {
            // Lire un registre bus B via le bus A renvoie l'open bus.
            self.open_bus
        } else if is_bus_a_reg
            && (off == 0x420B || off == 0x420C || (0x4300..=0x437F).contains(&off))
        {
            self.open_bus
        } else {
            self.read_byte(a)
        };
        self.open_bus = value;
        value
    }

    fn dma_write(&mut self, addr: u32, value: u8, for_bus_a: bool) {
        self.advance_master(4);
        if for_bus_a {
            self.sa1_access(addr);
        }
        let a = addr & 0x00FF_FFFF;
        let bank = (a >> 16) as u8;
        let off = a as u16;
        let low_bank = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
        let is_bus_b_reg = low_bank && (off & 0xFF00) == 0x2100;
        let is_bus_a_reg = low_bank && (0x4000..0x5000).contains(&off);
        if for_bus_a && is_bus_b_reg {
            // Écrire un registre bus B via le bus A ne fait rien.
        } else if is_bus_a_reg
            && (off == 0x420B || off == 0x420C || (0x4300..=0x437F).contains(&off))
        {
            // Le contrôleur DMA n'est pas accessible par DMA.
        } else {
            self.write_byte(a, value);
        }
        self.open_bus = value;
    }

    fn copy_dma_byte(&mut self, addr_a: u32, addr_b: u32, from_b_to_a: bool) {
        if from_b_to_a {
            if addr_b != 0x2180 || !self.is_work_ram(addr_a) {
                let v = self.dma_read(addr_b, false);
                self.dma_write(addr_a, v, true);
            } else {
                // $2180 -> WRAM : écriture sans lecture, valeur invalide.
                self.advance_master(4);
                self.dma_write(addr_a, 0xFF, true);
            }
        } else if addr_b != 0x2180 || !self.is_work_ram(addr_a) {
            let v = self.dma_read(addr_a, true);
            self.dma_write(addr_b, v, false);
        } else {
            // WRAM -> $2180 : ni lecture ni écriture.
            self.advance_master(8);
        }
    }

    fn run_dma_channel(&mut self, ch: usize) {
        if self.dma_active & (1 << ch) == 0 {
            return;
        }
        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8);
        self.advance_master(8);
        self.process_pending_transfers();

        let base = ch * 16;
        let mut i: u32 = 0;
        loop {
            if self.dma_active & (1 << ch) == 0 {
                break;
            }
            let dmap = self.dma_regs[base];
            let bbad = self.dma_regs[base + 1];
            let pattern = dmap & 7;
            let len = pattern_len(pattern);
            let off = pattern_offset(pattern, (i as usize) % len) as u16;
            let dst = 0x2100u32 | ((bbad as u16) + off) as u32;
            let low = self.dma_regs[base + 2] as u16 | ((self.dma_regs[base + 3] as u16) << 8);
            let bank = self.dma_regs[base + 4] as u32;
            let src = (bank << 16) | low as u32;
            let invert = dmap & 0x80 != 0;
            self.copy_dma_byte(src, dst, invert);

            if dmap & 0x08 == 0 {
                let new = if dmap & 0x10 != 0 {
                    low.wrapping_sub(1)
                } else {
                    low.wrapping_add(1)
                };
                self.dma_regs[base + 2] = new as u8;
                self.dma_regs[base + 3] = (new >> 8) as u8;
            }
            let ts = self.hdma[ch].transfer_size.wrapping_sub(1);
            self.hdma[ch].transfer_size = ts;
            i += 1;
            self.process_pending_transfers();
            if ts == 0 || self.dma_active & (1 << ch) == 0 {
                break;
            }
        }
        self.dma_clock_counter = self.dma_clock_counter.wrapping_add(8 * i);
        self.dma_active &= !(1 << ch);
    }

    // ------------------------------------------------------------- I/O

    fn io_read(&mut self, addr: u16) -> u8 {
        match addr {
            // Le bus B (`$2000-$2FFF`) route tout sauf l'APU et WMDATA vers
            // le PPU (MesenCE RegisterHandlerB). Le PPU applique alors son
            // décodage partiel `addr & $210F` pour les miroirs de l'open bus
            // PPU1 et renvoie l'open bus CPU sinon.
            0x2000..=0x213F | 0x2181..=0x2FFF => {
                self.sync_ppu();
                self.ppu.cur_scanline = self.v_line;
                self.ppu.cur_h_clock = self.current_h_clock();
                if addr == 0x2137 && (self.wrio & 0x80) != 0 {
                    // SLHV : verrouille H/V seulement si WRIO.7 est à 1, avec
                    // la conversion GetCycle de MesenCE (dots 323/327).
                    let cycle = Self::ppu_cycle_from_h_clock(self.current_h_clock());
                    self.ppu.latch_counters(cycle, self.v_line);
                }
                self.ppu
                    .read_reg(addr, self.open_bus, (self.wrio & 0x80) != 0)
            }
            0x2140..=0x217F => self.apu.cpu_read_port(((addr - 0x2140) & 3) as usize),
            0x2180 => {
                let v = self.wram[(self.wmadd & 0x1FFFF) as usize];
                self.wmadd = (self.wmadd + 1) & 0x1FFFF;
                v
            }
            0x4016 | 0x4017 => self.read_joypad_port(addr, false),
            0x4210 => {
                // RDNMI : bit7 = flag NMI, bit1 = révision CPU (toujours 1),
                // bits6-4 = open bus, autres bits à 0 (MesenCE).
                let v = (if self.nmi_flag { 0x80 } else { 0x00 }) | 0x02 | (self.open_bus & 0x70);
                // Lecture de $4210 acquitte le drapeau PPU, sauf pendant les
                // 4 premiers cycles de la ligne NMI (modèle Mesen).
                if self.nmi_flag
                    && (self.current_h_clock() >= 6 || self.v_line != self.frame_vblank_start)
                {
                    self.nmi_flag = false;
                }
                v
            }
            0x4211 => {
                let v = (if self.irq_flag { 0x80 } else { 0x00 }) | (self.open_bus & 0x7F);
                if self.irq_flag && self.need_irq == 0 {
                    self.set_irq_flag(false);
                }
                v
            }
            0x4212 => {
                // HVBJOY : bit7 = VBlank, bit6 = HBlank (0 pour H=1..274,
                // 1 sinon comme Mesen), bits 5..1 = open bus, bit0 = auto-
                // joypad read in progress.
                self.process_auto_joypad();
                let mut v = if self.v_line >= self.frame_vblank_start {
                    0x80
                } else {
                    0x00
                };
                let h_clock = self.current_h_clock();
                if !(4..=274 * 4).contains(&h_clock) {
                    v |= 0x40;
                }
                if self.auto_read_active {
                    v |= 0x01;
                }
                v | (self.open_bus & 0x3E)
            }
            0x4213 => self.wrio,
            0x4214 => (self.rddiv & 0xFF) as u8,
            0x4215 => (self.rddiv >> 8) as u8,
            0x4216 => (self.rdmpy & 0xFF) as u8,
            0x4217 => (self.rdmpy >> 8) as u8,
            0x4218..=0x421F => self.read_auto_joy((addr - 0x4218) as usize),
            0x4300..=0x437F => {
                let off = (addr - 0x4300) as usize;
                let ch = off >> 4;
                let reg = off & 0x0F;
                match reg {
                    0x05 => (self.hdma[ch].transfer_size & 0xFF) as u8,
                    0x06 => (self.hdma[ch].transfer_size >> 8) as u8,
                    0x08 => self.hdma[ch].table_addr as u8,
                    0x09 => (self.hdma[ch].table_addr >> 8) as u8,
                    0x0A => self.hdma[ch].line_counter_and_repeat,
                    // $43xB et son miroir $43xF partagent le même octet.
                    0x0B | 0x0F => self.dma_regs[ch * 16 + 0x0B],
                    // $43xC-$43xE non implémentés : open bus.
                    0x0C..=0x0E => self.open_bus,
                    _ => self.dma_regs[off],
                }
            }
            _ => self.open_bus,
        }
    }

    fn io_write(&mut self, addr: u16, val: u8) {
        match addr {
            0x2100..=0x213F => {
                self.sync_ppu();
                self.ppu.cur_scanline = self.v_line;
                self.ppu.cur_h_clock = self.current_h_clock();
                self.ppu.write_reg(addr - 0x2100, val);
            }
            0x2140..=0x217F => {
                let idx = ((addr - 0x2140) & 3) as usize;
                let master_hz = match self.region {
                    Region::Ntsc => 21_477_270u128,
                    Region::Pal => 21_281_370u128,
                };
                let scaled = self.master_cycles as u128 * 1_025_280u128;
                let k = (scaled / master_hz) as u64;
                let rem = scaled % master_hz;
                let pending = rem * 2 > master_hz;
                let visible_from = k + if pending { 2 } else { 1 };
                self.apu.cpu_write_port_timed(idx, val, visible_from);
                self.apu_wake = 0;
            }
            0x2180 => {
                self.wram[(self.wmadd & 0x1FFFF) as usize] = val;
                self.wmadd = (self.wmadd + 1) & 0x1FFFF;
            }
            0x2181 => self.wmadd = (self.wmadd & 0x1FF00) | val as u32,
            0x2182 => self.wmadd = (self.wmadd & 0x100FF) | ((val as u32) << 8),
            0x2183 => self.wmadd = (self.wmadd & 0x0FFFF) | (((val & 1) as u32) << 16),
            0x4016 => self.write_joypad_strobe(val),
            0x4200 => {
                let enable_nmi = val & 0x80 != 0;
                let auto_read = val & 0x01 != 0;
                if self.joypad_enable != auto_read {
                    self.process_auto_joypad();
                    if self.auto_read_clock_start <= self.master_cycles
                        && self.master_cycles - self.auto_read_clock_start < 256
                    {
                        self.set_auto_read_strobe(auto_read);
                    }
                }
                self.joypad_enable = auto_read;
                self.irq_h_enable = val & 0x10 != 0;
                self.irq_v_enable = val & 0x20 != 0;
                self.irq_enabled = self.irq_h_enable || self.irq_v_enable;
                if !self.irq_enabled {
                    self.set_irq_flag(false);
                }
                if self.nmi_flag && enable_nmi && !self.nmi_enable {
                    // Activer NMI pendant VBlank déclenche un NMI immédiat
                    // (compteur de délai 2 comme Mesen).
                    self.nmi_flag_counter = 2;
                }
                self.nmi_enable = enable_nmi;
            }
            0x4201 => {
                self.process_auto_joypad();
                if (self.wrio & 0x80 != 0) && (val & 0x80 == 0) {
                    // Latch H/V à la retombée de WRIO.7 (utilisé par le
                    // SuperScope). GetCycle inclut les dots 323/327 à 6
                    // clocks master.
                    let cycle = Self::ppu_cycle_from_h_clock(self.current_h_clock());
                    self.ppu.latch_counters(cycle, self.v_line);
                }
                self.wrio = val;
            }
            0x4202 => self.mul_a = val,
            0x4203 => {
                self.mul_b = val;
                // Le multiplicateur matériel réutilise l'ALU division :
                // une multiplication écrase RDDIV ($4214/15) avec WRMPYB
                // (octet bas) et 0 en octet haut (fullsnes/MesenCE).
                self.rddiv = val as u16;
                self.rdmpy = self.mul_a as u16 * val as u16;
            }
            0x4204 => self.div_dividend = (self.div_dividend & 0xFF00) | val as u16,
            0x4205 => self.div_dividend = (self.div_dividend & 0x00FF) | ((val as u16) << 8),
            0x4206 => {
                self.div_divisor = val;
                if val == 0 {
                    self.rddiv = 0xFFFF;
                    self.rdmpy = self.div_dividend;
                } else {
                    self.rddiv = self.div_dividend / val as u16;
                    self.rdmpy = self.div_dividend % val as u16;
                }
            }
            0x4207 => {
                self.htime = (self.htime & 0x0100) | val as u16;
                let hc = self.current_h_clock();
                self.update_irq_level(hc);
            }
            0x4208 => {
                self.htime = (self.htime & 0xFF) | (((val & 1) as u16) << 8);
                let hc = self.current_h_clock();
                self.update_irq_level(hc);
            }
            0x4209 => {
                self.vtime = (self.vtime & 0x0100) | val as u16;
                let hc = self.current_h_clock();
                self.update_irq_level(hc);
            }
            0x420A => {
                self.vtime = (self.vtime & 0xFF) | (((val & 1) as u16) << 8);
                let hc = self.current_h_clock();
                self.update_irq_level(hc);
            }
            0x420B => {
                self.dma_active |= val;
                if val != 0 {
                    self.dma_pending = true;
                    self.dma_start_delay = true;
                }
            }
            0x420C => {
                self.hdma_enable = val;
            }
            0x420D => self.memsel = val & 1 != 0,
            0x4300..=0x437F => {
                let off = (addr - 0x4300) as usize;
                let ch = off >> 4;
                let reg = off & 0x0F;
                match reg {
                    // $43xC-$43xE non implémentés : écriture ignorée.
                    0x0C..=0x0E => {}
                    // $43xF est un miroir de $43xB.
                    0x0F => self.dma_regs[ch * 16 + 0x0B] = val,
                    _ => {
                        self.dma_regs[off] = val;
                        match reg {
                            0x00 => {
                                self.hdma[ch].indirect = val & 0x40 != 0;
                            }
                            0x04 => {
                                self.hdma[ch].table_bank = val;
                            }
                            0x05 => {
                                self.hdma[ch].transfer_size =
                                    (self.hdma[ch].transfer_size & 0xFF00) | val as u16;
                            }
                            0x06 => {
                                self.hdma[ch].transfer_size =
                                    (self.hdma[ch].transfer_size & 0x00FF) | ((val as u16) << 8);
                            }
                            0x07 => {
                                self.hdma[ch].indirect_bank = val;
                            }
                            0x08 => {
                                self.hdma[ch].table_addr =
                                    (self.hdma[ch].table_addr & 0xFF00) | val as u16;
                            }
                            0x09 => {
                                self.hdma[ch].table_addr =
                                    (self.hdma[ch].table_addr & 0x00FF) | ((val as u16) << 8);
                            }
                            0x0A => {
                                self.hdma[ch].line_counter_and_repeat = val;
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // ----------------------------------------------------------- mémoire

    fn read_byte(&mut self, addr: u32) -> u8 {
        let addr = addr & 0x00FF_FFFF;
        if let Some(value) = self.cheats.game_genie_value(addr) {
            return value;
        }
        let bank = (addr >> 16) as u8;
        let off = addr as u16;
        if let Some(port) = self.cart.dsp1_port(bank, off) {
            if let Some(dsp) = &mut self.necdsp {
                dsp.run_until(self.master_cycles, self.region.master_clock_hz());
                return match port {
                    Dsp1Port::Data => dsp.read_data(),
                    Dsp1Port::Status => dsp.read_status(),
                };
            }
            return match (self.dsp1.as_mut(), port) {
                (Some(dsp1), Dsp1Port::Data) => dsp1.read_data(),
                (Some(dsp1), Dsp1Port::Status) => dsp1.read_status(),
                // Incohérence cartouche/bus : fail-closed (jamais de ROM/SRAM
                // détournée à la place du port DSP).
                (None, _) => 0x80,
            };
        }
        if let Some(sa1) = &mut self.sa1
            && let Some(v) = sa1.snes_read(addr, self.open_bus, &self.cart.rom, &mut self.sram)
        {
            return v;
        }
        match bank {
            0x7E => self.wram[off as usize],
            0x7F => self.wram[0x10000 + off as usize],
            0x00..=0x3F | 0x80..=0xBF => {
                if off < 0x2000 {
                    self.wram[(off & 0x1FFF) as usize]
                } else if off < 0x6000 {
                    self.io_read(off)
                } else if let Some(o) = self.cart.sram_offset(bank, off) {
                    self.sram[o]
                } else if off >= 0x8000 {
                    match self.cart.rom_offset(bank, off) {
                        Some(o) => self.cart.rom[o],
                        None => self.open_bus,
                    }
                } else {
                    self.open_bus
                }
            }
            0x40..=0x7D | 0xC0..=0xFF => {
                if let Some(o) = self.cart.sram_offset(bank, off) {
                    self.sram[o]
                } else if let Some(o) = self.cart.rom_offset(bank, off) {
                    self.cart.rom[o]
                } else {
                    self.open_bus
                }
            }
        }
    }

    fn write_byte(&mut self, addr: u32, value: u8) {
        let addr = addr & 0x00FF_FFFF;
        let bank = (addr >> 16) as u8;
        let off = addr as u16;
        if let Some(port) = self.cart.dsp1_port(bank, off) {
            // SR est en lecture seule ; seul DR accepte les octets hôte.
            if port == Dsp1Port::Data {
                if let Some(dsp) = &mut self.necdsp {
                    dsp.run_until(self.master_cycles, self.region.master_clock_hz());
                    dsp.write_data(value);
                }
                if let Some(dsp1) = &mut self.dsp1 {
                    dsp1.write_data(value);
                }
            }
            return;
        }
        if let Some(sa1) = &mut self.sa1
            && sa1.snes_write(addr, value, &self.cart.rom, &mut self.sram)
        {
            self.sa1_changed();
            if bank & 0x40 == 0 && matches!(off, 0x2220..=0x2223) {
                self.recomp_exit = true;
                self.recomp_attention = true;
            }
            return;
        }
        match bank {
            0x7E => self.wram[off as usize] = value,
            0x7F => self.wram[0x10000 + off as usize] = value,
            0x00..=0x3F | 0x80..=0xBF => {
                if off < 0x2000 {
                    self.wram[(off & 0x1FFF) as usize] = value;
                } else if off < 0x6000 {
                    self.io_write(off, value);
                } else if let Some(o) = self.cart.sram_offset(bank, off) {
                    if self.sram[o] != value {
                        self.sram[o] = value;
                        self.sram_dirty = true;
                    }
                }
            }
            0x40..=0x7D | 0xC0..=0xFF => {
                if let Some(o) = self.cart.sram_offset(bank, off) {
                    if self.sram[o] != value {
                        self.sram[o] = value;
                        self.sram_dirty = true;
                    }
                }
            }
        }
    }

    fn access_cost(&self, addr: u32) -> u32 {
        let addr = addr & 0x00FF_FFFF;
        let bank = (addr >> 16) as u8;
        let off = addr as u16;
        if bank == 0x7E || bank == 0x7F {
            return 8;
        }
        let group = (bank >> 6) & 3;
        if group == 1 {
            return 8;
        }
        if group == 3 {
            return if self.memsel { 6 } else { 8 };
        }
        // Banques $00-$3F (group 0) et $80-$BF (group 2).
        let page = (off >> 8) as u8;
        if page <= 0x1F {
            8
        } else if page <= 0x3F {
            6
        } else if page == 0x40 || page == 0x41 {
            12
        } else if page <= 0x5F {
            6
        } else if page <= 0x7F || group == 0 {
            8
        } else if self.memsel {
            6
        } else {
            8
        }
    }
}

impl CpuBus for Bus {
    fn cpu_read(&mut self, addr: u32) -> u8 {
        // Modèle Mesen (SnesCpu::Read + SnesMemoryManager::Read) :
        // SetCpuSpeed, ProcessCpuCycle (DMA/HDMA + échantillonnage IRQ/NMI),
        // puis (cost-4) clocks avant l'effet de lecture et 4 clocks après.
        let cost = self.access_cost(addr);
        self.cycle_cost = cost;
        self.cpu_speed = cost as u8;
        self.cpu_cycle_start();
        if cost > 4 {
            self.advance_master(cost - 4);
        }
        self.sa1_access(addr);
        self.access_advanced = true;
        let v = self.read_byte(addr);
        // Seuls les handlers hors registres CPU ($4200-$5FFF) mettent à jour
        // l'open bus (comme Mesen : registerHandlerA ne l'écrase pas).
        let a = addr & 0x00FF_FFFF;
        let bank = (a >> 16) as u8;
        let off = a as u16;
        let low_bank = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
        if !(low_bank && (0x4000..0x5000).contains(&off)) {
            self.open_bus = v;
        }
        self.advance_master(4);
        v
    }

    fn cpu_write(&mut self, addr: u32, value: u8) {
        // Modèle Mesen : l'écriture consomme la totalité du coût d'accès avant
        // l'effet du registre. Contrairement aux lectures (hors registres CPU
        // $4000-$4FFF), une écriture CPU ne met pas à jour l'open bus.
        let cost = self.access_cost(addr);
        self.cycle_cost = cost;
        self.cpu_speed = cost as u8;
        self.cpu_cycle_start();
        self.advance_master(cost);
        self.sa1_access(addr);
        self.access_advanced = true;
        self.write_byte(addr, value);
    }

    fn cpu_idle_or_read(&mut self, addr: u32) -> Option<u8> {
        if self.idle_or_read_pending() {
            Some(self.cpu_read(addr))
        } else {
            None
        }
    }

    fn cpu_cycle(&mut self, cycles: u32) {
        if self.access_advanced {
            self.access_advanced = false;
            self.cycle_cost = 6;
            return;
        }
        self.cycle_cost = 6;
        self.cpu_speed = 6;
        self.cpu_cycle_start();
        self.advance_master(cycles * 6);
    }

    fn cpu_set_i_flag(&mut self, masked: bool) {
        self.cpu_i_flag = masked;
    }

    fn cpu_peek(&mut self, addr: u32) -> u8 {
        self.read_byte(addr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::Mapping;

    fn test_cart(mapping: Mapping, sram_code: u8) -> Cartridge {
        let mut rom = vec![0u8; 0x10000];
        match mapping {
            Mapping::LoRom | Mapping::ExLoRom | Mapping::LoRomSatellaview => {
                let h = &mut rom[0x7FC0..0x8000];
                h[0x15] = if mapping == Mapping::ExLoRom {
                    0x22
                } else {
                    0x20
                };
                h[0x16] = 0x02;
                h[0x17] = 0x05;
                h[0x18] = sram_code;
                h[0x19] = 0x01;
                let checksum: u16 = 0x1234;
                h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
                h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
                h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
            }
            Mapping::Sa1 => unreachable!("voir sa1::tests"),
            Mapping::HiRom | Mapping::ExHiRom => {
                let h = &mut rom[0xFFC0..0x10000];
                h[0x15] = if mapping == Mapping::ExHiRom {
                    0x25
                } else {
                    0x21
                };
                h[0x17] = 0x05;
                h[0x18] = sram_code;
                h[0x19] = 0x02;
                let checksum: u16 = 0xBEEF;
                h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
                h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
                h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
            }
        }
        rom[0] = 0x11;
        rom[0x7FFF] = 0x22;
        rom[0x8000] = 0x33;
        rom[0xFFFF] = 0x44;
        Cartridge::from_bytes(rom).unwrap()
    }

    #[test]
    fn wram_banks_and_low_mirror() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.cpu_write(0x7E1234, 0xAB);
        assert_eq!(bus.cpu_read(0x7E1234), 0xAB);
        bus.cpu_write(0x001234, 0xCD);
        assert_eq!(bus.cpu_read(0x7E1234), 0xCD);
        bus.cpu_write(0x7F0000, 0xEF);
        assert_eq!(bus.cpu_read(0x7F0000), 0xEF);
        bus.cpu_write(0x000000, 0x5E);
        assert_eq!(bus.cpu_read(0x7E0000), 0x5E);
    }

    #[test]
    fn lorom_rom_read_only() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        assert_eq!(bus.cpu_read(0x008000), 0x11);
        assert_eq!(bus.cpu_read(0x00FFFF), 0x22);
        assert_eq!(bus.cpu_read(0x018000), 0x33);
        assert_eq!(bus.cpu_read(0x01FFFF), 0x44);
        bus.cpu_write(0x008000, 0x99);
        assert_eq!(bus.cpu_read(0x008000), 0x11);
    }

    #[test]
    fn hirom_rom_read() {
        let mut bus = Bus::new(test_cart(Mapping::HiRom, 0), Region::Ntsc);
        assert_eq!(bus.cpu_read(0x008000), 0x33);
        assert_eq!(bus.cpu_read(0x00FFFF), 0x44);
        assert_eq!(bus.cpu_read(0x400000), 0x11);
        assert_eq!(bus.cpu_read(0x407FFF), 0x22);
    }

    #[test]
    fn sram_read_write() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 1), Region::Ntsc);
        assert_eq!(bus.sram.len(), 2048);
        assert!(!bus.take_sram_dirty());
        bus.cpu_write(0x700123, 0x5A);
        assert_eq!(bus.cpu_read(0x700123), 0x5A);
        assert_eq!(bus.cpu_read(0x700923), 0x5A);
        assert!(bus.take_sram_dirty());
        assert!(!bus.take_sram_dirty());
        // Réécrire la même valeur ne salit pas la SRAM.
        bus.cpu_write(0x400123, 0x5A);
        assert!(!bus.take_sram_dirty());
    }

    #[test]
    fn sram_load_copies_prefix_and_clears_dirty() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 1), Region::Ntsc);
        bus.sram_dirty = true;
        bus.load_sram(&[0x11, 0x22, 0x33]);
        assert_eq!(&bus.sram()[..4], &[0x11, 0x22, 0x33, 0x00]);
        assert!(!bus.take_sram_dirty());
        assert!(bus.cart.has_battery());
    }

    #[test]
    fn multiply_and_divide() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.cpu_write(0x4202, 0x12);
        bus.cpu_write(0x4203, 0x34);
        assert_eq!(bus.cpu_read(0x4216), 0xA8);
        assert_eq!(bus.cpu_read(0x4217), 0x03);

        bus.cpu_write(0x4204, 0x34);
        bus.cpu_write(0x4205, 0x12);
        bus.cpu_write(0x4206, 0x56);
        assert_eq!(bus.cpu_read(0x4214), 0x36);
        assert_eq!(bus.cpu_read(0x4215), 0x00);
        assert_eq!(bus.cpu_read(0x4216), 0x10);
        assert_eq!(bus.cpu_read(0x4217), 0x00);

        bus.cpu_write(0x4204, 0x34);
        bus.cpu_write(0x4205, 0x12);
        bus.cpu_write(0x4206, 0x00);
        assert_eq!(bus.cpu_read(0x4214), 0xFF);
        assert_eq!(bus.cpu_read(0x4215), 0xFF);
        assert_eq!(bus.cpu_read(0x4216), 0x34);
        assert_eq!(bus.cpu_read(0x4217), 0x12);
    }

    #[test]
    fn wmdata_port() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.cpu_write(0x2181, 0x00);
        bus.cpu_write(0x2182, 0x50);
        bus.cpu_write(0x2183, 0x00);
        bus.cpu_write(0x2180, 0x77);
        bus.cpu_write(0x2180, 0x88);
        assert_eq!(bus.cpu_read(0x7E5000), 0x77);
        assert_eq!(bus.cpu_read(0x7E5001), 0x88);
        bus.cpu_write(0x2181, 0x00);
        bus.cpu_write(0x2182, 0x50);
        assert_eq!(bus.cpu_read(0x2180), 0x77);
        assert_eq!(bus.cpu_read(0x2180), 0x88);
    }

    #[test]
    fn vblank_and_nmi_timing() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.cpu_write(0x4200, 0x80);
        assert!(!bus.vblank);
        let mut guard = 0;
        while !bus.nmi_flag && guard < 300_000 {
            bus.advance_master(2);
            guard += 1;
        }
        assert!(bus.vblank);
        assert_eq!(bus.frames, 1);
        assert!(bus.nmi_flag);
        // Le front NMI est armé à hClock=6 (SetNmiFlag(1)) puis détecté au
        // cycle CPU suivant.
        while bus.nmi_flag_counter == 0 {
            bus.advance_master(2);
        }
        let _ = bus.cpu_read(0x4212);
        assert!(bus.take_need_nmi());
        let v = bus.cpu_read(0x4210);
        assert_eq!(v & 0x80, 0x80);
        assert_eq!(bus.cpu_read(0x4210) & 0x80, 0x00);
        assert_eq!(bus.cpu_read(0x4212) & 0x80, 0x80);
    }

    #[test]
    fn enabling_nmi_during_vblank_triggers_nmi() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Pal);
        let mut guard = 0;
        while !bus.nmi_flag && guard < 400_000 {
            bus.advance_master(2);
            guard += 1;
        }
        assert!(bus.vblank);
        assert!(bus.nmi_flag);
        assert!(!bus.take_need_nmi());
        bus.cpu_write(0x4200, 0x80);
        // Compteur de délai 2 (Mesen SetNmiFlag(2)).
        assert!(!bus.take_need_nmi());
        let _ = bus.cpu_read(0x4212);
        assert!(!bus.take_need_nmi());
        let _ = bus.cpu_read(0x4212);
        assert!(bus.take_need_nmi());
    }

    /// L'avance d'un bloc et le réveil différé de l'APU doivent donner le même
    /// état que la progression de 2 clocks en 2 clocks.
    #[test]
    fn avance_par_bloc_identique_au_pas_a_pas() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as u32
        };
        let timing = |b: &Bus| {
            (
                (b.master_cycles, b.v_line, b.h_dot, b.dot_phase),
                (b.hcounter, b.vcounter, b.need_irq, b.nmi_flag_counter),
                (b.irq_level, b.irq_flag, b.irq_source, b.nmi_flag),
                (b.hdma_pending, b.hdma_init_pending, b.refresh_done),
                b.apu.cycles,
            )
        };
        let state = |b: &Bus| {
            let mut w = StateWriter::new();
            b.write_state(&mut w);
            w.into_bytes()
        };
        for region in [Region::Ntsc, Region::Pal] {
            let mut fast = Bus::new(test_cart(Mapping::LoRom, 0), region);
            let mut slow = Bus::new(test_cart(Mapping::LoRom, 0), region);
            let (mut irqs, mut blocks) = (0, 0);
            for step in 0..60_000 {
                if rnd() % 40 == 0 {
                    let (reg, val) = match rnd() % 8 {
                        0 | 1 => (0x4200, rnd() as u8 & 0xB0),
                        2 => (0x4207, rnd() as u8),
                        3 => (0x4208, (rnd() % 8 == 0) as u8),
                        4 => (0x4209, (u32::from(fast.v_line) + rnd() % 3) as u8),
                        5 => (0x420A, (fast.v_line >> 8) as u8),
                        6 => (0x2140 + (rnd() % 4), rnd() as u8),
                        _ => (0x2100 + (rnd() % 0x34), rnd() as u8),
                    };
                    fast.write_byte(reg, val);
                    slow.write_byte(reg, val);
                }
                let delta = 2 * (1 + rnd() % 8);
                if fast.advance_quiet(delta) {
                    blocks += 1;
                } else {
                    fast.advance_stepwise(delta);
                }
                fast.run_apu();
                slow.advance_stepwise(delta);
                slow.apu_wake = 0;
                slow.run_apu();
                assert_eq!(timing(&fast), timing(&slow), "étape {step}");
                irqs += usize::from(fast.irq_source);
                if step % 10_000 == 0 {
                    assert!(state(&fast) == state(&slow), "état, étape {step}");
                }
            }
            assert!(blocks > 30_000, "trop peu d'avances par bloc : {blocks}");
            assert!(irqs > 20, "aucune IRQ exercée");
        }
    }

    #[test]
    fn cpu_access_costs() {
        let bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        // WRAM 8 clocks, MMIO 6, joypad 12, ROM lent 8, ROM rapide 6.
        assert_eq!(bus.access_cost(0x7E0000), 8);
        assert_eq!(bus.access_cost(0x004200), 6);
        assert_eq!(bus.access_cost(0x004016), 12);
        assert_eq!(bus.access_cost(0x008000), 8);
        assert_eq!(bus.access_cost(0x808000), 8);
    }
    #[test]
    fn hblank_flag_timing() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Pal);
        bus.open_bus = 0;
        for (dot, expect) in [
            (0u16, 0x40u8),
            (1, 0),
            (134, 0),
            (274, 0),
            (275, 0x40),
            (340, 0x40),
        ] {
            bus.h_dot = dot;
            let v = bus.io_read(0x4212);
            assert_eq!(v & 0x40, expect, "dot {dot}");
        }
    }

    #[test]
    fn nmi_flag_cleared_at_end_of_vblank_and_on_read() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.nmi_enable = true;
        bus.v_line = 225;
        bus.h_dot = 0;
        bus.dot_phase = 0;
        bus.nmi_flag = false;
        let mut guard = 0;
        while !bus.nmi_flag && guard < 1000 {
            bus.advance_master(2);
            guard += 1;
        }
        assert!(bus.nmi_flag);
        while bus.nmi_flag_counter == 0 {
            bus.advance_master(2);
        }
        // Lecture $4210 acquitte le drapeau.
        let v = bus.cpu_read(0x4210);
        assert_eq!(v & 0x80, 0x80);
        assert!(!bus.nmi_flag);
        assert!(bus.take_need_nmi());
        // Réactiver NMI pendant le VBlank après acquittement ne redéclenche rien.
        bus.cpu_write(0x4200, 0x00);
        bus.cpu_write(0x4200, 0x80);
        let _ = bus.cpu_read(0x4212);
        assert!(!bus.take_need_nmi());
        // Le drapeau est aussi effacé automatiquement au début de la ligne 0.
        bus.nmi_flag = true;
        bus.v_line = 0;
        bus.h_dot = 0;
        bus.dot_phase = 0;
        bus.advance_master(4);
        assert!(!bus.nmi_flag);
    }

    #[test]
    fn joypad_auto_read_word_layout_matches_hardware() {
        // Bits matériels attendus pour le mot $4219:$4218 (B=15, Y=14,
        // Select=13, Start=12, Up=11, Down=10, Left=9, Right=8, A=7, X=6,
        // L=5, R=4 ; bits 3..0 = 0).
        assert_eq!(auto_joy_word(0x0001), 0x8000); // B
        assert_eq!(auto_joy_word(0x0002), 0x4000); // Y
        assert_eq!(auto_joy_word(0x0004), 0x2000); // Select
        assert_eq!(auto_joy_word(0x0008), 0x1000); // Start
        assert_eq!(auto_joy_word(0x0010), 0x0800); // Up
        assert_eq!(auto_joy_word(0x0020), 0x0400); // Down
        assert_eq!(auto_joy_word(0x0040), 0x0200); // Left
        assert_eq!(auto_joy_word(0x0080), 0x0100); // Right
        assert_eq!(auto_joy_word(0x0100), 0x0080); // A
        assert_eq!(auto_joy_word(0x0200), 0x0040); // X
        assert_eq!(auto_joy_word(0x0400), 0x0020); // L
        assert_eq!(auto_joy_word(0x0800), 0x0010); // R
        assert_eq!(auto_joy_word(0x0FFF), 0xFFF0);
        assert_eq!(auto_joy_word(0xF000), 0x0000);
    }

    #[test]
    fn joypad_auto_read_timing_busy_and_registers() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.joypad1 = 0x0001; // B -> $4219 bit7
        bus.joypad2 = 0x0100; // A -> $4218 bit7
        bus.io_write(0x4200, 0x01);
        bus.master_cycles = 1000;
        bus.schedule_auto_joypad_read();
        let start = bus.auto_read_clock_start;
        assert!(start >= 1000);

        // À l'étape 1 (strobe + actif), le bit busy de $4212 est à 1.
        bus.master_cycles = start + 128;
        assert_eq!(bus.io_read(0x4212) & 0x01, 0x01);
        // Fin de l'auto-lecture : busy retombe, registres $4218-$421F mis à jour.
        bus.master_cycles = start + 34 * 128;
        assert_eq!(bus.io_read(0x4212) & 0x01, 0x00);
        assert_eq!(bus.io_read(0x4218), 0x00);
        assert_eq!(bus.io_read(0x4219), 0x80);
        assert_eq!(bus.io_read(0x421A), 0x80);
        assert_eq!(bus.io_read(0x421B), 0x00);
        assert_eq!(&bus.controller_data[2..], &[0, 0]);
    }

    #[test]
    fn joypad_manual_serial_read_and_strobe() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.open_bus = 0;
        let mask = 0x0A05u16; // B, Select, X, L (bits 0,2,9,11)
        bus.joypad1 = mask;
        // Strobe haut puis retombée : capture du rapport courant.
        bus.io_write(0x4016, 0x01);
        assert_eq!(bus.io_read(0x4016) & 0x01, 0x01); // B maintenu tant que strobe=1
        assert_eq!(bus.io_read(0x4016) & 0x01, 0x01);
        bus.io_write(0x4016, 0x00);
        let mut bits = 0u32;
        for i in 0..16 {
            let b = (bus.io_read(0x4016) & 0x01) as u32;
            bits |= b << i;
        }
        assert_eq!(bits as u16, mask); // 12 boutons puis 4 zéros
        assert_eq!(bus.io_read(0x4016) & 0x01, 0x01); // lectures suivantes = 1
        bus.io_write(0x4201, 0x80);
        assert_eq!(bus.io_read(0x4213), 0x80);
    }

    #[test]
    fn dma_timing_matches_mesen_alignment_pads() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        // Évite refresh/rendu : on positionne un état de ligne simple.
        bus.v_line = 5;
        bus.h_dot = 40;
        bus.refresh_done = true;
        bus.ppu.inidisp = 0x80;
        for (start, expected) in [(2000u64, 40u64), (2002, 32)] {
            bus.master_cycles = start;
            bus.dma_regs.fill(0);
            let base = 0usize;
            bus.dma_regs[base] = 0x00; // mode 0, inc
            bus.dma_regs[base + 1] = 0x04; // OAMDATA
            bus.dma_regs[base + 2] = 0x00;
            bus.dma_regs[base + 3] = 0x80;
            bus.dma_regs[base + 4] = 0x00;
            bus.dma_regs[base + 5] = 1;
            bus.dma_regs[base + 6] = 0;
            bus.hdma[base / 16].transfer_size = 1;
            bus.dma_active = 1;
            bus.dma_pending = true;
            bus.dma_start_delay = false;
            bus.cpu_speed = 8;
            bus.process_pending_transfers();
            assert_eq!(bus.master_cycles - start, expected, "start {start}");
        }
    }

    #[test]
    fn short_scanline_parity_and_interlace() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.v_line = 240;
        bus.ppu.setini = 0;
        bus.odd_frame = false;
        assert_eq!(bus.current_line_dots(), 341);
        bus.odd_frame = true;
        assert_eq!(bus.current_line_dots(), 340);
        bus.ppu.setini = 1; // interlace : pas de ligne raccourcie
        assert_eq!(bus.current_line_dots(), 341);
    }
    #[test]
    fn reset_preserves_port_device_configuration() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.set_port_device(0, InputDevice::Mouse);
        bus.set_port_device(1, InputDevice::Multitap);
        bus.set_multitap_joypad(1, 2, 0x0123);
        bus.reset_machine();
        assert_eq!(bus.input_devices[0], InputDevice::Mouse);
        assert_eq!(bus.input_devices[1], InputDevice::Multitap);
        assert_eq!(bus.multitap_masks[1][2], 0x0123);
        assert_eq!(bus.wrio, 0xFF, "WRIO revient à sa valeur d'allumage");
    }

    #[test]
    fn mouse_protocol_and_sensitivity() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.set_port_device(0, InputDevice::Mouse);
        bus.set_mouse_state(0, true, false, 10, -5);
        bus.open_bus = 0;
        bus.io_write(0x4016, 0x01);
        bus.io_write(0x4016, 0x00); // front descendant : capture du rapport
        let mut word = 0u32;
        for _ in 0..32 {
            let bit = (bus.io_read(0x4016) & 0x01) as u32;
            word = (word << 1) | bit;
        }
        // 0x00 (octet 1) ; 0x41 (sensi 0 + bouton gauche) ; 0x85 (-dy + flag) ; 0x0A (dx)
        assert_eq!(word, 0x0041_850A);
        assert_eq!(bus.io_read(0x4016) & 0x01, 0x01);
    }

    #[test]
    fn multitap_protocol_selects_pairs_via_wrio() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.set_port_device(0, InputDevice::Multitap);
        bus.set_multitap_joypad(0, 0, 0x0001); // B
        bus.set_multitap_joypad(0, 1, 0x0002); // Y (premier bit 0)
        bus.set_multitap_joypad(0, 2, 0x0001); // B
        bus.set_multitap_joypad(0, 3, 0x0001); // B
        bus.open_bus = 0;
        bus.io_write(0x4201, 0x00); // sélectionne les sous-ports 2/3
        bus.io_write(0x4016, 0x01);
        // Strobe haut : le multitap renvoie 0x02 (bit1 à 1, bit0 à 0).
        assert_eq!(bus.io_read(0x4016) & 0x03, 0x02);
        bus.io_write(0x4016, 0x00);
        // WRIO bit6 = 0 : sous-ports 2/3 (les deux ont B=1).
        assert_eq!(bus.io_read(0x4016) & 0x03, 0x03);
        // WRIO bit6 = 1 : sous-ports 0/1 (slot0 B=1 en bit0, slot1 B=0 en bit1).
        bus.io_write(0x4201, 0x40);
        assert_eq!(bus.io_read(0x4016) & 0x03, 0x01);
        bus.io_write(0x4017, 0x00); // pas de périphérique sur le port 1
        assert_eq!(bus.io_read(0x4017) & 0x03, 0x00);
    }

    #[test]
    fn superscope_signature_and_buttons() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.set_port_device(0, InputDevice::SuperScope);
        bus.set_superscope_state(
            0,
            SuperScopeInput {
                x: 100,
                y: 80,
                fire: true,
                cursor: true,
                turbo: false,
                pause: false,
            },
        );
        bus.open_bus = 0;
        bus.io_write(0x4016, 0x01);
        bus.io_write(0x4016, 0x00);
        let mut value = 0u16;
        for i in 0..16 {
            let bit = (bus.io_read(0x4016) & 0x01) as u16;
            value |= bit << i;
        }
        // bits 0..3 = fire/cursor/turbo/pause, bit6 offscreen=0, signature 0xFF00.
        assert_eq!(value & 0xFF0F, 0xFF03);
    }

    #[test]
    fn game_genie_overrides_cpu_read_without_touching_rom() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.cart.rom[0] = 0xAA;
        bus.cart.rom[1] = 0xBB;
        // Sans triche : lecture ROM normale (LoROM banque $80 offset $8000).
        assert_eq!(bus.cpu_read(0x80_8000), 0xAA);
        let mut cheats = CheatSet::new();
        cheats.add_spec("gg:046D-4DDD").unwrap(); // $42 @ $80:8000
        bus.cheats = cheats;
        assert_eq!(bus.cpu_read(0x80_8000), 0x42);
        // Adresse exacte uniquement ; miroir $00:8000 non intercepté.
        assert_eq!(bus.cpu_read(0x80_8001), 0xBB);
        assert_eq!(bus.cpu_read(0x00_8000), 0xAA);
        // La ROM n'est jamais modifiée.
        assert_eq!(bus.cart.rom[0], 0xAA);
        // Reset : la triche survit.
        bus.reset_machine();
        assert_eq!(bus.cpu_read(0x80_8000), 0x42);
    }

    #[test]
    fn par_cheat_writes_at_frame_boundary_and_survives_reset() {
        // Programme minimal : écrit 0 dans $7E0010 puis attend.
        let mut rom = vec![0u8; 0x8000];
        let code = [
            0xA9, 0x00, // LDA #$00
            0x8F, 0x10, 0x00, 0x7E, // STA $7E0010
            0xCB, // WAI
        ];
        rom[..code.len()].copy_from_slice(&code);
        let h = &mut rom[0x7FC0..0x8000];
        h[0x15] = 0x20;
        h[0x17] = 0x05;
        h[0x19] = 0x01;
        let checksum: u16 = 0x1234;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        let cart = Cartridge::from_bytes(rom).unwrap();
        let mut snes = crate::Snes::new(cart, None);
        let mut cheats = CheatSet::new();
        cheats.add_spec("par:7E001063").unwrap();
        snes.bus.cheats = cheats;
        snes.reset();
        assert_eq!(snes.bus.wram[0x10], 0x63, "PAR appliqué au reset");
        snes.step(); // LDA #$00
        snes.step(); // STA $7E0010 : le jeu écrase la valeur
        assert_eq!(snes.bus.wram[0x10], 0x00);
        // Avance jusqu'au début de la trame suivante : PAR réappliqué.
        let mut guard = 0;
        while snes.frames() < 2 && guard < 500_000 {
            snes.step();
            guard += 1;
        }
        assert!(snes.frames() >= 2);
        assert_eq!(snes.bus.wram[0x10], 0x63);
        // Le code Game Genie peut aussi cibler une lecture ROM.
        let mut gg = CheatSet::new();
        gg.add_spec("gg:046D-4DDD").unwrap();
        snes.bus.cheats.extend(gg).unwrap();
        assert_eq!(snes.bus.cpu_read(0x80_8000), 0x42);
        // Save state / load state : triches de session conservées et PAR
        // réappliqué immédiatement après la reprise.
        let state = snes.save_state().unwrap();
        snes.bus.wram[0x10] = 0;
        snes.load_state(&state).unwrap();
        assert_eq!(snes.bus.wram[0x10], 0x63);
        assert_eq!(snes.bus.cpu_read(0x80_8000), 0x42);
    }

    #[derive(Clone, Copy)]
    enum DspTestBoard {
        LoRomSmall,
        LoRomLarge,
        HiRom,
    }

    fn dsp1_cart(board: DspTestBoard) -> Cartridge {
        match board {
            DspTestBoard::LoRomSmall | DspTestBoard::LoRomLarge => {
                let size = if matches!(board, DspTestBoard::LoRomLarge) {
                    0x20_0000
                } else {
                    0x10000
                };
                let mut rom = vec![0u8; size];
                rom[0] = 0x11;
                let h = &mut rom[0x7FC0..0x8000];
                h[..12].copy_from_slice(b"DSP1 BUS    ");
                h[0x15] = 0x20;
                h[0x16] = 0x03; // ROM + DSP
                h[0x17] = 0x05;
                h[0x19] = 0x01;
                let checksum: u16 = 0x1234;
                h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
                h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
                h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
                Cartridge::from_bytes(rom).unwrap()
            }
            DspTestBoard::HiRom => {
                let mut rom = vec![0u8; 0x10000];
                rom[0x8000] = 0x22;
                let h = &mut rom[0xFFC0..0x10000];
                h[..12].copy_from_slice(b"DSP1 HIBUS  ");
                h[0x15] = 0x21;
                h[0x16] = 0x03;
                h[0x17] = 0x05;
                h[0x19] = 0x01;
                let checksum: u16 = 0x4321;
                h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
                h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
                h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
                Cartridge::from_bytes(rom).unwrap()
            }
        }
    }

    fn dsp1_write_words(bus: &mut Bus, base: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            bus.cpu_write(base + i as u32, b);
        }
    }

    fn dsp1_read_bytes(bus: &mut Bus, base: u32, count: usize) -> Vec<u8> {
        (0..count).map(|i| bus.cpu_read(base + i as u32)).collect()
    }

    #[test]
    fn dsp1_lorom_small_ports_protocol_and_status() {
        let mut bus = Bus::new(dsp1_cart(DspTestBoard::LoRomSmall), Region::Ntsc);
        assert!(bus.dsp1.is_some());
        // Statut prêt (bit7) dans la fenêtre SR et son miroir $A0.
        assert_eq!(bus.cpu_read(0x20_C000), 0x84);
        assert_eq!(bus.cpu_read(0x20_FFFF), 0x84);
        assert_eq!(bus.cpu_read(0xA0_C123), 0x84);
        // SR en lecture seule : une écriture n'altère pas le statut.
        bus.cpu_write(0x20_C000, 0x00);
        assert_eq!(bus.cpu_read(0x20_C000), 0x84);

        // Commande 0x00 (multiply) : 0x4000 * 0x4000 = 0x2000.
        dsp1_write_words(&mut bus, 0x20_8000, &[0x00, 0x00, 0x40, 0x00, 0x40]);
        // Écritures/lectures à des offsets différents dans DR : même port.
        assert_eq!(dsp1_read_bytes(&mut bus, 0x20_8123, 2), vec![0x00, 0x20]);
        assert_eq!(bus.cpu_read(0x20_BFFF), 0x80, "sentinelle de fin");
        assert_eq!(
            bus.dsp1.as_ref().unwrap().phase(),
            crate::dsp1::Dsp1Phase::Idle
        );

        // Commande 0x04 (triangle) via le miroir $B0 : 0x0000, 0x7FFF.
        // Sortie sin=0, cos=0x7FFE -> octets 00 00 FE 7F.
        dsp1_write_words(&mut bus, 0xB0_9000, &[0x04, 0x00, 0x00, 0xFF, 0x7F]);
        assert_eq!(
            dsp1_read_bytes(&mut bus, 0xB0_9000, 4),
            vec![0x00, 0x00, 0xFE, 0x7F]
        );
        assert_eq!(bus.cpu_read(0xB0_9000), 0x80);
        // La ROM hors fenêtre DSP (banque $00) reste lisible normalement.
        assert_eq!(bus.cpu_read(0x00_8000), 0x11);
        assert_eq!(bus.cpu_read(0x00_C000), 0x00);
    }

    #[test]
    fn dsp1_hirom_and_lorom_large_windows() {
        // HiROM : DR $00-$1F:$6000-$6FFF, SR $7000-$7FFF (miroirs $80-$9F).
        let mut hi = Bus::new(dsp1_cart(DspTestBoard::HiRom), Region::Ntsc);
        assert_eq!(hi.cpu_read(0x00_7000), 0x84);
        assert_eq!(hi.cpu_read(0x80_7FFF), 0x84);
        dsp1_write_words(&mut hi, 0x00_6000, &[0x00, 0x00, 0x40, 0x00, 0x40]);
        assert_eq!(dsp1_read_bytes(&mut hi, 0x00_6000, 2), vec![0x00, 0x20]);
        assert_eq!(hi.cpu_read(0x80_6000), 0x80);
        // ROM HiROM hors fenêtre intacte.
        assert_eq!(hi.cpu_read(0x40_8000), 0x22);
        assert_eq!(hi.cpu_read(0x00_8000), 0x22);

        // LoROM 2 Mio : DR $60-$6F:$0000-$3FFF, SR $4000-$7FFF.
        let mut large = Bus::new(dsp1_cart(DspTestBoard::LoRomLarge), Region::Ntsc);
        assert_eq!(large.cpu_read(0x60_4000), 0x84);
        assert_eq!(large.cpu_read(0xE0_7FFF), 0x84);
        dsp1_write_words(&mut large, 0x60_0000, &[0x00, 0x00, 0x40, 0x00, 0x40]);
        assert_eq!(dsp1_read_bytes(&mut large, 0x60_0000, 2), vec![0x00, 0x20]);
        assert_eq!(large.cpu_read(0xE0_0000), 0x80);
        // ROM LoROM 2 Mio hors fenêtre : banque $00:$8000 -> offset 0.
        assert_eq!(large.cpu_read(0x00_8000), 0x11);
    }

    #[test]
    fn dsp1_reset_abandons_the_transaction() {
        let mut bus = Bus::new(dsp1_cart(DspTestBoard::LoRomSmall), Region::Ntsc);
        dsp1_write_words(&mut bus, 0x20_8000, &[0x00, 0x12]);
        assert_eq!(bus.cpu_read(0x20_C000), 0x90, "octet haut attendu");
        bus.reset_machine();
        assert_eq!(bus.cpu_read(0x20_C000), 0x84);
        assert_eq!(bus.cpu_read(0x20_8000), 0x80);
        dsp1_write_words(&mut bus, 0x20_8000, &[0x00, 0x00, 0x40, 0x00, 0x40]);
        assert_eq!(dsp1_read_bytes(&mut bus, 0x20_8000, 2), vec![0x00, 0x20]);
    }

    #[test]
    fn non_dsp_cartridge_has_no_dsp1_and_keeps_lorom_mirrors() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        assert!(bus.dsp1.is_none());
        // Banque $20 hors DSP reste un miroir ROM LoROM normal (offset 0).
        assert_eq!(bus.cpu_read(0x20_8000), 0x11);
        assert_eq!(bus.cpu_read(0x20_C000), 0x00);
        // Reset/lectures inchangés, aucun port DSP créé.
        bus.reset_machine();
        assert!(bus.dsp1.is_none());
    }

    #[test]
    fn open_bus_cpu_writes_and_read_handler_rules() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.open_bus = 0x5A;
        // Les écritures CPU ne modifient jamais l'open bus (MesenCE).
        bus.cpu_write(0x7E0000, 0xCC);
        assert_eq!(bus.open_bus, 0x5A);
        bus.cpu_write(0x008000, 0x33); // ROM ignorée
        assert_eq!(bus.open_bus, 0x5A);
        bus.cpu_write(0x2100, 0x80);
        assert_eq!(bus.open_bus, 0x5A);
        bus.cpu_write(0x4201, 0x80);
        assert_eq!(bus.open_bus, 0x5A);
        bus.cpu_write(0x430F, 0x12);
        assert_eq!(bus.open_bus, 0x5A);

        // Les lectures hors registres CPU ($4000-$4FFF) mettent à jour
        // l'open bus (WRAM, miroir WRAM, ROM, port B/PPU/APU).
        bus.wram[0x10] = 0x44;
        assert_eq!(bus.cpu_read(0x7E0010), 0x44);
        assert_eq!(bus.open_bus, 0x44);
        bus.wram[0x11] = 0x45;
        assert_eq!(bus.cpu_read(0x0011), 0x45);
        assert_eq!(bus.open_bus, 0x45);
        assert_eq!(bus.cpu_read(0x008000), 0x11);
        assert_eq!(bus.open_bus, 0x11);
        bus.wmadd = 0;
        bus.wram[0] = 0x99;
        assert_eq!(bus.cpu_read(0x2180), 0x99);
        assert_eq!(bus.open_bus, 0x99);
        let apu_port = bus.cpu_read(0x2140);
        assert_eq!(bus.open_bus, apu_port);

        // Les lectures du handler A ($4000-$4FFF : joypads, CPU, DMA) ne
        // mettent pas à jour l'open bus externe.
        for (addr, value) in [
            (0x4016u32, 0x10u8),
            (0x4017, 0x20),
            (0x4210, 0x30),
            (0x4211, 0x40),
            (0x4212, 0x50),
            (0x4213, 0x60),
            (0x4214, 0x70),
            (0x4217, 0x80),
            (0x4300, 0x90),
        ] {
            bus.open_bus = value;
            let _ = bus.cpu_read(addr);
            assert_eq!(bus.open_bus, value, "adresse ${addr:06X}");
        }
    }

    #[test]
    fn open_bus_unused_io_bits_and_write_only_registers() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.set_port_device(0, InputDevice::None);
        bus.set_port_device(1, InputDevice::None);

        // $4210 : bit1 (révision CPU) toujours à 1, bits6-4 open bus, bit0=0.
        bus.open_bus = 0xFF;
        bus.nmi_flag = false;
        assert_eq!(bus.io_read(0x4210), 0x02 | 0x70);
        bus.v_line = 10;
        bus.frame_vblank_start = 225;
        bus.nmi_flag = true;
        assert_eq!(bus.io_read(0x4210), 0x80 | 0x02 | 0x70);

        // $4211 : bit7 IRQ, bits6-0 open bus ; acquittement différé par need_irq.
        bus.open_bus = 0xFF;
        bus.irq_flag = false;
        bus.need_irq = 0;
        assert_eq!(bus.io_read(0x4211), 0x7F);
        bus.irq_enabled = true;
        bus.irq_flag = true;
        bus.irq_source = true;
        bus.need_irq = 3;
        assert_eq!(bus.io_read(0x4211), 0xFF);
        assert!(bus.irq_flag);
        bus.need_irq = 0;
        assert_eq!(bus.io_read(0x4211), 0xFF);
        assert!(!bus.irq_flag);

        // $4212 : bits VBlank/HBlank, bit0 busy, bits5-1 open bus.
        bus.open_bus = 0xFF;
        bus.auto_read_disabled = true;
        bus.auto_read_clock_start = 0;
        bus.auto_read_active = false;
        bus.v_line = 10;
        bus.frame_vblank_start = 225;
        bus.h_dot = 1;
        bus.dot_phase = 0; // hClock=4 : pas HBlank
        assert_eq!(bus.io_read(0x4212), 0x3E);
        bus.v_line = 225;
        bus.h_dot = 0;
        bus.dot_phase = 0; // hClock=0 : HBlank
        bus.auto_read_active = true;
        assert_eq!(bus.io_read(0x4212), 0x80 | 0x40 | 0x3E | 0x01);

        // $4016 : bits7-2 open bus, bits1-0 (aucun périphérique) = 0.
        // $4017 : bits7-5 open bus, bits4-2 forcés à 1, bits1-0 = 0.
        bus.open_bus = 0xFF;
        assert_eq!(bus.io_read(0x4016), 0xFC);
        assert_eq!(bus.io_read(0x4017), 0xFC);
        bus.open_bus = 0x00;
        assert_eq!(bus.io_read(0x4016), 0x00);
        assert_eq!(bus.io_read(0x4017), 0x1C);

        // $2181-$2183 sont en écriture seule : les lectures renvoient l'open bus.
        bus.open_bus = 0xA5;
        bus.cpu_write(0x2181, 0x34);
        bus.cpu_write(0x2182, 0x12);
        bus.cpu_write(0x2183, 0x01);
        assert_eq!(bus.wmadd, 0x11234);
        assert_eq!(bus.cpu_read(0x2181), 0xA5);
        assert_eq!(bus.cpu_read(0x2182), 0xA5);
        assert_eq!(bus.cpu_read(0x2183), 0xA5);

        // $4202-$420A en écriture seule (mul/div/timers) : open bus en lecture.
        bus.open_bus = 0x5A;
        bus.cpu_write(0x4202, 0x12);
        bus.cpu_write(0x4203, 0x34);
        bus.cpu_write(0x4207, 0x77);
        bus.cpu_write(0x4208, 0x01);
        bus.cpu_write(0x4209, 0x88);
        bus.cpu_write(0x420A, 0x01);
        for addr in [
            0x4202u32, 0x4203, 0x4204, 0x4205, 0x4206, 0x4207, 0x4208, 0x4209, 0x420A,
        ] {
            assert_eq!(bus.cpu_read(addr), 0x5A, "adresse ${addr:06X}");
            assert_eq!(bus.open_bus, 0x5A);
        }
        // $4214-$4217 restent lisibles (résultats ALU) sans toucher l'open bus.
        bus.open_bus = 0x66;
        assert_eq!(bus.cpu_read(0x4216), 0xA8); // 0x12 * 0x34 low
        assert_eq!(bus.cpu_read(0x4217), 0x03);
        assert_eq!(bus.cpu_read(0x4214), 0x34); // RDDIVL = WRMPYB
        assert_eq!(bus.cpu_read(0x4215), 0x00);
        assert_eq!(bus.open_bus, 0x66);
        // WRIO/RDIO $4213 valeur d'allumage 0xFF.
        assert_eq!(bus.cpu_read(0x4213), 0xFF);
    }

    #[test]
    fn dma_registers_mirrors_and_open_bus() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.open_bus = 0x5A;
        bus.cpu_write(0x430B, 0x3C);
        assert_eq!(bus.cpu_read(0x430B), 0x3C);
        assert_eq!(bus.cpu_read(0x430F), 0x3C);
        bus.cpu_write(0x430F, 0xC3);
        assert_eq!(bus.cpu_read(0x430B), 0xC3);
        assert_eq!(bus.cpu_read(0x430F), 0xC3);

        // $43xC-$43xE non implémentés : écritures ignorées, lectures open bus.
        bus.open_bus = 0x77;
        for addr in [0x430Cu32, 0x430D, 0x430E, 0x431C, 0x431D, 0x431E] {
            assert_eq!(bus.cpu_read(addr), 0x77, "adresse ${addr:06X}");
            bus.cpu_write(addr, 0x12);
            assert_eq!(bus.cpu_read(addr), 0x77, "adresse ${addr:06X}");
        }
        // Les lectures DMA (handler A) ne modifient pas l'open bus.
        assert_eq!(bus.open_bus, 0x77);
    }

    #[test]
    fn dma_hdma_read_write_open_bus_and_bus_a_exclusions() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.v_line = 5;
        bus.h_dot = 40;
        bus.refresh_done = true;
        bus.ppu.inidisp = 0x80;
        bus.ppu.oam[0] = 0x42;
        bus.ppu.oam_internal = 0;

        // Lecture Bus A d'un registre Bus B ($21xx) : open bus, pas d'effet.
        bus.open_bus = 0x5A;
        assert_eq!(bus.dma_read(0x00_2138, true), 0x5A);
        assert_eq!(bus.ppu.oam_internal, 0);
        assert_eq!(bus.open_bus, 0x5A);
        // Lecture Bus B réelle : valeur lue et open bus mis à jour.
        assert_eq!(bus.dma_read(0x00_2138, false), 0x42);
        assert_eq!(bus.ppu.oam_internal, 1);
        assert_eq!(bus.open_bus, 0x42);
        // Lecture des registres du contrôleur DMA via DMA : open bus.
        bus.open_bus = 0x33;
        assert_eq!(bus.dma_read(0x00_420B, true), 0x33);
        assert_eq!(bus.dma_read(0x00_437F, false), 0x33);
        assert_eq!(bus.open_bus, 0x33);

        // Écriture Bus A vers Bus B ($21xx) : ignorée mais open bus mis à jour.
        bus.ppu.cgadd = 3;
        bus.dma_write(0x00_2121, 0x07, true);
        assert_eq!(bus.ppu.cgadd, 3);
        assert_eq!(bus.open_bus, 0x07);
        // Écriture Bus B réelle : effet + open bus mis à jour.
        bus.dma_write(0x00_2121, 0x09, false);
        assert_eq!(bus.ppu.cgadd, 9);
        assert_eq!(bus.open_bus, 0x09);
        // Écriture d'un registre DMA via DMA : ignorée, open bus mis à jour.
        bus.dma_pending = false;
        bus.dma_write(0x00_420B, 0x01, false);
        assert!(!bus.dma_pending);
        assert_eq!(bus.open_bus, 0x01);

        // Transfert DMA réel (ROM -> CGDATA) : l'open bus reflète le dernier
        // octet transféré, et la valeur atteint le PPU.
        bus.cart.rom[0x1000] = 0x7E;
        bus.cpu_write(0x4300, 0x00);
        bus.cpu_write(0x4301, 0x22); // CGDATA
        bus.cpu_write(0x4302, 0x00);
        bus.cpu_write(0x4303, 0x90);
        bus.cpu_write(0x4304, 0x00);
        bus.cpu_write(0x4305, 0x01);
        bus.cpu_write(0x4306, 0x00);
        bus.open_bus = 0x11;
        bus.cpu_write(0x420B, 0x01);
        assert_eq!(bus.open_bus, 0x11, "écriture CPU sans effet open bus");
        bus.dma_start_delay = false;
        let _ = bus.process_pending_transfers();
        assert_eq!(bus.ppu.cgram_latch, 0x7E);
        assert_eq!(bus.open_bus, 0x7E);

        // Lecture de table HDMA via ReadDma(forBusA=true) : met à jour
        // l'open bus et respecte l'exclusion des registres Bus B.
        let mut hdma = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        hdma.v_line = 5;
        hdma.h_dot = 40;
        hdma.refresh_done = true;
        hdma.cart.rom[0x1000] = 0x03;
        hdma.cpu_write(0x4300, 0x00);
        hdma.cpu_write(0x4301, 0x00);
        hdma.cpu_write(0x4302, 0x00);
        hdma.cpu_write(0x4303, 0x90);
        hdma.cpu_write(0x4304, 0x00);
        hdma.cpu_write(0x420C, 0x01);
        hdma.open_bus = 0x11;
        let _ = hdma.init_hdma_channels();
        assert_eq!(hdma.open_bus, 0x03);

        // Table HDMA pointant sur $2138 via Bus A : aucun accès OAM, open bus
        // inchangé (la lecture renvoie l'open bus courant).
        let mut hdma = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        hdma.v_line = 5;
        hdma.h_dot = 40;
        hdma.refresh_done = true;
        hdma.ppu.inidisp = 0x80;
        hdma.ppu.oam_internal = 0;
        hdma.cpu_write(0x4300, 0x00);
        hdma.cpu_write(0x4301, 0x00);
        hdma.cpu_write(0x4302, 0x38);
        hdma.cpu_write(0x4303, 0x21);
        hdma.cpu_write(0x4304, 0x00);
        hdma.cpu_write(0x420C, 0x01);
        hdma.open_bus = 0x44;
        let _ = hdma.init_hdma_channels();
        assert_eq!(hdma.open_bus, 0x44);
        assert_eq!(hdma.ppu.oam_internal, 0);
    }

    #[test]
    fn open_bus_ppu_internal_mirrors_and_latch_registers() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.ppu.inidisp = 0x80;
        bus.ppu.oam[0] = 0x9C;
        bus.ppu.oam_internal = 0;
        bus.open_bus = 0x55;
        assert_eq!(bus.cpu_read(0x2138), 0x9C);
        assert_eq!(bus.ppu.ppu1_open_bus, 0x9C);
        assert_eq!(bus.open_bus, 0x9C);
        // Lire la ROM change l'open bus externe, pas l'open bus PPU1.
        assert_eq!(bus.cpu_read(0x008000), 0x11);
        assert_eq!(bus.open_bus, 0x11);
        assert_eq!(bus.ppu.ppu1_open_bus, 0x9C);
        assert_eq!(bus.cpu_read(0x2104), 0x9C);
        assert_eq!(bus.open_bus, 0x9C);
        bus.open_bus = 0x55;
        assert_eq!(bus.cpu_read(0x2100), 0x55);

        // $2134-$2136 : produit Mode 7 signé calculé à la lecture + PPU1 OB.
        bus.ppu.m7[0] = 0x4000;
        bus.ppu.m7[1] = 0x4000; // (0x4000 * (0x4000 >> 8)) = 0x100000
        assert_eq!(bus.cpu_read(0x2134), 0x00);
        assert_eq!(bus.ppu.ppu1_open_bus, 0x00);
        assert_eq!(bus.cpu_read(0x2135), 0x00);
        assert_eq!(bus.cpu_read(0x2136), 0x10);
        assert_eq!(bus.ppu.ppu1_open_bus, 0x10);
        let _ = bus.cpu_read(0x008000);
        assert_eq!(bus.cpu_read(0x2104), 0x10);

        // STAT77 / STAT78 via le bus : mise à jour de l'open bus externe et
        // des latches internes.
        bus.ppu.time_over = false;
        bus.ppu.range_over = true;
        bus.ppu.ppu1_open_bus = 0x10;
        assert_eq!(bus.cpu_read(0x213E), 0x51);
        assert_eq!(bus.ppu.ppu1_open_bus, 0x51);
        assert_eq!(bus.open_bus, 0x51);

        bus.wrio = 0x00;
        bus.ppu.field = true;
        bus.ppu.slhv_latch = true;
        bus.ppu.ppu2_open_bus = 0x20;
        let v = bus.cpu_read(0x213F);
        assert_eq!(v, 0x80 | 0x40 | 0x20 | 0x03);
        assert_eq!(bus.ppu.ppu2_open_bus, v);
        assert_eq!(bus.open_bus, v);
        assert!(bus.ppu.slhv_latch, "latch conservé si WRIO.7=0");
        bus.wrio = 0x80;
        let v = bus.cpu_read(0x213F);
        assert_eq!(v & 0x40, 0x40);
        assert!(!bus.ppu.slhv_latch, "latch acquitté si WRIO.7=1");
    }

    #[test]
    fn slhv_latch_only_when_wrio7_and_uses_get_cycle() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        // Valeur d'allumage WRIO = 0xFF (bit7=1) : SLHV peut verrouiller.
        assert_eq!(bus.wrio, 0xFF);
        assert_eq!(bus.io_read(0x4213), 0xFF);
        bus.ppu.ophct = 0;
        bus.ppu.opvct = 0;
        bus.ppu.slhv_latch = false;
        bus.open_bus = 0x99;
        bus.v_line = 123;
        bus.h_dot = 324;
        bus.dot_phase = 0; // hClock=1296 -> GetCycle = (1296-2)>>2 = 323
        bus.wrio = 0x00;
        assert_eq!(bus.io_read(0x2137), 0x99);
        assert!(!bus.ppu.slhv_latch);
        assert_eq!(bus.ppu.ophct, 0);
        assert_eq!(bus.ppu.opvct, 0);

        bus.wrio = 0x80;
        assert_eq!(bus.io_read(0x2137), 0x99);
        assert!(bus.ppu.slhv_latch);
        assert_eq!(bus.ppu.ophct, 323);
        assert_eq!(bus.ppu.opvct, 123);
        // Lecture des compteurs : bas puis haut (avec open bus PPU2 bits7-1).
        bus.ppu.ppu2_open_bus = 0;
        let h_lo = bus.io_read(0x213C);
        let h_hi = bus.io_read(0x213C);
        assert_eq!(h_lo, 0x43);
        assert_eq!((u16::from(h_hi & 1) << 8) | u16::from(h_lo), 323);
        let v_lo = bus.io_read(0x213D);
        let v_hi = bus.io_read(0x213D);
        assert_eq!(v_lo, 123);
        assert_eq!((u16::from(v_hi & 1) << 8) | u16::from(v_lo), 123);

        // Latch par retombée de WRIO.7 ($4201) avec GetCycle courant.
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.v_line = 77;
        bus.h_dot = 50;
        bus.dot_phase = 0; // hClock=200 -> cycle=50
        bus.wrio = 0x80;
        bus.io_write(0x4201, 0x7F);
        assert!(bus.ppu.slhv_latch);
        assert_eq!(bus.ppu.ophct, 50);
        assert_eq!(bus.ppu.opvct, 77);
        // Front montant : pas de latch.
        bus.ppu.ophct = 0;
        bus.ppu.opvct = 0;
        bus.ppu.slhv_latch = false;
        bus.v_line = 88;
        bus.h_dot = 100;
        bus.wrio = 0x00;
        bus.io_write(0x4201, 0x80);
        assert!(!bus.ppu.slhv_latch);
        assert_eq!(bus.ppu.ophct, 0);
        assert_eq!(bus.ppu.opvct, 0);
    }

    #[test]
    fn cgram_oam_vram_ports_through_bus() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.ppu.inidisp = 0x80;
        // Écriture CGRAM via $2121/$2122 puis lecture via $213B (bas/haut).
        bus.cpu_write(0x2121, 0x05);
        bus.cpu_write(0x2122, 0x34);
        bus.cpu_write(0x2122, 0x92);
        assert_eq!(bus.ppu.cgram[5], 0x1234);
        bus.cpu_write(0x2121, 0x05);
        assert_eq!(bus.cpu_read(0x213B), 0x34);
        assert_eq!(bus.cpu_read(0x213B), 0x12);
        assert_eq!(bus.ppu.cgadd, 6);

        // VRAM : écriture d'un mot via $2118/$2119 (VMAIN.7=1 : incrément
        // sur le second octet) puis prélecture $2116/$2117 et lecture
        // $2139/$213A.
        bus.cpu_write(0x2115, 0x80);
        bus.cpu_write(0x2116, 0x00);
        bus.cpu_write(0x2117, 0x03);
        bus.cpu_write(0x2118, 0xCD);
        bus.cpu_write(0x2119, 0xAB);
        assert_eq!(bus.ppu.vram[0x300], 0xABCD);
        assert_eq!(bus.ppu.vmadd, 0x301);
        bus.cpu_write(0x2116, 0x00);
        bus.cpu_write(0x2117, 0x03);
        assert_eq!(bus.cpu_read(0x2139), 0xCD);
        assert_eq!(bus.cpu_read(0x213A), 0xAB);
    }
}

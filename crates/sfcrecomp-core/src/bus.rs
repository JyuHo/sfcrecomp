//! Bus mémoire et sous-système matériel de la SNES.
//!
//! Jalon M2 : WRAM 128 Ko + miroirs, ROM LoROM/HiROM, SRAM, open bus,
//! registres I/O, PPU complet (`ppu::Ppu`), DMA/HDMA, timers/IRQ H/V, NMI et
//! VBlank réels, lecture auto des joypads, timing master-clock avec vitesses
//! d'accès CPU variables (6/8/12 clocks) et pause DRAM refresh.

use crate::Region;
use crate::apu::Apu;
use crate::cartridge::Cartridge;
use crate::cpu::CpuBus;
use crate::ppu::Ppu;

const WRAM_SIZE: usize = 0x20000;

#[derive(Debug, Clone, Copy, Default)]
struct HdmaChannel {
    active: bool,
    write_this_line: bool,
    repeat: bool,
    line_counter: u16,
    table_addr: u16,
    table_bank: u8,
    indirect: bool,
    indirect_addr: u16,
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

/// Bus mémoire, PPU et contrôleurs matériels de la SNES.
pub struct Bus {
    pub cart: Cartridge,
    pub ppu: Ppu,
    pub wram: Box<[u8; WRAM_SIZE]>,
    pub sram: Vec<u8>,
    pub open_bus: u8,

    // I/O divers.
    pub apu: Apu,
    pub dma_regs: [u8; 0x80],
    pub dma_enable: u8,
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
    auto_joy: [u8; 8],

    // Interruptions.
    pub nmi_enable: bool,
    pub nmi_flag: bool,
    pending_nmi: bool,
    pub irq_flag: bool,
    pub irq_line: bool,
    irq_mode: u8,
    irq_match_prev: bool,

    // Timing vidéo / master clock.
    pub region: Region,
    pub master_cycles: u64,
    pub frames: u64,
    pub v_line: u16,
    pub h_dot: u16,
    dot_phase: u8,
    refresh_done: bool,
    odd_frame: bool,
    pub vblank: bool,
    total_lines: u16,
    frame_visible_lines: u16,
    frame_vblank_start: u16,

    // CPU access timing.
    cycle_cost: u32,

    // DMA/HDMA.
    hdma: [HdmaChannel; 8],
    dma_in_progress: bool,
    /// Banque programme courante du CPU (pour le coût de synchro DMA).
    pub cpu_pbr: u8,

    // Enregistrement optionnel des hashes de frames (harnais de comparaison).
    pub record_hashes: bool,
    pub frame_hashes: Vec<u64>,
}

impl Bus {
    pub fn new(cart: Cartridge, region: Region) -> Self {
        let sram_size = cart.sram_size();
        let ppu = Ppu::new(region);
        let (visible, vbstart, total) = geometry(region, false);
        let mut bus = Self {
            cart,
            ppu,
            wram: Box::new([0u8; WRAM_SIZE]),
            sram: vec![0u8; sram_size],
            open_bus: 0,
            apu: Apu::new(),
            dma_regs: [0; 0x80],
            dma_enable: 0,
            hdma_enable: 0,
            memsel: false,
            wrio: 0,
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
            auto_joy: [0; 8],
            nmi_enable: false,
            nmi_flag: false,
            pending_nmi: false,
            irq_flag: false,
            irq_line: false,
            irq_mode: 0,
            irq_match_prev: false,
            region,
            master_cycles: 0,
            frames: 0,
            v_line: 0,
            h_dot: 0,
            dot_phase: 0,
            refresh_done: false,
            odd_frame: false,
            vblank: false,
            total_lines: total,
            frame_visible_lines: visible,
            frame_vblank_start: vbstart,
            cycle_cost: 6,
            hdma: [HdmaChannel::default(); 8],
            dma_in_progress: false,
            cpu_pbr: 0,
            record_hashes: false,
            frame_hashes: Vec::new(),
        };
        bus.ppu.begin_frame(visible as usize, false);
        bus.reset_hdma();
        bus
    }

    pub fn region(&self) -> Region {
        self.region
    }

    pub fn visible_lines(&self) -> u16 {
        self.frame_visible_lines
    }

    /// Réinitialise l'état matériel (reset machine), hors carte/SRAM.
    pub fn reset_machine(&mut self) {
        self.ppu.reset();
        self.v_line = 0;
        self.h_dot = 0;
        self.dot_phase = 0;
        self.refresh_done = false;
        self.odd_frame = false;
        self.master_cycles = 0;
        self.frames = 0;
        self.vblank = false;
        self.nmi_enable = false;
        self.nmi_flag = false;
        self.pending_nmi = false;
        self.irq_flag = false;
        self.irq_line = false;
        self.irq_mode = 0;
        self.irq_match_prev = false;
        self.joypad_enable = false;
        self.auto_joy = [0; 8];
        self.memsel = false;
        self.dma_enable = 0;
        self.hdma_enable = 0;
        self.dma_regs.fill(0);
        self.hdma = [HdmaChannel::default(); 8];
        self.dma_in_progress = false;
        self.cpu_pbr = 0;
        self.cycle_cost = 6;
        self.apu.reset();
        self.frame_hashes.clear();
        let (visible, vbstart, total) = geometry(self.region, false);
        self.frame_visible_lines = visible;
        self.frame_vblank_start = vbstart;
        self.total_lines = total;
        self.ppu.begin_frame(visible as usize, false);
        // Alignement power-on CPU/PPU de Mesen : la première instruction CPU
        // démarre 192 clocks master après le début de la trame PPU (48 dots).
        self.advance_master(192);
    }

    pub fn take_pending_nmi(&mut self) -> bool {
        let p = self.pending_nmi;
        self.pending_nmi = false;
        p
    }

    pub fn pending_nmi(&self) -> bool {
        self.pending_nmi
    }

    /// Avance le temps de `cpu_cycles` cycles 65816 inactifs (WAI), au coût
    /// interne de 6 clocks master par cycle.
    pub fn idle_cpu_cycles(&mut self, cpu_cycles: u32) {
        self.advance_master(cpu_cycles * 6);
    }

    // ------------------------------------------------------ timing master

    /// Avance l'horloge master de `delta` clocks (PPU, HDMA, IRQ, VBlank…).
    pub fn advance_master(&mut self, mut delta: u32) {
        while delta > 0 {
            let need = 4 - self.dot_phase as u32;
            let step = delta.min(need);
            self.dot_phase += step as u8;
            self.master_cycles = self.master_cycles.wrapping_add(step as u64);
            delta -= step;
            if self.dot_phase == 4 {
                self.dot_phase = 0;
                self.process_dot();
                self.h_dot += 1;
                let line_dots = self.current_line_dots();
                if self.h_dot == line_dots {
                    self.h_dot = 0;
                    self.refresh_done = false;
                    self.end_of_line();
                }
                // Pause DRAM refresh : 40 clocks master au milieu de la ligne,
                // soit 10 dots non facturés au budget CPU.
                if self.h_dot == 134 && !self.refresh_done {
                    self.refresh_done = true;
                    for _ in 0..10 {
                        self.master_cycles = self.master_cycles.wrapping_add(4);
                        self.process_dot();
                        self.h_dot += 1;
                        if self.h_dot == self.current_line_dots() {
                            self.h_dot = 0;
                            self.refresh_done = false;
                            self.end_of_line();
                        }
                    }
                }
            }
        }
        self.run_apu();
    }

    /// Nombre de dots d'une ligne. Comme Mesen (et le matériel), la ligne 240
    /// des frames impaires sans entrelacement est raccourcie de 4 clocks master
    /// (340 dots au lieu de 341) : ceci aligne la grille PPU PAL sur Mesen.
    fn current_line_dots(&mut self) -> u16 {
        if self.v_line == 240 && self.odd_frame && (self.ppu.setini & 1) == 0 {
            340
        } else {
            341
        }
    }

    fn run_apu(&mut self) {
        let master_hz = match self.region {
            Region::Ntsc => 21_477_272u64,
            Region::Pal => 21_281_370u64,
        };
        let target = (self.master_cycles as u128 * 1_024_000u128 / master_hz as u128) as u64;
        self.apu.run_until(target);
    }

    fn process_dot(&mut self) {
        let v = self.v_line;
        let h = self.h_dot;

        // Rendu des pixels visibles : dots 21..=276 pour les lignes 1..=N
        // (un pixel x est prêt à l'instant hClock = 4*(x+22) comme Mesen ;
        // process_dot(h) s'exécute à la fin du dot h).
        if v >= 1 && v <= self.frame_visible_lines && (21..=276).contains(&h) {
            let row = (v - 1) as usize;
            if h == 21 {
                self.ppu.prepare_line(v, row);
            }
            let x = (h - 21) as usize;
            self.ppu.render_pixel(x, row);
        }

        // HDMA : juste après la partie active (dot 278).
        if h == 278 {
            self.run_hdma_line();
        }

        self.check_irq(v, h);
    }

    fn check_irq(&mut self, v: u16, h: u16) {
        let hit = match self.irq_mode {
            0 => false,
            1 => h == (self.htime & 0x1FF),
            2 => h == 0 && v == (self.vtime & 0x1FF),
            3 => h == (self.htime & 0x1FF) && v == (self.vtime & 0x1FF),
            _ => false,
        };
        if hit && !self.irq_match_prev {
            self.irq_flag = true;
            self.irq_line = true;
        }
        self.irq_match_prev = hit;
    }

    fn end_of_line(&mut self) {
        if self.v_line <= self.frame_visible_lines {
            self.ppu.finish_scanline(self.v_line);
        }
        let next = if self.v_line + 1 >= self.total_lines {
            0
        } else {
            self.v_line + 1
        };
        self.v_line = next;
        if next == 0 {
            self.begin_new_frame();
        }
        if next == self.frame_vblank_start {
            self.enter_vblank();
        }
    }

    fn begin_new_frame(&mut self) {
        self.odd_frame = !self.odd_frame;
        let overscan = self.ppu.setini & 0x04 != 0;
        let (visible, vbstart, total) = geometry(self.region, overscan);
        self.frame_visible_lines = visible;
        self.frame_vblank_start = vbstart;
        self.total_lines = total;
        if self.ppu.setini & 1 != 0 {
            self.ppu.field = !self.ppu.field;
        } else {
            self.ppu.field = false;
        }
        self.vblank = false;
        self.ppu.vblank = false;
        // RDNMI ($4210) bit7 est remis à 0 automatiquement en fin de VBlank.
        self.nmi_flag = false;
        self.ppu.begin_frame(visible as usize, overscan);
        self.reset_hdma();
    }

    fn enter_vblank(&mut self) {
        self.vblank = true;
        self.ppu.vblank = true;
        self.ppu.on_vblank_start();
        self.frames = self.frames.wrapping_add(1);
        if self.record_hashes {
            let h = self.ppu.frame_hash();
            self.frame_hashes.push(h);
        }
        self.nmi_flag = true;
        if self.nmi_enable {
            self.pending_nmi = true;
        }
        if self.joypad_enable {
            self.latch_joypads();
        }
    }

    fn latch_joypads(&mut self) {
        // $4218/$4219 = JOY1L/H, $421A/$421B = JOY2L/H, ports 3-4 à zéro.
        let j1 = auto_joy_word(self.joypad1);
        let j2 = auto_joy_word(self.joypad2);
        // Le transfert série auto (B,Y,Select,Start,Up,Down,Left,Right,A,X,L,R)
        // place le premier bit dans le bit 15 du mot 16 bits :
        //   $4219 (JOY1H) = B,Y,Select,Start,Up,Down,Left,Right
        //   $4218 (JOY1L) = A,X,L,R,0,0,0,0 (bits 7..4 = A,X,L,R ; 3..0 = 0)
        // (convention matérielle / Mesen : B=$8000, A=$0080, Down=$0400…).
        self.auto_joy[0] = (j1 & 0xFF) as u8;
        self.auto_joy[1] = (j1 >> 8) as u8;
        self.auto_joy[2] = (j2 & 0xFF) as u8;
        self.auto_joy[3] = (j2 >> 8) as u8;
        self.auto_joy[4..8].fill(0);
    }

    // -------------------------------------------------------------- HDMA

    fn reset_hdma(&mut self) {
        self.hdma = [HdmaChannel::default(); 8];
        for ch in 0..8 {
            if self.hdma_enable & (1 << ch) != 0 {
                self.init_hdma_channel(ch);
            }
        }
    }

    fn init_hdma_channel(&mut self, ch: usize) {
        let base = ch * 16;
        let dmap = self.dma_regs[base];
        let c = &mut self.hdma[ch];
        c.active = true;
        c.write_this_line = false;
        c.repeat = false;
        c.line_counter = 0;
        c.table_addr = self.dma_regs[base + 2] as u16 | ((self.dma_regs[base + 3] as u16) << 8);
        c.table_bank = self.dma_regs[base + 4];
        c.indirect = dmap & 0x40 != 0;
        c.indirect_bank = self.dma_regs[base + 7];
        c.indirect_addr = 0;
    }

    fn dma_a_read(&mut self, addr: u32) -> u8 {
        self.read_byte(addr)
    }

    fn run_hdma_line(&mut self) {
        for ch in 0..8 {
            if !self.hdma[ch].active {
                continue;
            }
            let base = ch * 16;
            let dmap = self.dma_regs[base];
            let bbad = self.dma_regs[base + 1];
            let pattern = dmap & 7;
            let len = pattern_len(pattern);

            if self.hdma[ch].line_counter == 0 {
                // Charge une nouvelle entrée de table.
                let bank = self.hdma[ch].table_bank as u32;
                let addr = self.hdma[ch].table_addr;
                let count = self.dma_a_read((bank << 16) | addr as u32);
                self.hdma[ch].table_addr = addr.wrapping_add(1);
                if count == 0 {
                    self.hdma[ch].active = false;
                    continue;
                }
                let repeat = count & 0x80 != 0;
                self.hdma[ch].repeat = repeat;
                if repeat {
                    self.hdma[ch].line_counter = (count & 0x7F) as u16;
                } else {
                    self.hdma[ch].line_counter = count as u16;
                }
                self.hdma[ch].write_this_line = true;
                if self.hdma[ch].indirect {
                    let lo_addr = self.hdma[ch].table_addr;
                    let lo = self.dma_a_read((bank << 16) | lo_addr as u32);
                    self.hdma[ch].table_addr = lo_addr.wrapping_add(1);
                    let hi_addr = self.hdma[ch].table_addr;
                    let hi = self.dma_a_read((bank << 16) | hi_addr as u32);
                    self.hdma[ch].table_addr = hi_addr.wrapping_add(1);
                    self.hdma[ch].indirect_addr = lo as u16 | ((hi as u16) << 8);
                    self.hdma[ch].indirect_bank = self.dma_regs[base + 7];
                }
            }

            if self.hdma[ch].active && self.hdma[ch].write_this_line {
                for i in 0..len {
                    let byte = if self.hdma[ch].indirect {
                        let a = self.hdma[ch].indirect_addr;
                        let bank = self.hdma[ch].indirect_bank as u32;
                        let v = self.dma_a_read((bank << 16) | a as u32);
                        self.hdma[ch].indirect_addr = a.wrapping_add(1);
                        v
                    } else {
                        let a = self.hdma[ch].table_addr;
                        let bank = self.hdma[ch].table_bank as u32;
                        let v = self.dma_a_read((bank << 16) | a as u32);
                        self.hdma[ch].table_addr = a.wrapping_add(1);
                        v
                    };
                    let off = pattern_offset(pattern, i);
                    let baddr = 0x2100 | (((bbad as u16) + off as u16) & 0xFF);
                    self.io_write(baddr, byte);
                }
                self.hdma[ch].line_counter = self.hdma[ch].line_counter.saturating_sub(1);
                if self.hdma[ch].line_counter == 0 || !self.hdma[ch].repeat {
                    self.hdma[ch].write_this_line = false;
                }
            } else if self.hdma[ch].active && self.hdma[ch].line_counter > 0 {
                self.hdma[ch].line_counter -= 1;
            }
        }
    }

    // --------------------------------------------------------------- DMA

    fn run_dma(&mut self, mask: u8) {
        if self.dma_in_progress || mask == 0 {
            return;
        }
        self.dma_in_progress = true;

        // Timing DMA Mesen : alignement sur multiple de 8 clocks master,
        // 8 clocks d'overhead global, 8 clocks par canal, 8 clocks par octet,
        // puis alignement sur un cycle CPU complet (6 FastROM, 8 sinon).
        let pad_start = 8 - (self.master_cycles & 7) as u32;
        self.advance_master(pad_start);
        self.advance_master(8);
        let mut dma_clock_counter = pad_start + 8;

        for ch in 0..8 {
            if mask & (1 << ch) == 0 {
                continue;
            }
            self.advance_master(8);
            dma_clock_counter = dma_clock_counter.wrapping_add(8);
            let base = ch * 16;
            let dmap = self.dma_regs[base];
            let bbad = self.dma_regs[base + 1];
            let mut a_low =
                self.dma_regs[base + 2] as u16 | ((self.dma_regs[base + 3] as u16) << 8);
            let a_bank = self.dma_regs[base + 4] as u32;
            let mut das = self.dma_regs[base + 5] as u16 | ((self.dma_regs[base + 6] as u16) << 8);
            let mut remaining: u32 = if das == 0 { 65536 } else { das as u32 };
            let pattern = dmap & 7;
            let len = pattern_len(pattern);
            let adjust = (dmap >> 3) & 3;
            let step: i32 = match adjust {
                0 => 1,
                2 => -1,
                _ => 0,
            };
            let b_to_a = dmap & 0x80 != 0;

            let mut i: u32 = 0;
            while remaining > 0 {
                let off = pattern_offset(pattern, (i as usize) % len);
                let baddr = (bbad as u16 + off as u16) & 0xFF;
                if b_to_a {
                    let v = self.io_read(0x2100 | baddr);
                    self.write_byte((a_bank << 16) | a_low as u32, v);
                } else {
                    let v = self.read_byte((a_bank << 16) | a_low as u32);
                    self.io_write(0x2100 | baddr, v);
                }
                self.advance_master(8);
                a_low = (a_low as i32 + step) as u16;
                remaining -= 1;
                i += 1;
            }
            dma_clock_counter = dma_clock_counter.wrapping_add(i * 8);
            das = 0;
            self.dma_regs[base + 2] = (a_low & 0xFF) as u8;
            self.dma_regs[base + 3] = (a_low >> 8) as u8;
            self.dma_regs[base + 5] = (das & 0xFF) as u8;
            self.dma_regs[base + 6] = (das >> 8) as u8;
        }

        let cpu_speed = if self.memsel && self.cpu_pbr >= 0x80 {
            6u32
        } else {
            8u32
        };
        let pad_end = cpu_speed - (dma_clock_counter % cpu_speed);
        self.advance_master(pad_end);
        self.dma_in_progress = false;
    }

    // ------------------------------------------------------------- I/O

    fn io_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x2100..=0x213F => {
                let reg = addr - 0x2100;
                if reg >= 0x34 {
                    if reg == 0x37 {
                        self.ppu.latch_counters(self.h_dot, self.v_line);
                    }
                    self.ppu.read_reg(reg, self.open_bus)
                } else {
                    self.open_bus
                }
            }
            0x2140..=0x217F => self.apu.cpu_read_port(((addr - 0x2140) & 3) as usize),
            0x2180 => {
                let v = self.wram[(self.wmadd & 0x1FFFF) as usize];
                self.wmadd = (self.wmadd + 1) & 0x1FFFF;
                v
            }
            0x2181 => (self.wmadd & 0xFF) as u8,
            0x2182 => ((self.wmadd >> 8) & 0xFF) as u8,
            0x2183 => ((self.wmadd >> 16) & 0x01) as u8,
            0x4016 | 0x4017 => 0,
            0x4210 => {
                let v = if self.nmi_flag { 0x82 } else { 0x02 };
                self.nmi_flag = false;
                self.pending_nmi = false;
                v
            }
            0x4211 => {
                let v = if self.irq_flag { 0x80 } else { 0x00 };
                self.irq_flag = false;
                self.irq_line = false;
                v
            }
            0x4212 => {
                // HVBJOY : bit7 = VBlank, bit6 = HBlank (0 pour H=1..274,
                // 1 sinon comme Mesen), bits 5..1 = open bus, bit0 = auto-
                // joypad busy (non implémenté : 0).
                let mut v = if self.vblank { 0x80 } else { 0x00 };
                if !(1..=274).contains(&self.h_dot) {
                    v |= 0x40;
                }
                v | (self.open_bus & 0x3E)
            }
            0x4214 => (self.rddiv & 0xFF) as u8,
            0x4215 => (self.rddiv >> 8) as u8,
            0x4216 => (self.rdmpy & 0xFF) as u8,
            0x4217 => (self.rdmpy >> 8) as u8,
            0x4218..=0x421F => self.auto_joy[(addr - 0x4218) as usize],
            0x4202 | 0x4203 => self.open_bus,
            0x4204..=0x4206 => self.open_bus,
            0x4207 => (self.htime & 0xFF) as u8,
            0x4208 => (self.htime >> 8) as u8,
            0x4209 => (self.vtime & 0xFF) as u8,
            0x420A => (self.vtime >> 8) as u8,
            0x4300..=0x437F => self.dma_regs[(addr - 0x4300) as usize],
            _ => self.open_bus,
        }
    }

    fn io_write(&mut self, addr: u16, val: u8) {
        match addr {
            0x2100..=0x213F => {
                self.ppu.write_reg(addr - 0x2100, val);
            }
            0x2140..=0x217F => {
                self.apu.cpu_write_port(((addr - 0x2140) & 3) as usize, val);
            }
            0x2180 => {
                self.wram[(self.wmadd & 0x1FFFF) as usize] = val;
                self.wmadd = (self.wmadd + 1) & 0x1FFFF;
            }
            0x2181 => self.wmadd = (self.wmadd & 0x1FF00) | val as u32,
            0x2182 => self.wmadd = (self.wmadd & 0x100FF) | ((val as u32) << 8),
            0x2183 => self.wmadd = (self.wmadd & 0x0FFFF) | (((val & 1) as u32) << 16),
            0x4016 => self.joypad_strobe = val,
            0x4200 => {
                let was = self.nmi_enable;
                self.nmi_enable = val & 0x80 != 0;
                self.joypad_enable = val & 0x01 != 0;
                self.irq_mode = (val >> 4) & 3;
                if self.irq_mode == 0 {
                    self.irq_match_prev = false;
                }
                // NMI sur front montant de (NMITIMEN.7 AND RDNMI.7) : le
                // drapeau RDNMI est remis à 0 par lecture de $4210 ou en fin
                // de VBlank, donc réactiver NMI après acquittement ne
                // redéclenche rien.
                if !was && self.nmi_enable && self.nmi_flag {
                    self.pending_nmi = true;
                }
                if !self.nmi_enable {
                    self.pending_nmi = false;
                }
            }
            0x4201 => self.wrio = val,
            0x4202 => self.mul_a = val,
            0x4203 => {
                self.mul_b = val;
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
            0x4207 => self.htime = (self.htime & 0xFF00) | val as u16,
            0x4208 => self.htime = (self.htime & 0x00FF) | ((val as u16) << 8),
            0x4209 => self.vtime = (self.vtime & 0xFF00) | val as u16,
            0x420A => self.vtime = (self.vtime & 0x00FF) | ((val as u16) << 8),
            0x420B => {
                self.dma_enable = val;
                self.run_dma(val);
            }
            0x420C => {
                let old = self.hdma_enable;
                self.hdma_enable = val;
                for ch in 0..8 {
                    let bit = 1 << ch;
                    if val & bit != 0 && old & bit == 0 {
                        self.init_hdma_channel(ch);
                    } else if val & bit == 0 {
                        self.hdma[ch].active = false;
                    }
                }
            }
            0x420D => self.memsel = val & 1 != 0,
            0x4300..=0x437F => {
                self.dma_regs[(addr - 0x4300) as usize] = val;
            }
            _ => {}
        }
    }

    // ----------------------------------------------------------- mémoire

    fn read_byte(&mut self, addr: u32) -> u8 {
        let addr = addr & 0x00FF_FFFF;
        let bank = (addr >> 16) as u8;
        let off = addr as u16;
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
        match bank {
            0x7E => self.wram[off as usize] = value,
            0x7F => self.wram[0x10000 + off as usize] = value,
            0x00..=0x3F | 0x80..=0xBF => {
                if off < 0x2000 {
                    self.wram[(off & 0x1FFF) as usize] = value;
                } else if off < 0x6000 {
                    self.io_write(off, value);
                } else if let Some(o) = self.cart.sram_offset(bank, off) {
                    self.sram[o] = value;
                }
            }
            0x40..=0x7D | 0xC0..=0xFF => {
                if let Some(o) = self.cart.sram_offset(bank, off) {
                    self.sram[o] = value;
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
        if bank <= 0x3F || (0x80..=0xBF).contains(&bank) {
            if off < 0x2000 {
                return 8;
            }
            if off < 0x6000 {
                if off == 0x4016 || off == 0x4017 {
                    return 12;
                }
                return 6;
            }
            if self.cart.sram_offset(bank, off).is_some() {
                return 8;
            }
            if off >= 0x8000 && self.cart.rom_offset(bank, off).is_some() {
                return self.rom_cost(bank);
            }
            return 6;
        }
        if self.cart.sram_offset(bank, off).is_some() {
            return 8;
        }
        if self.cart.rom_offset(bank, off).is_some() {
            return self.rom_cost(bank);
        }
        6
    }

    fn rom_cost(&self, bank: u8) -> u32 {
        if self.memsel && bank >= 0x80 { 6 } else { 8 }
    }
}

impl CpuBus for Bus {
    fn cpu_read(&mut self, addr: u32) -> u8 {
        self.cycle_cost = self.access_cost(addr);
        let v = self.read_byte(addr);
        self.open_bus = v;
        v
    }

    fn cpu_write(&mut self, addr: u32, value: u8) {
        self.cycle_cost = self.access_cost(addr);
        self.open_bus = value;
        self.write_byte(addr, value);
    }

    fn cpu_cycle(&mut self, cycles: u32) {
        let cost = self.cycle_cost;
        self.cycle_cost = 6;
        self.advance_master(cycles * cost);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::Mapping;

    fn test_cart(mapping: Mapping, sram_code: u8) -> Cartridge {
        let mut rom = vec![0u8; 0x10000];
        match mapping {
            Mapping::LoRom => {
                let h = &mut rom[0x7FC0..0x8000];
                h[0x15] = 0x20;
                h[0x16] = 0x02;
                h[0x17] = 0x05;
                h[0x18] = sram_code;
                h[0x19] = 0x01;
                let checksum: u16 = 0x1234;
                h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
                h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
                h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
            }
            Mapping::HiRom => {
                let h = &mut rom[0xFFC0..0x10000];
                h[0x15] = 0x21;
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
        bus.cpu_write(0x700123, 0x5A);
        assert_eq!(bus.cpu_read(0x700123), 0x5A);
        assert_eq!(bus.cpu_read(0x700923), 0x5A);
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
        while !bus.vblank && guard < 200_000 {
            bus.advance_master(600);
            guard += 1;
        }
        assert!(bus.vblank);
        assert_eq!(bus.frames, 1);
        assert!(bus.nmi_flag);
        assert!(bus.take_pending_nmi());
        let v = bus.cpu_read(0x4210);
        assert_eq!(v & 0x80, 0x80);
        assert_eq!(bus.cpu_read(0x4210) & 0x80, 0x00);
        assert_eq!(bus.cpu_read(0x4212) & 0x80, 0x80);
    }

    #[test]
    fn enabling_nmi_during_vblank_triggers_nmi() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Pal);
        let mut guard = 0;
        while !bus.vblank && guard < 400_000 {
            bus.advance_master(600);
            guard += 1;
        }
        assert!(bus.vblank);
        assert!(bus.nmi_flag);
        assert!(!bus.take_pending_nmi());
        bus.cpu_write(0x4200, 0x80);
        assert!(bus.take_pending_nmi());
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
        bus.enter_vblank();
        assert!(bus.nmi_flag);
        assert!(bus.take_pending_nmi());
        // Lecture $4210 acquitte le drapeau.
        let v = bus.cpu_read(0x4210);
        assert_eq!(v & 0x80, 0x80);
        assert!(!bus.nmi_flag);
        // Réactiver NMI pendant le VBlank après acquittement ne redéclenche rien.
        bus.cpu_write(0x4200, 0x80);
        assert!(!bus.nmi_flag);
        bus.cpu_write(0x4200, 0x00);
        bus.cpu_write(0x4200, 0x80);
        assert!(!bus.take_pending_nmi());
        // Le drapeau est aussi effacé automatiquement en fin de VBlank.
        bus.cpu_write(0x4200, 0x00);
        bus.begin_new_frame();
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

        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.joypad1 = 0x0001; // B -> $4219 bit7
        bus.joypad2 = 0x0100; // A -> $4218 bit7
        bus.latch_joypads();
        assert_eq!(bus.auto_joy[0], 0x00);
        assert_eq!(bus.auto_joy[1], 0x80);
        assert_eq!(bus.auto_joy[2], 0x80);
        assert_eq!(bus.auto_joy[3], 0x00);
        assert_eq!(&bus.auto_joy[4..8], &[0u8; 4]);
        bus.joypad1 = 0;
        bus.joypad2 = 0;
        bus.latch_joypads();
        assert_eq!(&bus.auto_joy, &[0u8; 8]);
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
            bus.run_dma(1);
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
}

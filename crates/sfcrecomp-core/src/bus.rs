//! Bus mémoire de la SNES.
//!
//! Jalon M1 : WRAM 128 Ko et miroirs, ROM LoROM/HiROM, SRAM, open bus,
//! registres I/O de base (multiplication/division, WMDATA/WMADD), ports APU et
//! registres PPU factices (stubs). La synchronisation fine avec un vrai PPU
//! (DMA/HDMA, timers, IRQ H/V, latches) arrive en M2.
//!
//! Ce module fournit aussi un stub de timing vidéo (VBlank/NMI périodique)
//! suffisant pour exécuter du code 65816 en headless d'ici M2.

use crate::Region;
use crate::cartridge::Cartridge;
use crate::cpu::CpuBus;

const WRAM_SIZE: usize = 0x20000;

/// Générateur de timing vidéo (stub M1, remplacé par le PPU en M2).
#[derive(Debug, Clone)]
struct VideoTiming {
    region: Region,
    total_lines: u32,
    visible_lines: u32,
    dots_per_line: u32,
    master_per_dot: u32,
    master_per_cpu: u32,
}

impl VideoTiming {
    fn new(region: Region) -> Self {
        let (total_lines, visible_lines) = match region {
            Region::Ntsc => (262, 224),
            // PAL : 312 lignes, 239 visibles.
            Region::Pal => (312, 239),
        };
        Self {
            region,
            total_lines,
            visible_lines,
            dots_per_line: 341,
            master_per_dot: 4,
            master_per_cpu: 6,
        }
    }

    fn frame_master(&self) -> u64 {
        self.total_lines as u64 * self.dots_per_line as u64 * self.master_per_dot as u64
    }

    fn vblank_at(&self, master: u64) -> bool {
        let m = master % self.frame_master();
        let dot_line = m / self.master_per_dot as u64;
        let line = dot_line / self.dots_per_line as u64;
        line >= self.visible_lines as u64 && line < self.total_lines as u64
    }
}

/// Bus mémoire et registres I/O de la SNES (état matériel possédé par `Snes`).
pub struct Bus {
    pub cart: Cartridge,
    pub wram: Box<[u8; WRAM_SIZE]>,
    pub sram: Vec<u8>,
    /// Dernière valeur lue/écrite sur le bus (comportement open bus).
    pub open_bus: u8,

    // Stubs matériels M1.
    pub ppu_regs: [u8; 0x40],
    pub apu_ports: [u8; 4],
    pub dma_regs: [u8; 0x80],
    pub dma_enable: u8,
    pub hdma_enable: u8,
    pub memsel: bool,
    pub wrio: u8,
    pub joypad_strobe: u8,
    pub wmadd: u32,

    // Multiplication / division.
    pub mul_a: u8,
    pub mul_b: u8,
    pub div_dividend: u16,
    pub div_divisor: u8,
    pub rddiv: u16,
    pub rdmpy: u16,

    // Timers H/V (registres stockés, IRQ en M2).
    pub htime: u16,
    pub vtime: u16,
    pub irq_flag: bool,

    // NMI / timing vidéo.
    pub nmi_enable: bool,
    pub nmi_flag: bool,
    pending_nmi: bool,
    pub vblank: bool,
    pub master_cycles: u64,
    pub frames: u64,
    timing: VideoTiming,
}

impl Bus {
    pub fn new(cart: Cartridge, region: Region) -> Self {
        let sram_size = cart.sram_size();
        let timing = VideoTiming::new(region);
        Self {
            cart,
            wram: Box::new([0u8; WRAM_SIZE]),
            sram: vec![0u8; sram_size],
            open_bus: 0,
            ppu_regs: [0; 0x40],
            apu_ports: [0; 4],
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
            irq_flag: false,
            nmi_enable: false,
            nmi_flag: false,
            pending_nmi: false,
            vblank: false,
            master_cycles: 0,
            frames: 0,
            timing,
        }
    }

    pub fn region(&self) -> Region {
        self.timing.region
    }

    /// Vrai si une NMI est en attente de prise en charge par le CPU.
    pub fn take_pending_nmi(&mut self) -> bool {
        let p = self.pending_nmi;
        self.pending_nmi = false;
        p
    }

    pub fn pending_nmi(&self) -> bool {
        self.pending_nmi
    }

    /// Avance le temps matériel de `cpu_cycles` cycles 65816 (6 cycles master
    /// chacun) et met à jour VBlank/NMI.
    pub fn tick(&mut self, cpu_cycles: u32) {
        if cpu_cycles == 0 {
            return;
        }
        let before = self.master_cycles;
        let after = before.wrapping_add(cpu_cycles as u64 * self.timing.master_per_cpu as u64);
        let frame = self.timing.frame_master();
        let vb_start = self.timing.visible_lines as u64
            * self.timing.dots_per_line as u64
            * self.timing.master_per_dot as u64;
        // Nombre d'entrées en VBlank traversées pendant ce tick (gère les
        // ticks plus longs qu'une frame).
        let count = (after + frame - vb_start) / frame - (before + frame - vb_start) / frame;
        self.master_cycles = after;
        let now = self.timing.vblank_at(after);
        self.vblank = now;
        if count > 0 {
            self.frames = self.frames.wrapping_add(count);
            self.nmi_flag = true;
            if self.nmi_enable {
                self.pending_nmi = true;
            }
        }
    }

    // ------------------------------------------------------------- I/O

    fn io_read(&mut self, addr: u16) -> u8 {
        match addr {
            // PPU : stub M1 (lectures = open bus).
            0x2100..=0x213F => self.open_bus,
            // Ports APU : stub (renvoie la dernière valeur écrite par le CPU).
            0x2140..=0x217F => self.apu_ports[((addr - 0x2140) & 3) as usize],
            // WMDATA : lit le WRAM à WMADD puis incrémente.
            0x2180 => {
                let v = self.wram[(self.wmadd & 0x1FFFF) as usize];
                self.wmadd = (self.wmadd + 1) & 0x1FFFF;
                v
            }
            0x2181 => (self.wmadd & 0xFF) as u8,
            0x2182 => ((self.wmadd >> 8) & 0xFF) as u8,
            0x2183 => ((self.wmadd >> 16) & 0x01) as u8,
            // Joypads manuels : stub.
            0x4016 | 0x4017 => 0,
            // RDNMI : bit 7 = flag NMI (effacé à la lecture), bas = version CPU (2).
            0x4210 => {
                let v = if self.nmi_flag { 0x82 } else { 0x02 };
                self.nmi_flag = false;
                v
            }
            // TIMEUP : bit 7 = flag IRQ (effacé à la lecture).
            0x4211 => {
                let v = if self.irq_flag { 0x80 } else { 0x00 };
                self.irq_flag = false;
                v
            }
            // HVBJOY : bit 7 = VBlank, bit 6 = joypad auto-read (0).
            0x4212 => {
                let v = if self.vblank { 0x80 } else { 0x00 };
                v | (self.open_bus & 0x7F)
            }
            0x4214 => (self.rddiv & 0xFF) as u8,
            0x4215 => (self.rddiv >> 8) as u8,
            0x4216 => (self.rdmpy & 0xFF) as u8,
            0x4217 => (self.rdmpy >> 8) as u8,
            // Joypads auto-read : aucune touche en M1.
            0x4218..=0x421F => 0,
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
                self.ppu_regs[(addr - 0x2100) as usize] = val;
            }
            0x2140..=0x217F => {
                self.apu_ports[((addr - 0x2140) & 3) as usize] = val;
            }
            0x2180 => {
                self.wram[(self.wmadd & 0x1FFFF) as usize] = val;
                self.wmadd = (self.wmadd + 1) & 0x1FFFF;
            }
            0x2181 => {
                self.wmadd = (self.wmadd & 0x1FF00) | val as u32;
            }
            0x2182 => {
                self.wmadd = (self.wmadd & 0x100FF) | ((val as u32) << 8);
            }
            0x2183 => {
                self.wmadd = (self.wmadd & 0x0FFFF) | (((val & 1) as u32) << 16);
            }
            0x4016 => {
                self.joypad_strobe = val;
            }
            0x4200 => {
                // NMI enable (bit 7), joypad auto-read (bit 0), IRQ mode…
                let was = self.nmi_enable;
                self.nmi_enable = val & 0x80 != 0;
                if !was && self.nmi_enable && self.vblank {
                    self.nmi_flag = true;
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
            0x420B => self.dma_enable = val,
            0x420C => self.hdma_enable = val,
            0x420D => self.memsel = val & 1 != 0,
            0x4300..=0x437F => {
                self.dma_regs[(addr - 0x4300) as usize] = val;
            }
            _ => {}
        }
    }

    // ------------------------------------------------------- mémoire

    fn read_byte(&mut self, addr: u32) -> u8 {
        let addr = addr & 0x00FF_FFFF;
        let bank = (addr >> 16) as u8;
        let off = addr as u16;
        match bank {
            0x7E => self.wram[off as usize],
            0x7F => self.wram[0x10000 + off as usize],
            0x00..=0x3F | 0x80..=0xBF => {
                if off < 0x2000 {
                    // Miroir WRAM basse (8 Ko).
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
                // ROM : écritures ignorées.
            }
            0x40..=0x7D | 0xC0..=0xFF => {
                if let Some(o) = self.cart.sram_offset(bank, off) {
                    self.sram[o] = value;
                }
                // ROM : écritures ignorées.
            }
        }
    }
}

impl CpuBus for Bus {
    fn cpu_read(&mut self, addr: u32) -> u8 {
        let v = self.read_byte(addr);
        self.open_bus = v;
        v
    }

    fn cpu_write(&mut self, addr: u32, value: u8) {
        self.open_bus = value;
        self.write_byte(addr, value);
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
        // Miroir basse de banque 0 sur les 8 premiers Ko de WRAM.
        bus.cpu_write(0x001234, 0xCD);
        assert_eq!(bus.cpu_read(0x7E1234), 0xCD);
        // Banque $7F = second 64 Ko.
        bus.cpu_write(0x7F0000, 0xEF);
        assert_eq!(bus.cpu_read(0x7F0000), 0xEF);
        // Miroir à l'adresse 0 : banque $00 -> $7E0000.
        bus.cpu_write(0x000000, 0x5E);
        assert_eq!(bus.cpu_read(0x000000), 0x5E);
        assert_eq!(bus.cpu_read(0x7E0000), 0x5E);
    }

    #[test]
    fn lorom_rom_read_only() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        assert_eq!(bus.cpu_read(0x008000), 0x11);
        assert_eq!(bus.cpu_read(0x00FFFF), 0x22);
        assert_eq!(bus.cpu_read(0x018000), 0x33);
        assert_eq!(bus.cpu_read(0x01FFFF), 0x44);
        // Écriture ROM ignorée.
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
        // Miroir 2 Ko.
        assert_eq!(bus.cpu_read(0x700923), 0x5A);
    }

    #[test]
    fn multiply_and_divide() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.cpu_write(0x4202, 0x12);
        bus.cpu_write(0x4203, 0x34);
        assert_eq!(bus.cpu_read(0x4216), 0xA8); // 0x12 * 0x34 = 0x03A8
        assert_eq!(bus.cpu_read(0x4217), 0x03);

        // 0x1234 / 0x56 = 0x36 reste 0x10.
        bus.cpu_write(0x4204, 0x34);
        bus.cpu_write(0x4205, 0x12);
        bus.cpu_write(0x4206, 0x56);
        assert_eq!(bus.cpu_read(0x4214), 0x36);
        assert_eq!(bus.cpu_read(0x4215), 0x00);
        assert_eq!(bus.cpu_read(0x4216), 0x10);
        assert_eq!(bus.cpu_read(0x4217), 0x00);

        // Division par zéro : quotient 0xFFFF, reste = dividende.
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
        // Adresse WRAM 0x05000 (banque $7E, offset 0x5000).
        bus.cpu_write(0x2181, 0x00);
        bus.cpu_write(0x2182, 0x50);
        bus.cpu_write(0x2183, 0x00);
        bus.cpu_write(0x2180, 0x77);
        bus.cpu_write(0x2180, 0x88);
        assert_eq!(bus.cpu_read(0x7E5000), 0x77);
        assert_eq!(bus.cpu_read(0x7E5001), 0x88);
        // Relecture via WMADD remis à 0x5000.
        bus.cpu_write(0x2181, 0x00);
        bus.cpu_write(0x2182, 0x50);
        assert_eq!(bus.cpu_read(0x2180), 0x77);
        assert_eq!(bus.cpu_read(0x2180), 0x88);
    }

    #[test]
    fn vblank_nmi_timing() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Ntsc);
        bus.cpu_write(0x4200, 0x80);
        assert!(!bus.vblank);
        // Une frame NTSC = 357 368 cycles master = 59 561,33 cycles CPU.
        // Avance jusqu'à l'entrée en VBlank.
        let mut guard = 0;
        while !bus.vblank && guard < 100_000 {
            bus.tick(100);
            guard += 1;
        }
        assert!(bus.vblank);
        assert_eq!(bus.frames, 1);
        assert!(bus.nmi_flag);
        assert!(bus.take_pending_nmi());
        // RDNMI renvoie le flag puis l'efface.
        let v = bus.cpu_read(0x4210);
        assert_eq!(v & 0x80, 0x80);
        assert_eq!(bus.cpu_read(0x4210) & 0x80, 0x00);
        // HVBJOY bit 7 = VBlank.
        assert_eq!(bus.cpu_read(0x4212) & 0x80, 0x80);
        // Avance d'une frame : fin du VBlank puis frame suivante.
        bus.tick(60_000);
        assert!(bus.frames >= 2);
    }

    #[test]
    fn enabling_nmi_during_vblank_triggers_nmi() {
        let mut bus = Bus::new(test_cart(Mapping::LoRom, 0), Region::Pal);
        let mut guard = 0;
        while !bus.vblank && guard < 200_000 {
            bus.tick(100);
            guard += 1;
        }
        assert!(bus.vblank);
        assert!(bus.nmi_flag);
        assert!(!bus.take_pending_nmi());
        bus.cpu_write(0x4200, 0x80);
        assert!(bus.take_pending_nmi());
    }
}

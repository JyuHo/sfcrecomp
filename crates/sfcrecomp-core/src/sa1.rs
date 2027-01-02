//! Coprocesseur SA-1 : second 65816 à 10,74 MHz et circuits associés (Super
//! MMC, I-RAM, BW-RAM, timer, DMA, conversion de tuiles, arithmétique, lecture
//! de bits à longueur variable).
//!
//! Écrit d'après la documentation publique du matériel (fullsnes, SnesLab) et
//! validé par comparaison d'images avec MesenCE — voir `docs/SA1.md`.
//!
//! Le SA-1 tourne en retard contrôlé : [`Sa1::run_until`] le ramène à l'horloge
//! master à chaque avance du bus principal, instruction par instruction.

use crate::Region;
use crate::cartridge::mirror_offset;
use crate::cpu::{
    Cpu, CpuBus, FLAG_I, HaltState, VECTOR_IRQ_EMULATION, VECTOR_IRQ_NATIVE, VECTOR_NMI_EMULATION,
    VECTOR_NMI_NATIVE,
};
use crate::state::{StateReader, StateWriter};

pub const IRAM_SIZE: usize = 0x800;
/// Un cycle SA-1 dure deux clocks master.
const CYCLE: u64 = 2;
/// Clocks master par dot du timer.
const DOT: u64 = 4;
const BWRAM_MASK: u32 = 0x3_FFFF;

/// Sources d'interruption de `$2301` (et masques de `$220A`/`$220B`).
const CPU_NMI: u8 = 0x10;
const CPU_DMA: u8 = 0x20;
const CPU_TIMER: u8 = 0x40;
const CPU_IRQ: u8 = 0x80;
/// Sources d'interruption de `$2300` (et masques de `$2201`/`$2202`).
const SNES_CHAR: u8 = 0x20;
const SNES_IRQ: u8 = 0x80;

/// Mémoire de la cartouche visée par un accès, pour les conflits de bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Memory {
    /// Registres, ou hors de la cartouche.
    Other,
    Rom,
    Bwram,
    Iram,
}

impl Memory {
    /// `low_iram` : I-RAM visible aussi en `$0000-$07FF` (côté SA-1).
    fn at(addr: u32, low_iram: bool) -> Self {
        let (bank, off) = ((addr >> 16) as u8, addr as u16);
        match bank {
            0x7E | 0x7F => Self::Other,
            0x40..=0x6F => Self::Bwram,
            0x70..=0x7D => Self::Other,
            0xC0..=0xFF => Self::Rom,
            _ => match off {
                0x0000..=0x07FF if low_iram => Self::Iram,
                0x3000..=0x37FF => Self::Iram,
                0x6000..=0x7FFF => Self::Bwram,
                0x8000.. => Self::Rom,
                _ => Self::Other,
            },
        }
    }
}

impl Memory {
    fn from_u8(v: u8) -> Result<Self, String> {
        [Self::Other, Self::Rom, Self::Bwram, Self::Iram]
            .get(usize::from(v))
            .copied()
            .ok_or_else(|| format!("état invalide : mémoire SA-1 inconnue ({v})"))
    }
}

/// Opération en attente de mémoire, déclenchée par une écriture de registre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    None,
    NormalDma,
    LoadBits,
}

/// Registres, I-RAM et horloge : tout le SA-1 sauf son 65816.
#[derive(Debug, Clone)]
struct Io {
    /// Horloge master atteinte par le SA-1.
    clock: u64,
    /// Le cycle courant est déjà compté par son accès mémoire.
    access_counted: bool,
    /// Mémoire occupée par l'accès en cours du SNES.
    snes_access: Memory,
    /// Le cycle en cours du SNES est rapide (6 clocks).
    snes_fast: bool,
    /// Mémoire visée par le dernier accès du SA-1.
    cpu_access: Memory,
    open_bus: u8,
    iram: [u8; IRAM_SIZE],
    bwram_dirty: bool,

    /// `$2200` : message (bits 0-3), reset (5) et attente (6).
    ccnt: u8,
    /// `$2209` : message (bits 0-3), vecteurs NMI (4) et IRQ (6) du SNES.
    scnt: u8,
    /// Interruptions vers le SNES : actives et autorisées.
    snes_flags: u8,
    snes_enable: u8,
    /// Interruptions vers le SA-1 : actives et autorisées.
    cpu_flags: u8,
    cpu_enable: u8,
    /// Front NMI non encore servi.
    nmi_pending: bool,
    /// `$2203-$2208` : vecteurs reset, NMI et IRQ du SA-1.
    cpu_vectors: [u8; 6],
    /// `$220C-$220F` : vecteurs NMI et IRQ du SNES.
    snes_vectors: [u8; 4],

    /// `$2210` puis `$2212-$2215`.
    timer_control: u8,
    timer_compare: [u8; 4],
    timer_latch: [u8; 4],
    timer_base: u64,
    /// Horloge de la prochaine IRQ du timer (`u64::MAX` : aucune).
    timer_next: u64,
    region: Region,

    /// `$2220-$2223` : banques de 1 Mio du Super MMC.
    mmc: [u8; 4],
    /// `$2224` et `$2225` : bloc de BW-RAM vu en `$6000-$7FFF`.
    snes_bwram_block: u8,
    cpu_bwram_block: u8,
    /// `$2226` et `$2227` : écriture de la BW-RAM autorisée.
    snes_bwram_write: bool,
    cpu_bwram_write: bool,
    /// `$2228` : taille de la zone protégée.
    bwram_protected: u8,
    /// `$2229` et `$222A` : pages d'I-RAM inscriptibles.
    snes_iram_write: u8,
    cpu_iram_write: u8,

    /// `$2230`, `$2231`, `$2232-$2234`, `$2235-$2237`, `$2238-$2239`.
    dma_control: u8,
    char_params: u8,
    dma_source: u32,
    dma_dest: u32,
    dma_length: u16,
    /// Conversion de type 1 en cours : le SNES lit des tuiles en BW-RAM.
    char_reading: bool,
    /// `$223F` bit 7 : pixels de 2 bits en `$60-$6F`.
    bitmap_2bpp: bool,
    /// `$2240-$224F`, et ligne courante de la conversion de type 2.
    bitmap: [u8; 16],
    bitmap_row: u8,

    /// `$2250`, `$2251-$2252`, `$2253-$2254`, `$2306-$230A`, `$230B`.
    math_mode: u8,
    math_a: u16,
    math_b: u16,
    math_result: u64,
    math_overflow: bool,

    /// `$2258`, `$2259-$225B`, position courante et tampon de 32 bits.
    bits_control: u8,
    bits_address: u32,
    bits_offset: u8,
    bits_buffer: u32,
}

impl Io {
    fn new(region: Region) -> Self {
        Self {
            clock: 0,
            access_counted: false,
            snes_access: Memory::Other,
            snes_fast: false,
            cpu_access: Memory::Other,
            open_bus: 0,
            iram: [0; IRAM_SIZE],
            bwram_dirty: false,
            ccnt: 0x20,
            scnt: 0,
            snes_flags: 0,
            snes_enable: 0,
            cpu_flags: 0,
            cpu_enable: 0,
            nmi_pending: false,
            cpu_vectors: [0; 6],
            snes_vectors: [0; 4],
            timer_control: 0,
            timer_compare: [0; 4],
            timer_latch: [0; 4],
            timer_base: 0,
            timer_next: u64::MAX,
            region,
            mmc: [0, 1, 2, 3],
            snes_bwram_block: 0,
            cpu_bwram_block: 0,
            snes_bwram_write: false,
            cpu_bwram_write: false,
            bwram_protected: 0xFF,
            snes_iram_write: 0,
            cpu_iram_write: 0,
            dma_control: 0,
            char_params: 0,
            dma_source: 0,
            dma_dest: 0,
            dma_length: 0,
            char_reading: false,
            bitmap_2bpp: false,
            bitmap: [0; 16],
            bitmap_row: 0,
            math_mode: 0,
            math_a: 0,
            math_b: 0,
            math_result: 0,
            math_overflow: false,
            bits_control: 0,
            bits_address: 0,
            bits_offset: 0,
            bits_buffer: 0,
        }
    }

    // ------------------------------------------------------- Super MMC

    /// Offset ROM (non replié) d'une adresse, selon les banques du MMC.
    fn rom_offset(&self, bank: u8, addr: u16) -> Option<u32> {
        if bank >= 0xC0 {
            let block = u32::from(self.mmc[usize::from(bank >> 4 & 3)] & 7);
            return Some(block << 20 | u32::from(bank & 0x0F) << 16 | u32::from(addr));
        }
        if bank & 0x40 != 0 || addr < 0x8000 {
            return None;
        }
        let index = bank >> 6 & 2 | bank >> 5 & 1;
        let register = self.mmc[usize::from(index)];
        let block = if register & 0x80 != 0 {
            register & 7
        } else {
            index
        };
        Some(u32::from(block) << 20 | u32::from(bank & 0x1F) << 15 | u32::from(addr & 0x7FFF))
    }

    fn read_rom(&self, rom: &[u8], bank: u8, addr: u16) -> Option<u8> {
        let offset = self.rom_offset(bank, addr)?;
        rom.get(mirror_offset(offset, rom.len() as u32)).copied()
    }

    // ----------------------------------------------------------- BW-RAM

    /// La protection ne joue que si aucun des deux CPU n'a le droit d'écrire.
    fn write_bwram(&mut self, bwram: &mut [u8], offset: u32, value: u8) {
        let offset = offset & BWRAM_MASK;
        let locked = !self.snes_bwram_write
            && !self.cpu_bwram_write
            && offset < 0x100 << (self.bwram_protected & 0x0F);
        if locked || bwram.is_empty() {
            return;
        }
        let cell = &mut bwram[offset as usize % bwram.len()];
        self.bwram_dirty |= *cell != value;
        *cell = value;
    }

    fn read_bwram(&self, bwram: &[u8], offset: u32) -> Option<u8> {
        let offset = (offset & BWRAM_MASK) as usize;
        bwram.get(offset % bwram.len().max(1)).copied()
    }

    /// Octet, décalage et masque d'un pixel de la BW-RAM vue en bitmap.
    fn bitmap_cell(&self, pixel: u32) -> (u32, u32, u8) {
        if self.bitmap_2bpp {
            (pixel >> 2, (pixel & 3) * 2, 0x03)
        } else {
            (pixel >> 1, (pixel & 1) * 4, 0x0F)
        }
    }

    fn read_bitmap(&self, bwram: &[u8], pixel: u32) -> Option<u8> {
        let (offset, shift, mask) = self.bitmap_cell(pixel);
        Some(self.read_bwram(bwram, offset)? >> shift & mask)
    }

    fn write_bitmap(&mut self, bwram: &mut [u8], pixel: u32, value: u8) {
        let (offset, shift, mask) = self.bitmap_cell(pixel);
        if let Some(old) = self.read_bwram(bwram, offset) {
            let value = old & !(mask << shift) | (value & mask) << shift;
            self.write_bwram(bwram, offset, value);
        }
    }

    // ---------------------------------------------------- bus partagés

    /// Cycles perdus après une instruction. Le bus de la ROM fait 16 bits : un
    /// branchement vers une adresse impaire en perd un. Les autres sauts en
    /// perdent toujours un, doublé si le SNES occupe la ROM.
    fn jump_cycles(&self, opcode: u8, next: u16, target: u16) -> u64 {
        let odd = u64::from(target & 1);
        match opcode {
            0x20 | 0x22 | 0x40 | 0x5C | 0x60 | 0x6B | 0x6C | 0x7C | 0xDC | 0xFC => {
                1 + u64::from(self.snes_access == Memory::Rom)
            }
            0x4C | 0x80 | 0x82 => odd,
            _ if opcode & 0x1F == 0x10 && target != next => odd,
            _ => 0,
        }
    }

    // ---------------------------------------------------- interruptions

    fn raise_cpu(&mut self, source: u8) {
        let rising = source & CPU_NMI & !self.cpu_flags & self.cpu_enable != 0;
        self.nmi_pending |= rising;
        self.cpu_flags |= source;
    }

    fn cpu_irq(&self) -> bool {
        self.cpu_flags & self.cpu_enable & (CPU_IRQ | CPU_TIMER | CPU_DMA) != 0
    }

    // ------------------------------------------------------------ timer

    /// Dimensions du compteur : dots par ligne et lignes.
    fn timer_size(&self) -> (u64, u64) {
        match (self.timer_control & 0x80 != 0, self.region) {
            (true, _) => (512, 512),
            (false, Region::Ntsc) => (341, 262),
            (false, Region::Pal) => (341, 312),
        }
    }

    fn timer_dots(&self) -> u64 {
        self.clock.saturating_sub(self.timer_base) / DOT
    }

    fn schedule_timer(&mut self) {
        let (width, height) = self.timer_size();
        let compare = |i: usize| {
            u64::from(u16::from_le_bytes([
                self.timer_compare[i],
                self.timer_compare[i + 1],
            ])) & 0x1FF
        };
        let (h, v) = (compare(0), compare(2));
        let (target, period) = match self.timer_control & 3 {
            1 => (h, width),
            2 => (v * width, width * height),
            3 => (v * width + h, width * height),
            _ => (0, 0),
        };
        let h_used = self.timer_control & 1 != 0;
        self.timer_next = if target >= period || (h_used && h >= width) {
            u64::MAX
        } else {
            let now = self.timer_dots() + 1;
            let wait = (target + period - now % period) % period;
            self.timer_base + (now + wait) * DOT
        };
    }

    fn update_timer(&mut self) {
        while self.clock >= self.timer_next {
            self.raise_cpu(CPU_TIMER);
            self.schedule_timer();
        }
    }

    fn latch_timer(&mut self) {
        let (width, height) = self.timer_size();
        let dots = self.timer_dots();
        let h = ((dots % width) as u16).to_le_bytes();
        let v = ((dots / width % height) as u16).to_le_bytes();
        self.timer_latch = [h[0], h[1], v[0], v[1]];
    }

    // ----------------------------------------------------- arithmétique

    fn compute(&mut self) {
        let a = i64::from(self.math_a as i16);
        match self.math_mode & 3 {
            0 => {
                let product = a * i64::from(self.math_b as i16);
                self.math_result = product as u32 as u64;
            }
            1 => {
                // Dividende signé, diviseur non signé, reste toujours positif.
                let divisor = i64::from(self.math_b);
                let (quotient, remainder) = if divisor == 0 {
                    (0, 0)
                } else {
                    (a.div_euclid(divisor), a.rem_euclid(divisor))
                };
                self.math_result = (remainder as u16 as u64) << 16 | quotient as u16 as u64;
                self.math_a = 0;
            }
            _ => {
                // Somme cumulée sur 40 bits signés.
                let sum = (self.math_result << 24) as i64 >> 24;
                let sum = sum + a * i64::from(self.math_b as i16);
                self.math_overflow = sum != sum << 24 >> 24;
                self.math_result = sum as u64 & 0xFF_FFFF_FFFF;
            }
        }
        self.math_b = 0;
    }

    // ------------------------------------- bits à longueur variable

    fn skip_bits(&mut self) {
        let length = (self.bits_control.wrapping_sub(1) & 0x0F) + 1;
        self.bits_offset += length;
    }

    // --------------------------------------------- conversion de tuiles

    fn bits_per_pixel(&self) -> usize {
        8 >> (self.char_params & 3).min(2)
    }

    /// Range huit pixels en plans de bits : la ligne `row` de la tuile située
    /// en `base` dans l'I-RAM.
    fn store_planes(&mut self, base: usize, row: usize, pixels: [u8; 8], bpp: usize) {
        for plane in 0..bpp {
            let byte = pixels
                .iter()
                .fold(0, |byte, pixel| byte << 1 | (pixel >> plane & 1));
            let offset = base + (plane & !1) * 8 + row * 2 + (plane & 1);
            self.iram[offset % IRAM_SIZE] = byte;
        }
    }

    /// Conversion de type 2 : huit pixels viennent d'être écrits en
    /// `$2240-$2247` ou `$2248-$224F`.
    fn convert_registers(&mut self, half: usize) {
        if self.dma_control & 0xB0 != 0xA0 {
            return;
        }
        let bpp = self.bits_per_pixel();
        let pixels: [u8; 8] = std::array::from_fn(|x| self.bitmap[half * 8 + x]);
        let base = self.dma_dest as usize & (IRAM_SIZE - 1) & !(bpp * 16 - 1);
        let row = usize::from(self.bitmap_row);
        self.store_planes(base + (row >> 3) * bpp * 8, row & 7, pixels, bpp);
        self.bitmap_row = (self.bitmap_row + 1) & 15;
    }

    /// Conversion de type 1 : le SNES lit une BW-RAM virtuelle faite de tuiles.
    /// Chacune est convertie en I-RAM quand son premier octet est lu.
    fn read_converted(&mut self, bwram: &[u8], offset: u32) -> Option<u8> {
        let bpp = self.bits_per_pixel();
        let tile_size = bpp * 8;
        let offset = (offset.wrapping_sub(self.dma_source) & BWRAM_MASK) as usize;
        let (tile, byte) = (offset / tile_size, offset % tile_size);
        let base = self.dma_dest as usize & (IRAM_SIZE - 1) & !(tile_size * 2 - 1);
        let base = base + (tile & 1) * tile_size;
        if byte == 0 {
            let width = 1usize << (self.char_params >> 2 & 7).min(5);
            let stride = width * bpp;
            let start = self.dma_source as usize + tile / width * 8 * stride + tile % width * bpp;
            for row in 0..8 {
                let mut packed = 0u64;
                for i in 0..bpp {
                    let source = (start + row * stride + i) as u32;
                    packed |= u64::from(self.read_bwram(bwram, source)?) << (8 * i);
                }
                let mask = (1u64 << bpp) - 1;
                let pixels = std::array::from_fn(|x| (packed >> (x * bpp) & mask) as u8);
                self.store_planes(base, row, pixels, bpp);
            }
        }
        Some(self.iram[(base + byte) % IRAM_SIZE])
    }

    // -------------------------------------------------------- registres

    /// Registres accessibles aux deux CPU : paramètres de DMA.
    fn write_shared(&mut self, addr: u16, value: u8) -> Trigger {
        let set = |target: &mut u32, index: u16| {
            let shift = 8 * u32::from(index);
            *target = *target & !(0xFF << shift) | u32::from(value) << shift;
        };
        match addr {
            0x2231 => {
                self.char_params = value;
                if value & 0x80 != 0 {
                    self.char_reading = false;
                }
            }
            0x2232..=0x2234 => set(&mut self.dma_source, addr - 0x2232),
            0x2235..=0x2237 => {
                set(&mut self.dma_dest, addr - 0x2235);
                let to_bwram = self.dma_control & 0x04 != 0;
                if addr == 0x2236 && self.dma_control & 0x30 == 0x30 {
                    self.char_reading = true;
                    self.snes_flags |= SNES_CHAR;
                } else if addr == (if to_bwram { 0x2237 } else { 0x2236 })
                    && self.dma_control & 0xA0 == 0x80
                {
                    return Trigger::NormalDma;
                }
            }
            _ => {}
        }
        Trigger::None
    }

    /// Écriture d'un registre par le SNES.
    fn write_snes(&mut self, addr: u16, value: u8) -> Trigger {
        match addr {
            0x2200 => {
                self.ccnt = value;
                let requests = value & CPU_IRQ | value & CPU_NMI;
                if requests != 0 {
                    self.raise_cpu(requests);
                }
            }
            0x2201 => self.snes_enable = value,
            0x2202 => self.snes_flags &= !value,
            0x2203..=0x2208 => self.cpu_vectors[usize::from(addr - 0x2203)] = value,
            0x2220..=0x2223 => self.mmc[usize::from(addr - 0x2220)] = value,
            0x2224 => self.snes_bwram_block = value & 0x1F,
            0x2226 => self.snes_bwram_write = value & 0x80 != 0,
            0x2228 => self.bwram_protected = value,
            0x2229 => self.snes_iram_write = value,
            _ => return self.write_shared(addr, value),
        }
        Trigger::None
    }

    /// Écriture d'un registre par le SA-1.
    fn write_cpu(&mut self, addr: u16, value: u8) -> Trigger {
        match addr {
            0x2209 => {
                self.scnt = value;
                self.snes_flags |= value & SNES_IRQ;
            }
            0x220A => {
                let rising = value & CPU_NMI & !self.cpu_enable & self.cpu_flags != 0;
                self.nmi_pending |= rising;
                self.cpu_enable = value;
            }
            0x220B => self.cpu_flags &= !value,
            0x220C..=0x220F => self.snes_vectors[usize::from(addr - 0x220C)] = value,
            0x2210 => {
                self.timer_control = value;
                self.schedule_timer();
            }
            0x2211 => {
                self.timer_base = self.clock;
                self.schedule_timer();
            }
            0x2212..=0x2215 => {
                self.timer_compare[usize::from(addr - 0x2212)] = value;
                self.schedule_timer();
            }
            0x2225 => self.cpu_bwram_block = value,
            0x2227 => self.cpu_bwram_write = value & 0x80 != 0,
            0x222A => self.cpu_iram_write = value,
            0x2230 => {
                self.dma_control = value;
                if value & 0x80 == 0 {
                    self.bitmap_row = 0;
                }
            }
            0x2238 => self.dma_length = self.dma_length & 0xFF00 | u16::from(value),
            0x2239 => self.dma_length = self.dma_length & 0x00FF | u16::from(value) << 8,
            0x223F => self.bitmap_2bpp = value & 0x80 != 0,
            0x2240..=0x224F => {
                let index = usize::from(addr - 0x2240);
                self.bitmap[index] = value;
                if index & 7 == 7 {
                    self.convert_registers(index >> 3);
                }
            }
            0x2250 => {
                self.math_mode = value;
                if value & 2 != 0 {
                    self.math_result = 0;
                }
            }
            0x2251 => self.math_a = self.math_a & 0xFF00 | u16::from(value),
            0x2252 => self.math_a = self.math_a & 0x00FF | u16::from(value) << 8,
            0x2253 => self.math_b = self.math_b & 0xFF00 | u16::from(value),
            0x2254 => {
                self.math_b = self.math_b & 0x00FF | u16::from(value) << 8;
                self.compute();
            }
            0x2258 => {
                self.bits_control = value;
                if value & 0x80 == 0 {
                    self.skip_bits();
                }
                return Trigger::LoadBits;
            }
            0x2259..=0x225B => {
                let shift = 8 * u32::from(addr - 0x2259);
                self.bits_address =
                    self.bits_address & !(0xFF << shift) | u32::from(value) << shift;
                if addr == 0x225B {
                    self.bits_offset = 0;
                    return Trigger::LoadBits;
                }
            }
            _ => return self.write_shared(addr, value),
        }
        Trigger::None
    }

    /// Lecture d'un registre par le SA-1 (`None` : open bus).
    fn read_cpu(&mut self, addr: u16) -> (Option<u8>, Trigger) {
        let bits = self.bits_buffer >> self.bits_offset;
        let value = match addr {
            0x2301 => self.cpu_flags & 0xF0 | self.ccnt & 0x0F,
            0x2302 => {
                self.latch_timer();
                self.timer_latch[0]
            }
            0x2303..=0x2305 => self.timer_latch[usize::from(addr - 0x2302)],
            0x2306..=0x230A => (self.math_result >> (8 * u32::from(addr - 0x2306))) as u8,
            0x230B => u8::from(self.math_overflow) << 7,
            0x230C => bits as u8,
            0x230D => {
                if self.bits_control & 0x80 != 0 {
                    self.skip_bits();
                    return (Some((bits >> 8) as u8), Trigger::LoadBits);
                }
                (bits >> 8) as u8
            }
            _ => return (None, Trigger::None),
        };
        (Some(value), Trigger::None)
    }
}

/// Vue mémoire du 65816 du SA-1, le temps d'une exécution.
struct Sa1Bus<'a> {
    io: &'a mut Io,
    rom: &'a [u8],
    bwram: &'a mut [u8],
    /// Premier octet lu : l'opcode de l'instruction exécutée.
    opcode: Option<u8>,
}

impl<'a> Sa1Bus<'a> {
    fn new(io: &'a mut Io, rom: &'a [u8], bwram: &'a mut [u8]) -> Self {
        Self {
            io,
            rom,
            bwram,
            opcode: None,
        }
    }

    /// Compte un accès du SA-1. La BW-RAM est deux fois plus lente, et le SNES
    /// est prioritaire sur une mémoire visée par les deux processeurs ; cette
    /// attente se paie à l'accès suivant.
    fn charge_access(&mut self, addr: u32) {
        let conflict = self.io.cpu_access == self.io.snes_access;
        let wait = match self.io.cpu_access {
            Memory::Other => 0,
            Memory::Rom => u64::from(conflict),
            Memory::Iram if conflict => 1 + u64::from(self.io.snes_fast),
            Memory::Iram => 0,
            Memory::Bwram => 1 + 2 * u64::from(conflict),
        };
        self.io.clock += (1 + wait) * CYCLE;
        self.io.access_counted = true;
        self.io.cpu_access = Memory::at(addr, true);
    }

    fn block_offset(&self, off: u16, block: u8) -> u32 {
        u32::from(block) << 13 | u32::from(off & 0x1FFF)
    }

    fn read(&mut self, addr: u32) -> Option<u8> {
        let (bank, off) = ((addr >> 16) as u8, addr as u16);
        match bank {
            0x40..=0x4F => self.io.read_bwram(self.bwram, addr),
            0x60..=0x6F => self.io.read_bitmap(self.bwram, addr & 0xF_FFFF),
            0x50..=0x5F | 0x70..=0x7F => None,
            0xC0..=0xFF => self.io.read_rom(self.rom, bank, off),
            _ => match off {
                0x0000..=0x07FF | 0x3000..=0x37FF => Some(self.io.iram[usize::from(off & 0x7FF)]),
                0x2200..=0x23FF => {
                    let (value, trigger) = self.io.read_cpu(off);
                    self.run_trigger(trigger);
                    value
                }
                0x6000..=0x7FFF => {
                    let block = self.io.cpu_bwram_block;
                    let offset = self.block_offset(off, block & 0x7F);
                    if block & 0x80 != 0 {
                        self.io.read_bitmap(self.bwram, offset)
                    } else {
                        self.io.read_bwram(self.bwram, offset)
                    }
                }
                0xFFEA | 0xFFEB | 0xFFFA | 0xFFFB if bank == 0 => {
                    Some(self.io.cpu_vectors[2 + usize::from(off & 1)])
                }
                0xFFEE | 0xFFEF | 0xFFFE | 0xFFFF if bank == 0 => {
                    Some(self.io.cpu_vectors[4 + usize::from(off & 1)])
                }
                0xFFFC | 0xFFFD if bank == 0 => Some(self.io.cpu_vectors[usize::from(off & 1)]),
                0x8000.. => self.io.read_rom(self.rom, bank, off),
                _ => None,
            },
        }
    }

    fn write(&mut self, addr: u32, value: u8) {
        let (bank, off) = ((addr >> 16) as u8, addr as u16);
        match bank {
            0x40..=0x4F => self.io.write_bwram(self.bwram, addr, value),
            0x60..=0x6F => self.io.write_bitmap(self.bwram, addr & 0xF_FFFF, value),
            0x50..=0x5F | 0x70..=0x7F | 0xC0..=0xFF => {}
            _ => match off {
                0x0000..=0x07FF | 0x3000..=0x37FF => {
                    let offset = usize::from(off & 0x7FF);
                    if self.io.cpu_iram_write >> (offset >> 8) & 1 != 0 {
                        self.io.iram[offset] = value;
                    }
                }
                0x2200..=0x23FF => {
                    let trigger = self.io.write_cpu(off, value);
                    self.run_trigger(trigger);
                }
                0x6000..=0x7FFF => {
                    let block = self.io.cpu_bwram_block;
                    let offset = self.block_offset(off, block & 0x7F);
                    if block & 0x80 != 0 {
                        self.io.write_bitmap(self.bwram, offset, value);
                    } else {
                        self.io.write_bwram(self.bwram, offset, value);
                    }
                }
                _ => {}
            },
        }
    }

    fn run_trigger(&mut self, trigger: Trigger) {
        match trigger {
            Trigger::None => {}
            Trigger::NormalDma => self.normal_dma(),
            Trigger::LoadBits => {
                // Un mot consommé : la lecture continue au suivant.
                let words = self.io.bits_offset >> 4;
                self.io.bits_offset &= 15;
                self.io.bits_address = self.io.bits_address.wrapping_add(u32::from(words) * 2);
                let address = self.io.bits_address & !1;
                let bytes = std::array::from_fn(|i| {
                    let addr = address.wrapping_add(i as u32);
                    self.io
                        .read_rom(self.rom, (addr >> 16) as u8, addr as u16)
                        .unwrap_or(0)
                });
                self.io.bits_buffer = u32::from_le_bytes(bytes);
            }
        }
    }

    /// DMA dans la cartouche. Le 65816 du SA-1 attend la fin du transfert.
    fn normal_dma(&mut self) {
        let from = self.io.dma_control & 3;
        let to_bwram = self.io.dma_control & 4 != 0;
        let (source, dest) = (self.io.dma_source, self.io.dma_dest);
        for i in 0..u32::from(self.io.dma_length) {
            let addr = source.wrapping_add(i);
            let value = match from {
                0 => self.io.read_rom(self.rom, (addr >> 16) as u8, addr as u16),
                1 => self.io.read_bwram(self.bwram, addr),
                _ => Some(self.io.iram[addr as usize % IRAM_SIZE]),
            };
            let value = value.unwrap_or(0);
            let target = dest.wrapping_add(i);
            if to_bwram {
                self.io.write_bwram(self.bwram, target, value);
            } else {
                self.io.iram[target as usize % IRAM_SIZE] = value;
            }
        }
        let cycles = if from == 0 && !to_bwram { 1 } else { 2 };
        self.io.clock += u64::from(self.io.dma_length) * cycles * CYCLE;
        self.io.raise_cpu(CPU_DMA);
    }
}

impl CpuBus for Sa1Bus<'_> {
    fn cpu_read(&mut self, addr: u32) -> u8 {
        let addr = addr & 0xFF_FFFF;
        self.charge_access(addr);
        let value = self.read(addr).unwrap_or(self.io.open_bus);
        self.io.open_bus = value;
        self.opcode.get_or_insert(value);
        value
    }

    fn cpu_write(&mut self, addr: u32, value: u8) {
        let addr = addr & 0xFF_FFFF;
        self.charge_access(addr);
        self.write(addr, value);
    }

    fn cpu_cycle(&mut self, cycles: u32) {
        if !std::mem::take(&mut self.io.access_counted) {
            self.io.clock += u64::from(cycles) * CYCLE;
        }
    }

    fn cpu_peek(&mut self, addr: u32) -> u8 {
        self.read(addr).unwrap_or(0)
    }
}

/// Puce SA-1 complète. La ROM et la BW-RAM appartiennent à la cartouche et
/// sont prêtées à chaque appel.
pub struct Sa1 {
    pub cpu: Cpu,
    io: Io,
}

impl Sa1 {
    pub fn new(region: Region) -> Self {
        Self {
            cpu: Cpu::new(),
            io: Io::new(region),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.io.region);
    }

    pub fn iram(&self) -> &[u8; IRAM_SIZE] {
        &self.io.iram
    }

    /// Horloge master atteinte par le SA-1.
    pub fn clock(&self) -> u64 {
        self.io.clock
    }

    /// Signale la dernière adresse lue ou écrite par le SNES.
    pub fn set_snes_access(&mut self, addr: u32) {
        self.io.snes_access = Memory::at(addr & 0xFF_FFFF, false);
    }

    /// Niveau de la ligne IRQ du SNES pilotée par la puce.
    pub fn snes_irq(&self) -> bool {
        self.io.snes_flags & self.io.snes_enable & (SNES_IRQ | SNES_CHAR) != 0
    }

    /// Vrai une fois après une modification de la BW-RAM.
    pub fn take_bwram_dirty(&mut self) -> bool {
        std::mem::take(&mut self.io.bwram_dirty)
    }

    /// Offset ROM (non replié) vu par le SNES à cette adresse.
    pub fn rom_offset(&self, bank: u8, addr: u16) -> Option<u32> {
        self.io.rom_offset(bank, addr)
    }

    /// Exécute le SA-1 jusqu'à l'horloge master `target`. `snes_fast` : le
    /// cycle en cours du SNES dure 6 clocks.
    pub fn run_until(&mut self, target: u64, snes_fast: bool, rom: &[u8], bwram: &mut [u8]) {
        self.io.snes_fast = snes_fast;
        while self.io.clock < target {
            self.io.update_timer();
            let halted = self.cpu.halt == HaltState::WaitingInterrupt;
            if self.io.ccnt & 0x60 != 0
                || self.cpu.halt == HaltState::Stopped
                || (halted && !self.io.nmi_pending && !self.io.cpu_irq())
            {
                self.io.clock = target.min(self.io.timer_next.max(self.io.clock + CYCLE));
                continue;
            }
            self.cpu.halt = HaltState::Running;
            let masked = self.cpu.state.p & FLAG_I != 0;
            let nmi = std::mem::take(&mut self.io.nmi_pending);
            let irq = self.io.cpu_irq() && !masked;
            let mut bus = Sa1Bus::new(&mut self.io, rom, bwram);
            if nmi {
                self.cpu
                    .interrupt(&mut bus, VECTOR_NMI_NATIVE, VECTOR_NMI_EMULATION);
            } else if irq {
                self.cpu
                    .interrupt(&mut bus, VECTOR_IRQ_NATIVE, VECTOR_IRQ_EMULATION);
            } else {
                let next = self.cpu.state.pc.wrapping_add(2);
                self.cpu.step(&mut bus);
                let target = self.cpu.state.pc;
                let opcode = bus.opcode.unwrap_or(0xEA);
                self.io.clock += self.io.jump_cycles(opcode, next, target) * CYCLE;
            }
        }
    }

    // ------------------------------------------------------ côté SNES

    /// Lecture par le SNES. `None` : adresse gérée par la console.
    pub fn snes_read(
        &mut self,
        addr: u32,
        open_bus: u8,
        rom: &[u8],
        bwram: &mut [u8],
    ) -> Option<u8> {
        let (bank, off) = ((addr >> 16) as u8, addr as u16);
        let value = match bank {
            0x40..=0x4F if self.io.char_reading => self.io.read_converted(bwram, addr),
            0x40..=0x4F => self.io.read_bwram(bwram, addr),
            0x50..=0x7D => None,
            0x7E | 0x7F => return None,
            0xC0..=0xFF => self.io.read_rom(rom, bank, off),
            _ => match off {
                0x2300 => {
                    let flags = self.io.snes_flags & (SNES_IRQ | SNES_CHAR);
                    Some(flags | self.io.scnt & 0x5F)
                }
                0x2200..=0x23FF => None,
                0x3000..=0x37FF => Some(self.io.iram[usize::from(off & 0x7FF)]),
                0x6000..=0x7FFF => {
                    let block = u32::from(self.io.snes_bwram_block);
                    self.io
                        .read_bwram(bwram, block << 13 | u32::from(off & 0x1FFF))
                }
                0xFFEA | 0xFFEB if bank == 0 && self.io.scnt & 0x10 != 0 => {
                    Some(self.io.snes_vectors[usize::from(off & 1)])
                }
                0xFFEE | 0xFFEF if bank == 0 && self.io.scnt & 0x40 != 0 => {
                    Some(self.io.snes_vectors[2 + usize::from(off & 1)])
                }
                0x8000.. => self.io.read_rom(rom, bank, off),
                _ => return None,
            },
        };
        Some(value.unwrap_or(open_bus))
    }

    /// Écriture par le SNES. Renvoie `false` si la console gère l'adresse.
    pub fn snes_write(&mut self, addr: u32, value: u8, rom: &[u8], bwram: &mut [u8]) -> bool {
        let (bank, off) = ((addr >> 16) as u8, addr as u16);
        match bank {
            0x40..=0x4F => self.io.write_bwram(bwram, addr, value),
            0x50..=0x7D | 0xC0..=0xFF => {}
            0x7E | 0x7F => return false,
            _ => match off {
                0x2200 => {
                    let held = self.io.ccnt & 0x20 != 0;
                    self.io.write_snes(off, value);
                    if held && value & 0x20 == 0 {
                        // Le 65816 démarre à la fin du reset.
                        let mut bus = Sa1Bus::new(&mut self.io, rom, bwram);
                        self.cpu.reset(&mut bus);
                    }
                }
                0x2201..=0x23FF => {
                    let trigger = self.io.write_snes(off, value);
                    Sa1Bus::new(&mut self.io, rom, bwram).run_trigger(trigger);
                }
                0x3000..=0x37FF => {
                    let offset = usize::from(off & 0x7FF);
                    if self.io.snes_iram_write >> (offset >> 8) & 1 != 0 {
                        self.io.iram[offset] = value;
                    }
                }
                0x6000..=0x7FFF => {
                    let block = u32::from(self.io.snes_bwram_block);
                    let offset = block << 13 | u32::from(off & 0x1FFF);
                    self.io.write_bwram(bwram, offset, value);
                }
                0x8000.. => {}
                _ => return false,
            },
        }
        true
    }

    // ------------------------------------------------------ save states

    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        self.cpu.write_state(w);
        let io = &self.io;
        w.u64(io.clock);
        w.u64(io.timer_base);
        w.u64(io.timer_next);
        w.u64(io.math_result);
        for v in [io.dma_source, io.dma_dest, io.bits_address, io.bits_buffer] {
            w.u32(v);
        }
        for v in [io.dma_length, io.math_a, io.math_b] {
            w.u16(v);
        }
        for v in [
            io.open_bus,
            io.ccnt,
            io.scnt,
            io.snes_flags,
            io.snes_enable,
            io.cpu_flags,
            io.cpu_enable,
            io.timer_control,
            io.snes_bwram_block,
            io.cpu_bwram_block,
            io.bwram_protected,
            io.snes_iram_write,
            io.cpu_iram_write,
            io.dma_control,
            io.char_params,
            io.bitmap_row,
            io.math_mode,
            io.bits_control,
            io.bits_offset,
            io.snes_access as u8,
            io.cpu_access as u8,
        ] {
            w.u8(v);
        }
        for v in [
            io.access_counted,
            io.nmi_pending,
            io.snes_bwram_write,
            io.cpu_bwram_write,
            io.char_reading,
            io.bitmap_2bpp,
            io.math_overflow,
        ] {
            w.bool(v);
        }
        w.bytes(&io.cpu_vectors);
        w.bytes(&io.snes_vectors);
        w.bytes(&io.timer_compare);
        w.bytes(&io.timer_latch);
        w.bytes(&io.mmc);
        w.bytes(&io.bitmap);
        w.bytes(&io.iram);
    }

    pub(crate) fn read_state(r: &mut StateReader, region: Region) -> Result<Self, String> {
        let cpu = Cpu::read_state(r)?;
        let mut io = Io::new(region);
        io.clock = r.u64()?;
        io.timer_base = r.u64()?;
        io.timer_next = r.u64()?;
        io.math_result = r.u64()?;
        for v in [
            &mut io.dma_source,
            &mut io.dma_dest,
            &mut io.bits_address,
            &mut io.bits_buffer,
        ] {
            *v = r.u32()?;
        }
        for v in [&mut io.dma_length, &mut io.math_a, &mut io.math_b] {
            *v = r.u16()?;
        }
        for v in [
            &mut io.open_bus,
            &mut io.ccnt,
            &mut io.scnt,
            &mut io.snes_flags,
            &mut io.snes_enable,
            &mut io.cpu_flags,
            &mut io.cpu_enable,
            &mut io.timer_control,
            &mut io.snes_bwram_block,
            &mut io.cpu_bwram_block,
            &mut io.bwram_protected,
            &mut io.snes_iram_write,
            &mut io.cpu_iram_write,
            &mut io.dma_control,
            &mut io.char_params,
            &mut io.bitmap_row,
            &mut io.math_mode,
            &mut io.bits_control,
            &mut io.bits_offset,
        ] {
            *v = r.u8()?;
        }
        io.snes_access = Memory::from_u8(r.u8()?)?;
        io.cpu_access = Memory::from_u8(r.u8()?)?;
        for v in [
            &mut io.access_counted,
            &mut io.nmi_pending,
            &mut io.snes_bwram_write,
            &mut io.cpu_bwram_write,
            &mut io.char_reading,
            &mut io.bitmap_2bpp,
            &mut io.math_overflow,
        ] {
            *v = r.bool()?;
        }
        io.cpu_vectors.copy_from_slice(r.bytes(6)?);
        io.snes_vectors.copy_from_slice(r.bytes(4)?);
        io.timer_compare.copy_from_slice(r.bytes(4)?);
        io.timer_latch.copy_from_slice(r.bytes(4)?);
        io.mmc.copy_from_slice(r.bytes(4)?);
        io.bitmap.copy_from_slice(r.bytes(16)?);
        io.iram.copy_from_slice(r.bytes(IRAM_SIZE)?);
        if io.bits_offset > 15 || io.bitmap_row > 15 || io.math_result >> 40 != 0 {
            return Err("état invalide : registre SA-1 hors domaine".to_string());
        }
        Ok(Self { cpu, io })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Snes;
    use crate::cartridge::{Cartridge, Coprocessor, Mapping};

    const MIB: usize = 0x10_0000;

    /// Puce seule, avec une ROM de 8 Mio dont chaque Mio commence par son
    /// numéro et 32 Kio de BW-RAM.
    struct Rig {
        sa1: Sa1,
        rom: Vec<u8>,
        bwram: Vec<u8>,
    }

    impl Rig {
        fn new() -> Self {
            let mut rom = vec![0xEA; 8 * MIB];
            for block in 0..8 {
                rom[block * MIB] = block as u8;
            }
            Self {
                sa1: Sa1::new(Region::Ntsc),
                rom,
                bwram: vec![0; 0x8000],
            }
        }

        fn bus(&mut self) -> Sa1Bus<'_> {
            Sa1Bus::new(&mut self.sa1.io, &self.rom, &mut self.bwram)
        }

        /// Écritures et lectures du SA-1.
        fn set(&mut self, addr: u32, bytes: &[u8]) {
            for (i, &b) in bytes.iter().enumerate() {
                self.bus().write(addr + i as u32, b);
            }
        }

        fn get<const N: usize>(&mut self, addr: u32) -> [u8; N] {
            std::array::from_fn(|i| self.bus().read(addr + i as u32).unwrap())
        }

        /// Écritures et lectures du SNES.
        fn snes_set(&mut self, addr: u32, bytes: &[u8]) {
            for (i, &b) in bytes.iter().enumerate() {
                self.sa1
                    .snes_write(addr + i as u32, b, &self.rom, &mut self.bwram);
            }
        }

        fn snes_get(&mut self, addr: u32) -> u8 {
            self.sa1
                .snes_read(addr, 0xAA, &self.rom, &mut self.bwram)
                .unwrap()
        }

        /// Place un programme en `$00:8000` et démarre le SA-1.
        fn start(&mut self, program: &[u8]) {
            self.rom[..program.len()].copy_from_slice(program);
            self.snes_set(0x2203, &[0x00, 0x80]);
            self.snes_set(0x2200, &[0x00]);
        }

        fn run(&mut self, cycles: u64) {
            let target = self.sa1.io.clock + cycles * CYCLE;
            self.sa1
                .run_until(target, false, &self.rom, &mut self.bwram);
        }

        /// Coût en cycles de la prochaine instruction.
        fn step_cycles(&mut self) -> u64 {
            let start = self.sa1.io.clock;
            self.run(1);
            (self.sa1.io.clock - start) / CYCLE
        }

        fn math(&mut self, mode: u8, a: i16, b: u16) -> [u8; 5] {
            self.set(0x2250, &[mode]);
            self.math_again(a, b)
        }

        fn math_again(&mut self, a: i16, b: u16) -> [u8; 5] {
            self.set(0x2251, &a.to_le_bytes());
            self.set(0x2253, &b.to_le_bytes());
            self.get(0x2306)
        }
    }

    #[test]
    fn super_mmc_maps_lorom_and_hirom_areas() {
        let mut rig = Rig::new();
        // Mise sous tension : banques 0 à 3.
        for (bank, block) in [(0x00, 0), (0x20, 1), (0x80, 2), (0xA0, 3)] {
            assert_eq!(rig.snes_get(bank << 16 | 0x8000), block);
        }
        for (bank, block) in [(0xC0, 0), (0xD0, 1), (0xE0, 2), (0xF0, 3)] {
            assert_eq!(rig.snes_get(bank << 16), block);
        }
        // Sans le bit 7, seule la zone HiROM suit le registre.
        rig.snes_set(0x2220, &[0x05, 0x86]);
        assert_eq!(rig.snes_get(0xC0_0000), 5);
        assert_eq!(rig.snes_get(0x00_8000), 0);
        assert_eq!(rig.snes_get(0xD0_0000), 6);
        assert_eq!(rig.snes_get(0x20_8000), 6);
        assert_eq!(rig.get(0x20_8000), [6]);
        assert_eq!(rig.sa1.rom_offset(0x20, 0x8000), Some(6 * MIB as u32));
        assert_eq!(rig.sa1.rom_offset(0x00, 0x7FFF), None);
    }

    #[test]
    fn arithmetic_matches_documented_results() {
        let mut rig = Rig::new();
        let product = (-300i32 * 200).to_le_bytes();
        assert_eq!(rig.math(0, -300, 200)[..4], product);
        // Quotient arrondi vers le bas, reste toujours positif.
        assert_eq!(rig.math(1, -7, 2), [0xFC, 0xFF, 1, 0, 0]);
        assert_eq!(rig.math(1, 1000, 0xFFFF), [0, 0, 0xE8, 0x03, 0]);
        assert_eq!(rig.math(1, 1234, 0), [0; 5]);
        // Somme cumulée, remise à zéro par l'écriture du mode.
        rig.math(2, 1000, 1000);
        assert_eq!(rig.math_again(-1, 1), [0x3F, 0x42, 0x0F, 0, 0]);
        assert_eq!(rig.get(0x230B), [0]);
        assert_eq!(rig.math(2, -1, 1), [0xFF; 5]);
        // Dépassement des 40 bits signés.
        rig.sa1.io.math_result = 0x7F_FFFF_FFFF;
        assert_eq!(rig.math_again(1, 1), [0, 0, 0, 0, 0x80]);
        assert_eq!(rig.get(0x230B), [0x80]);
    }

    #[test]
    fn variable_length_bits_read_fixed_and_automatic() {
        let mut rig = Rig::new();
        rig.rom[0x100..0x106].copy_from_slice(&[0x21, 0x43, 0x65, 0x87, 0xA9, 0xCB]);
        rig.set(0x2259, &[0x00, 0x81, 0x00]);
        assert_eq!(rig.get(0x230C), [0x21, 0x43]);
        // Mode fixe : chaque écriture avance de la longueur donnée.
        rig.set(0x2258, &[0x04]);
        assert_eq!(rig.get(0x230C), [0x32, 0x54]);
        // Longueur 0 : seize bits.
        rig.set(0x2258, &[0x00]);
        assert_eq!(rig.get(0x230C), [0x76, 0x98]);
        // Mode automatique : la lecture de l'octet haut avance.
        rig.set(0x2259, &[0x00, 0x81, 0x00]);
        rig.set(0x2258, &[0x88]);
        assert_eq!(rig.get(0x230C), [0x21, 0x43]);
        assert_eq!(rig.get(0x230C), [0x43, 0x65]);
        assert_eq!(rig.get(0x230C), [0x65, 0x87]);
    }

    #[test]
    fn character_conversion_from_registers_writes_bitplanes() {
        let mut rig = Rig::new();
        // Type 2, 2 bpp, destination $3100.
        rig.set(0x2231, &[0x02]);
        rig.set(0x2230, &[0xA0]);
        rig.set(0x2235, &[0x00, 0x01]);
        rig.set(0x2240, &[0, 1, 2, 3, 3, 2, 1, 0]);
        rig.set(0x2248, &[1, 1, 1, 1, 0, 0, 0, 0]);
        assert_eq!(rig.get(0x3100), [0b0101_1010, 0b0011_1100, 0xF0, 0x00]);
        // La neuvième ligne commence la tuile suivante.
        for _ in 0..6 {
            rig.set(0x2247, &[0]);
        }
        rig.set(0x2240, &[3; 8]);
        assert_eq!(rig.get(0x3110), [0xFF, 0xFF]);
    }

    #[test]
    fn character_conversion_during_snes_dma_reads_bwram_bitmap() {
        let mut rig = Rig::new();
        // Une tuile 4 bpp dans un bitmap large d'une tuile : pixel de gauche
        // dans le quartet bas.
        rig.bwram[0..4].copy_from_slice(&[0x21, 0x43, 0x65, 0x87]);
        rig.snes_set(0x2201, &[0x20]);
        rig.snes_set(0x2231, &[0x01]);
        rig.snes_set(0x2232, &[0, 0, 0x40]);
        rig.set(0x2230, &[0xB0]);
        assert!(!rig.sa1.snes_irq());
        rig.snes_set(0x2235, &[0x00, 0x00]);
        assert!(rig.sa1.snes_irq(), "conversion prête");
        assert_eq!(rig.snes_get(0x2300) & 0x20, 0x20);
        // Pixels 1 à 8 : plans 0 et 1, puis 2 et 3.
        assert_eq!(rig.snes_get(0x40_0000), 0b1010_1010);
        assert_eq!(rig.snes_get(0x40_0001), 0b0110_0110);
        assert_eq!(rig.snes_get(0x40_0010), 0b0001_1110);
        assert_eq!(rig.snes_get(0x40_0011), 0b0000_0001);
        // Fin de conversion : la BW-RAM redevient visible.
        rig.snes_set(0x2231, &[0x80]);
        assert_eq!(rig.snes_get(0x40_0000), 0x21);
        rig.snes_set(0x2202, &[0x20]);
        assert!(!rig.sa1.snes_irq());
    }

    #[test]
    fn normal_dma_copies_and_flags_completion() {
        let mut rig = Rig::new();
        rig.rom[0x200..0x204].copy_from_slice(&[1, 2, 3, 4]);
        // ROM vers I-RAM $3010.
        rig.set(0x2230, &[0x80]);
        rig.set(0x2238, &[4, 0]);
        rig.set(0x2232, &[0x00, 0x02, 0xC0]);
        let start = rig.sa1.io.clock;
        rig.set(0x2235, &[0x10, 0x00]);
        assert_eq!(rig.get(0x3010), [1, 2, 3, 4]);
        assert_eq!(rig.sa1.io.clock - start, 4 * CYCLE);
        assert_eq!(rig.get(0x2301), [CPU_DMA]);
        // I-RAM vers BW-RAM, déclenchée par l'octet de banque.
        rig.set(0x2227, &[0x80]);
        rig.set(0x2230, &[0x86]);
        rig.set(0x2232, &[0x10, 0x00, 0x00]);
        rig.set(0x2235, &[0x20, 0x00]);
        assert_eq!(rig.bwram[0x20], 0);
        rig.set(0x2237, &[0x40]);
        assert_eq!(rig.bwram[0x20..0x24], [1, 2, 3, 4]);
        assert!(rig.sa1.take_bwram_dirty());
        assert!(!rig.sa1.take_bwram_dirty());
    }

    #[test]
    fn bwram_views_and_write_protection() {
        let mut rig = Rig::new();
        // Zone protégée de 256 octets tant qu'aucun CPU n'a le droit d'écrire.
        rig.snes_set(0x2228, &[0x00]);
        rig.set(0x40_0010, &[0x11]);
        rig.set(0x40_0100, &[0x22]);
        assert_eq!((rig.bwram[0x10], rig.bwram[0x100]), (0, 0x22));
        rig.snes_set(0x2226, &[0x80]);
        rig.snes_set(0x40_0010, &[0x21]);
        assert_eq!(rig.get(0x40_0010), [0x21]);
        // Pixels de 4 puis 2 bits.
        assert_eq!(rig.get(0x60_0020), [1, 2]);
        rig.set(0x223F, &[0x80]);
        assert_eq!(rig.get(0x60_0040), [1, 0, 2, 0]);
        rig.set(0x60_0041, &[0xFF]);
        assert_eq!(rig.bwram[0x10], 0x2D);
        // Blocs de 8 Kio en $6000, indépendants pour chaque CPU.
        rig.bwram[0x2000] = 0x77;
        rig.snes_set(0x2224, &[1]);
        assert_eq!(rig.snes_get(0x6000), 0x77);
        assert_eq!(rig.get(0x6000), [0]);
        rig.set(0x2225, &[1]);
        assert_eq!(rig.get(0x6000), [0x77]);
        rig.set(0x2225, &[0x81]);
        assert_eq!(rig.get(0x6000), [0], "bitmap : pixels 0x2000 et suivants");
    }

    #[test]
    fn iram_pages_are_write_protected_per_cpu() {
        let mut rig = Rig::new();
        rig.set(0x3000, &[1]);
        rig.snes_set(0x3000, &[2]);
        assert_eq!(rig.get(0x0000), [0]);
        rig.set(0x222A, &[0x01]);
        rig.set(0x0000, &[1]);
        rig.set(0x0100, &[1]);
        assert_eq!(rig.snes_get(0x3000), 1);
        assert_eq!(rig.snes_get(0x3100), 0);
        rig.snes_set(0x2229, &[0x02]);
        rig.snes_set(0x3000, &[3]);
        rig.snes_set(0x3100, &[3]);
        assert_eq!((rig.snes_get(0x3000), rig.snes_get(0x3100)), (1, 3));
    }

    #[test]
    fn timer_raises_irq_at_the_programmed_dot() {
        let mut rig = Rig::new();
        rig.start(&[0xCB]);
        rig.sa1.io.clock = 0;
        // H = 10 et V = 2, compteur vidéo.
        rig.set(0x2212, &[10, 0, 2, 0]);
        rig.set(0x2210, &[0x03]);
        rig.set(0x2211, &[0]);
        rig.set(0x220A, &[CPU_TIMER]);
        let due = (2 * 341 + 10) * DOT;
        assert_eq!(rig.sa1.io.timer_next, due);
        rig.sa1.run_until(due - 2, false, &rig.rom, &mut rig.bwram);
        assert_eq!(rig.get(0x2301), [0]);
        rig.run(1);
        rig.sa1.io.update_timer();
        assert_eq!(rig.get(0x2301), [CPU_TIMER]);
        assert_eq!(rig.sa1.io.timer_next, due + 341 * 262 * DOT);
        rig.set(0x220B, &[CPU_TIMER]);
        assert_eq!(rig.get(0x2301), [0]);
        // Compteurs H et V verrouillés par la lecture de $2302.
        let [h, _, v, _] = rig.get(0x2302);
        assert_eq!((h, v), (10, 2));
        // Comparateur hors du compteur : jamais atteint.
        rig.set(0x2212, &[0xFF, 0x01]);
        assert_eq!(rig.sa1.io.timer_next, u64::MAX);
        // Mode linéaire : 512 dots par 512 lignes.
        rig.set(0x2210, &[0x81]);
        assert_ne!(rig.sa1.io.timer_next, u64::MAX);
    }

    #[test]
    fn processors_exchange_messages_and_interrupts() {
        let mut rig = Rig::new();
        // CLI ; autorise l'IRQ du SNES ; boucle. Gestionnaire en $8020 :
        // acquitte, puis envoie le message 5 avec une IRQ.
        let mut program = vec![0xEA; 0x40];
        program[..8].copy_from_slice(&[0xA9, 0x80, 0x8D, 0x0A, 0x22, 0x58, 0x80, 0xFE]);
        program[0x20..0x2B].copy_from_slice(&[
            0xA9, 0x80, 0x8D, 0x0B, 0x22, 0xA9, 0x85, 0x8D, 0x09, 0x22, 0x40,
        ]);
        rig.snes_set(0x2201, &[0x80]);
        rig.snes_set(0x2207, &[0x20, 0x80]);
        rig.start(&program);
        rig.run(50);
        assert!(!rig.sa1.snes_irq());
        rig.snes_set(0x2200, &[0x83]);
        assert_eq!(rig.get(0x2301), [0x83]);
        rig.run(60);
        assert_eq!(rig.get(0x2301), [0x03], "IRQ acquittée");
        assert!(rig.sa1.snes_irq());
        assert_eq!(rig.snes_get(0x2300), 0x85);
        rig.snes_set(0x2202, &[0x80]);
        assert!(!rig.sa1.snes_irq());
        // Vecteurs du SNES remplacés à la demande du SA-1.
        rig.set(0x220C, &[0x34, 0x12, 0x78, 0x56]);
        assert_eq!(rig.snes_get(0xFFEA), 0xEA);
        rig.set(0x2209, &[0x50]);
        assert_eq!((rig.snes_get(0xFFEA), rig.snes_get(0xFFEB)), (0x34, 0x12));
        assert_eq!((rig.snes_get(0xFFEE), rig.snes_get(0xFFEF)), (0x78, 0x56));
    }

    #[test]
    fn nmi_is_edge_triggered_and_stop_bits_halt_the_cpu() {
        let mut rig = Rig::new();
        rig.start(&[0x80, 0xFE]);
        rig.set(0x220A, &[CPU_NMI]);
        rig.snes_set(0x2200, &[0x10]);
        assert!(rig.sa1.io.nmi_pending);
        rig.sa1.io.nmi_pending = false;
        rig.snes_set(0x2200, &[0x10]);
        assert!(!rig.sa1.io.nmi_pending, "déjà active");
        rig.set(0x220B, &[CPU_NMI]);
        rig.snes_set(0x2200, &[0x10]);
        assert!(rig.sa1.io.nmi_pending);
        for bits in [0x20, 0x40] {
            rig.snes_set(0x2200, &[bits]);
            let before = rig.sa1.cpu.cycles;
            rig.run(100);
            assert_eq!(rig.sa1.cpu.cycles, before);
        }
    }

    #[test]
    fn bus_conflicts_are_paid_by_the_next_access() {
        // NOP NOP LDA $3000 NOP LDA $6000 NOP NOP
        let program = [
            0xEA, 0xEA, 0xAD, 0x00, 0x30, 0xEA, 0xAD, 0x00, 0x60, 0xEA, 0xEA,
        ];
        let costs = |snes: u32, fast: bool| -> Vec<u64> {
            let mut rig = Rig::new();
            rig.start(&program);
            rig.sa1.io.cpu_access = Memory::Rom;
            rig.sa1.set_snes_access(snes);
            (0..7)
                .map(|_| {
                    let start = rig.sa1.io.clock;
                    rig.sa1.run_until(start + 1, fast, &rig.rom, &mut rig.bwram);
                    (rig.sa1.io.clock - start) / CYCLE
                })
                .collect()
        };
        // Sans conflit, la BW-RAM coûte un cycle de plus à l'accès suivant.
        assert_eq!(costs(0x7E_0000, true), [2, 2, 4, 2, 4, 3, 2]);
        assert_eq!(costs(0x00_8000, false), [3, 3, 8, 2, 8, 3, 3]);
        assert_eq!(costs(0x00_3000, true), [2, 2, 4, 4, 4, 3, 2]);
        assert_eq!(costs(0x00_3000, false), [2, 2, 4, 3, 4, 3, 2]);
        assert_eq!(costs(0x40_0000, false), [2, 2, 4, 2, 4, 5, 2]);
    }

    #[test]
    fn jumps_lose_a_cycle_on_the_sixteen_bit_rom_bus() {
        let mut rig = Rig::new();
        rig.start(&[0x80, 0x00, 0x80, 0x01, 0xEA, 0x4C, 0x10, 0x80]);
        rig.rom[0x10..0x14].copy_from_slice(&[0x5C, 0x20, 0x80, 0x00]);
        rig.sa1.set_snes_access(0x7E_0000);
        assert_eq!(rig.step_cycles(), 3, "BRA vers une adresse paire");
        assert_eq!(rig.step_cycles(), 4, "BRA vers une adresse impaire");
        assert_eq!(rig.step_cycles(), 3, "JMP vers une adresse paire");
        assert_eq!(rig.step_cycles(), 5, "JML");
        let io = &mut rig.sa1.io;
        assert_eq!(io.jump_cycles(0x60, 1, 0x8000), 1);
        assert_eq!(io.jump_cycles(0xD0, 0x8001, 0x8001), 0, "non pris");
        assert_eq!(io.jump_cycles(0xD0, 0x8001, 0x8003), 1);
        io.snes_access = Memory::Rom;
        assert_eq!(io.jump_cycles(0x60, 1, 0x8000), 2);
        assert_eq!(io.jump_cycles(0xD0, 0x8001, 0x8003), 1);
    }

    // ---------------------------------------------------- console complète

    /// Cartouche libre : le SNES démarre le SA-1, qui compte en BW-RAM et en
    /// I-RAM avec son multiplieur ; le SNES recopie le compteur en WRAM.
    fn counting_cart() -> Cartridge {
        let mut rom = vec![0xEA; 2 * MIB];
        let snes = [
            0x78, 0x18, 0xFB, // SEI ; CLC ; XCE
            0xA9, 0x80, 0x8D, 0x26, 0x22, // LDA #$80 ; STA $2226
            0xA9, 0x00, 0x8D, 0x03, 0x22, // LDA #$00 ; STA $2203
            0xA9, 0x90, 0x8D, 0x04, 0x22, // LDA #$90 ; STA $2204
            0x9C, 0x00, 0x22, // STZ $2200
            0xAF, 0x00, 0x30, 0x00, // boucle : LDA $003000
            0x8F, 0x00, 0x00, 0x7E, // STA $7E0000
            0x80, 0xF6, // BRA boucle
        ];
        let sa1 = [
            0xA9, 0xFF, 0x8D, 0x2A, 0x22, // LDA #$FF ; STA $222A
            0xA9, 0x80, 0x8D, 0x27, 0x22, // LDA #$80 ; STA $2227
            0xEE, 0x00, 0x30, // boucle : INC $3000
            0xAD, 0x00, 0x30, // LDA $3000
            0x8D, 0x51, 0x22, 0x9C, 0x52, 0x22, // STA $2251 ; STZ $2252
            0x8D, 0x53, 0x22, 0x9C, 0x54, 0x22, // STA $2253 ; STZ $2254
            0xAD, 0x06, 0x23, // LDA $2306
            0x8D, 0x00, 0x60, // STA $6000
            0x80, 0xE6, // BRA boucle
        ];
        rom[..snes.len()].copy_from_slice(&snes);
        rom[0x1000..0x1000 + sa1.len()].copy_from_slice(&sa1);
        let header = &mut rom[0x7FC0..0x8000];
        header[..21].copy_from_slice(b"SA-1 TEST            ");
        header[0x15] = 0x23;
        header[0x16] = 0x35;
        header[0x17] = 0x0B;
        header[0x18] = 0x03;
        header[0x19] = 0x01;
        header[0x1C..0x20].copy_from_slice(&[0xFF, 0xFF, 0x00, 0x00]);
        header[0x3C..0x3E].copy_from_slice(&[0x00, 0x80]);
        Cartridge::from_bytes(rom).unwrap()
    }

    fn counting_snes() -> Snes {
        let mut snes = Snes::new(counting_cart(), None);
        snes.reset();
        snes
    }

    #[test]
    fn console_runs_both_processors() {
        let cart = counting_cart();
        assert_eq!(cart.coprocessor, Coprocessor::Sa1);
        assert_eq!(cart.mapping, Mapping::Sa1);
        assert!(cart.has_battery());
        assert_eq!(cart.sram_size(), 8 * 1024);

        let mut snes = counting_snes();
        snes.run_until_frames(3);
        let sa1 = snes.bus.sa1.as_ref().unwrap();
        let count = sa1.iram()[0];
        assert!(sa1.clock() >= snes.bus.master_cycles);
        assert!(sa1.cpu.cycles > 40_000, "le SA-1 tourne");
        let copied = snes.bus.wram[0];
        assert!(count.wrapping_sub(copied) < 8, "{count} {copied}");
        let square = |n: u8| n.wrapping_mul(n);
        let value = snes.sram()[0];
        assert!([square(count), square(count.wrapping_sub(1))].contains(&value));
        assert!(snes.take_sram_dirty());
    }

    #[test]
    fn save_state_resumes_identically() {
        let mut snes = counting_snes();
        snes.run_until_frames(2);
        for _ in 0..57 {
            snes.step();
        }
        let saved = snes.save_state().unwrap();
        let mut copy = counting_snes();
        copy.load_state(&saved).unwrap();
        assert_eq!(copy.save_state().unwrap(), saved);
        for console in [&mut snes, &mut copy] {
            console.run_until_frames(5);
        }
        assert_eq!(copy.save_state().unwrap(), snes.save_state().unwrap());
    }

    #[test]
    fn invalid_state_is_rejected() {
        assert!(Memory::from_u8(3).is_ok());
        assert!(Memory::from_u8(4).is_err());
        let mut rig = Rig::new();
        rig.sa1.io.bits_offset = 16;
        let mut w = StateWriter::new();
        rig.sa1.write_state(&mut w);
        let data = w.into_bytes();
        assert!(Sa1::read_state(&mut StateReader::new(&data), Region::Ntsc).is_err());
    }

    #[test]
    fn recompiled_code_is_skipped_when_its_bank_is_swapped() {
        let mut snes = counting_snes();
        for bank in [0x00, 0x20, 0x80, 0xC0, 0xF0] {
            assert!(snes.bus.recomp_bank_valid(bank));
        }
        snes.bus.recomp_interrupt_pointers();
        assert!(!snes.bus.recomp_exit());
        snes.bus.cpu_write(0x2220, 0x81);
        assert!(snes.bus.recomp_exit(), "le bloc en cours rend la main");
        assert!(!snes.bus.recomp_bank_valid(0x00));
        assert!(!snes.bus.recomp_bank_valid(0xC0));
        assert!(snes.bus.recomp_bank_valid(0x20));
        // Banque 2 : repliée sur la banque 0 par une ROM de 2 Mio.
        snes.bus.cpu_write(0x2220, 0x82);
        assert!(snes.bus.recomp_bank_valid(0x00));
    }
}

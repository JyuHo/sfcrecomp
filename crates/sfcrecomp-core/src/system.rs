//! Machine SNES complète (M1) : CPU + bus + cartouche + timing vidéo stub.
//!
//! En M2, le timing vidéo stub de `Bus` cède la place au vrai PPU (dot-level)
//! et à son ordonnanceur ; l'API `step`/`run_until_frames` reste la même.

use crate::Region;
use crate::bus::Bus;
use crate::cartridge::Cartridge;
use crate::cpu::{Cpu, HaltState, VECTOR_NMI_EMULATION, VECTOR_NMI_NATIVE};

/// Console SNES : CPU 65816, bus et horloge vidéo.
pub struct Snes {
    pub cpu: Cpu,
    pub bus: Bus,
    pub region: Region,
}

impl Snes {
    pub fn new(cart: Cartridge, region_override: Option<Region>) -> Self {
        let region = region_override.unwrap_or(cart.region);
        let bus = Bus::new(cart, region);
        Self {
            cpu: Cpu::new(),
            bus,
            region,
        }
    }

    /// Réinitialise le CPU depuis le vecteur reset de la cartouche.
    pub fn reset(&mut self) {
        self.cpu.reset(&mut self.bus);
        self.cpu.halt = HaltState::Running;
    }

    /// Nombre de frames commencées (entrées en VBlank depuis le reset).
    pub fn frames(&self) -> u64 {
        self.bus.frames
    }

    /// Avance d'une instruction (ou d'une attente WAI/STP) et retourne les
    /// cycles 65816 consommés. Les NMI en attente sont prises aux frontières
    /// d'instructions.
    pub fn step(&mut self) -> u32 {
        if self.cpu.halt == HaltState::Stopped {
            return 0;
        }

        let mut total = 0u32;

        // NMI déjà en attente : prise avant l'instruction suivante.
        if self.bus.take_pending_nmi() {
            let c = self
                .cpu
                .interrupt(&mut self.bus, VECTOR_NMI_NATIVE, VECTOR_NMI_EMULATION);
            self.bus.tick(c);
            total += c;
        }

        if self.cpu.halt == HaltState::WaitingInterrupt {
            // WAI : avance le temps jusqu'à la prochaine NMI (IRQ : M2).
            let mut waited = 0u32;
            loop {
                self.bus.tick(1);
                waited = waited.wrapping_add(1);
                if self.bus.take_pending_nmi() {
                    let c =
                        self.cpu
                            .interrupt(&mut self.bus, VECTOR_NMI_NATIVE, VECTOR_NMI_EMULATION);
                    self.bus.tick(c);
                    waited = waited.wrapping_add(c);
                    break;
                }
                if waited > 400_000 {
                    break;
                }
            }
            return total.wrapping_add(waited);
        }

        let cycles = self.cpu.step(&mut self.bus);
        self.bus.tick(cycles);
        total = total.wrapping_add(cycles);

        if self.bus.take_pending_nmi() {
            let c = self
                .cpu
                .interrupt(&mut self.bus, VECTOR_NMI_NATIVE, VECTOR_NMI_EMULATION);
            self.bus.tick(c);
            total = total.wrapping_add(c);
        }
        total
    }

    /// Exécute jusqu'à ce que `target_frames` frames soient commencées (ou
    /// jusqu'à `STP`).
    pub fn run_until_frames(&mut self, target_frames: u64) {
        while self.bus.frames < target_frames && self.cpu.halt != HaltState::Stopped {
            self.step();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::Mapping;

    fn tiny_lorom_with_code(code: &[u8]) -> Cartridge {
        let mut rom = vec![0u8; 0x8000];
        let h = &mut rom[0x7FC0..0x8000];
        h[0x15] = 0x20;
        h[0x17] = 0x05;
        h[0x18] = 0x00;
        h[0x19] = 0x01;
        let checksum: u16 = 0x1234;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom[0x0000..code.len()].copy_from_slice(code);
        Cartridge::from_bytes(rom).unwrap()
    }

    #[test]
    fn reset_and_simple_program() {
        // LDA #$42 ; STA $7E0000 (long) ; WAI
        let code = [0xA9, 0x42, 0x8F, 0x00, 0x00, 0x7E, 0xCB];
        let cart = tiny_lorom_with_code(&code);
        assert_eq!(cart.mapping, Mapping::LoRom);
        let mut snes = Snes::new(cart, None);
        snes.reset();
        assert_eq!(snes.cpu.state.pc, 0x8000);
        assert_eq!(snes.cpu.state.e, 1);
        snes.step(); // LDA #$42
        assert_eq!(snes.cpu.state.a & 0xFF, 0x42);
        snes.step(); // STA $7E0000
        assert_eq!(snes.bus.wram[0], 0x42);
        snes.step(); // WAI
        assert_eq!(snes.cpu.halt, HaltState::WaitingInterrupt);
    }

    #[test]
    fn wai_wakes_on_vblank_nmi() {
        // SEI? Non : activer NMI via $4200, puis WAI.
        // LDA #$80 ; STA $4200 ; WAI ; NOP
        let code = [0xA9, 0x80, 0x8D, 0x00, 0x42, 0xCB, 0xEA];
        let cart = tiny_lorom_with_code(&code);
        let mut snes = Snes::new(cart, None);
        snes.reset();
        snes.step(); // LDA #$80
        snes.step(); // STA $4200
        snes.step(); // WAI
        assert_eq!(snes.cpu.halt, HaltState::WaitingInterrupt);
        // Avance jusqu'à la prochaine NMI (une frame).
        let mut guard = 0;
        while snes.cpu.halt == HaltState::WaitingInterrupt && guard < 200_000 {
            snes.step();
            guard += 1;
        }
        assert_eq!(snes.cpu.halt, HaltState::Running);
        assert!(snes.frames() >= 1);
        // La NMI a poussé l'état et sauté au vecteur NMI émulé ($FFFA).
        // (Le vecteur de notre ROM factice pointe sur 0x0000 ; on vérifie
        // simplement que le CPU est sorti de WAI.)
    }
}

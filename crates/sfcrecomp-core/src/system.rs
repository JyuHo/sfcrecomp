//! Machine SNES complète : CPU 65816 + bus + PPU + timing vidéo réel.

use crate::Region;
use crate::bus::Bus;
use crate::cartridge::Cartridge;
use crate::cpu::{
    Cpu, FLAG_I, HaltState, VECTOR_IRQ_EMULATION, VECTOR_IRQ_NATIVE, VECTOR_NMI_EMULATION,
    VECTOR_NMI_NATIVE,
};

/// Backend de code 65816 recompilé en C (M4). Le cœur Rust reste propriétaire
/// de l'état (CPU/bus/PPU/APU) et appelle ce backend à chaque pas ; s'il n'a
/// pas de bloc compilé pour le PC/mode courant, il retourne `None` et
/// l'interpréteur Rust exécute l'instruction (repli hybride).
pub trait RecompiledBackend {
    fn try_step(&mut self, cpu: &mut Cpu, bus: &mut Bus) -> Option<u32>;
}

/// Console SNES : CPU 65816, bus, PPU et horloge vidéo.
pub struct Snes {
    pub cpu: Cpu,
    pub bus: Bus,
    pub region: Region,
    pub recompiled: Option<Box<dyn RecompiledBackend>>,
}

impl Snes {
    pub fn new(cart: Cartridge, region_override: Option<Region>) -> Self {
        let region = region_override.unwrap_or(cart.region);
        let bus = Bus::new(cart, region);
        Self {
            cpu: Cpu::new(),
            bus,
            region,
            recompiled: None,
        }
    }

    /// Réinitialise la machine (CPU + PPU + timing) depuis le vecteur reset.
    pub fn reset(&mut self) {
        self.bus.reset_machine();
        self.cpu.reset(&mut self.bus);
        self.cpu.halt = HaltState::Running;
    }

    /// Nombre de frames terminées (entrées en VBlank).
    pub fn frames(&self) -> u64 {
        self.bus.frames
    }

    /// Hash FNV-1a 64 de la dernière frame rendue (protocole docs/TESTING.md).
    pub fn frame_hash(&self) -> u64 {
        self.bus.ppu.frame_hash()
    }

    pub fn frame_rgb(&self) -> &[u8] {
        self.bus.ppu.frame_rgb()
    }

    pub fn frame_dimensions(&self) -> (usize, usize) {
        (self.bus.ppu.width, self.bus.ppu.height)
    }

    /// Vrai si la cartouche possède une SRAM sauvegardée par batterie.
    pub fn has_battery_sram(&self) -> bool {
        self.bus.cart.has_battery() && self.bus.cart.sram_size() > 0
    }

    pub fn sram_size(&self) -> usize {
        self.bus.cart.sram_size()
    }

    pub fn load_sram(&mut self, data: &[u8]) {
        self.bus.load_sram(data);
    }

    pub fn sram(&self) -> &[u8] {
        self.bus.sram()
    }

    pub fn take_sram_dirty(&mut self) -> bool {
        self.bus.take_sram_dirty()
    }

    /// Configure le périphérique d'un port manette (0 ou 1).
    pub fn set_port_device(&mut self, port: usize, device: crate::bus::InputDevice) {
        self.bus.set_port_device(port, device);
    }

    /// État d'une manette standard sur un sous-port de multitap.
    pub fn set_multitap_joypad(&mut self, port: usize, slot: usize, mask: u16) {
        self.bus.set_multitap_joypad(port, slot, mask);
    }

    /// Met à jour une souris SNES (boutons et déplacement relatif).
    pub fn set_mouse_state(&mut self, port: usize, left: bool, right: bool, dx: i16, dy: i16) {
        self.bus.set_mouse_state(port, left, right, dx, dy);
    }

    /// Met à jour un SuperScope (coordonnées et boutons).
    pub fn set_superscope_state(&mut self, port: usize, input: crate::bus::SuperScopeInput) {
        self.bus.set_superscope_state(port, input);
    }

    /// Vide le tampon audio stéréo entrelacé (i16 L,R, 32 040 Hz) du S-DSP.
    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        self.bus.apu.drain_audio(out);
    }

    fn deliver_interrupts(&mut self) -> u32 {
        if self.cpu.halt == HaltState::Stopped {
            return 0;
        }
        let mut total = 0u32;
        if self.bus.take_need_nmi() {
            total = total.wrapping_add(self.cpu.interrupt(
                &mut self.bus,
                VECTOR_NMI_NATIVE,
                VECTOR_NMI_EMULATION,
            ));
        } else if self.bus.prev_irq() {
            total = total.wrapping_add(self.cpu.interrupt(
                &mut self.bus,
                VECTOR_IRQ_NATIVE,
                VECTOR_IRQ_EMULATION,
            ));
        }
        total
    }

    /// Avance d'une instruction (ou d'une attente WAI/STP) ; le temps matériel
    /// est avancé cycle par cycle par le bus à chaque cycle CPU.
    pub fn step(&mut self) -> u32 {
        if self.cpu.halt == HaltState::Stopped {
            return 0;
        }
        if self.cpu.halt == HaltState::WaitingInterrupt {
            // WAI (modèle Mesen ProcessHaltedState) : un cycle Idle
            // échantillonne IRQ/NMI (ProcessCpuCycle), le cycle suivant
            // termine l'attente puis CheckForInterrupts.
            let over = self.bus.wai_over;
            self.bus.cpu_i_flag = self.cpu.state.p & FLAG_I != 0;
            self.bus.idle_cpu_cycles(1);
            let mut total = 1u32;
            if over {
                self.cpu.halt = HaltState::Running;
                total = total.wrapping_add(self.deliver_interrupts());
            }
            return total;
        }

        if let Some(backend) = self.recompiled.as_mut() {
            if let Some(cycles) = backend.try_step(&mut self.cpu, &mut self.bus) {
                return cycles;
            }
        }
        self.bus.cpu_pbr = self.cpu.state.pbr;
        self.bus.cpu_i_flag = self.cpu.state.p & FLAG_I != 0;
        let mut total = self.cpu.step(&mut self.bus);
        if self.cpu.halt == HaltState::WaitingInterrupt {
            self.bus.wai_over = false;
        }
        total = total.wrapping_add(self.deliver_interrupts());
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
        // LDA #$80 ; STA $4200 ; WAI ; NOP
        let code = [0xA9, 0x80, 0x8D, 0x00, 0x42, 0xCB, 0xEA];
        let cart = tiny_lorom_with_code(&code);
        let mut snes = Snes::new(cart, None);
        snes.reset();
        snes.step(); // LDA #$80
        snes.step(); // STA $4200
        snes.step(); // WAI
        assert_eq!(snes.cpu.halt, HaltState::WaitingInterrupt);
        let mut guard = 0;
        while snes.cpu.halt == HaltState::WaitingInterrupt && guard < 100_000 {
            snes.step();
            guard += 1;
        }
        assert_eq!(snes.cpu.halt, HaltState::Running);
        assert!(snes.frames() >= 1);
    }
}

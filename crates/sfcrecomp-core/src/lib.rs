//! Cœur matériel SNES de `sfcrecomp`.
//!
//! Ce crate possède tout l'état de la machine (bus, cartouche, 65816, PPU,
//! APU, timers) et le fait avancer de façon déterministe. Le C généré par le
//! recompilateur (jalon M4) ne contient que le code 65816 traduit et appelle ce
//! cœur via une ABI C stable (voir `docs/adr/0001-frontiere-rust-c-et-abi.md`).
//!
//! État d'avancement : squelette du jalon M0. Les modules sont implémentés aux
//! jalons M1 (cartouche, bus, CPU), M2 (PPU, synchro) et M3 (APU, audio).

pub mod apu;
pub mod bus;
pub mod cartridge;
pub mod cpu;
pub mod ppu;

/// Région / norme vidéo d'une cartouche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Region {
    /// NTSC (Japon, Amérique du Nord) : master clock 21,477,272 Hz.
    Ntsc,
    /// PAL (Europe, Océanie) : master clock 21,281,370 Hz.
    Pal,
}

impl Region {
    /// Fréquence du master clock de la SNES, en Hz.
    ///
    /// C'est l'unité de temps de référence du cœur (voir
    /// `docs/adr/0002-modele-temporel-et-synchronisation.md`).
    pub const fn master_clock_hz(self) -> u32 {
        match self {
            Region::Ntsc => 21_477_272,
            Region::Pal => 21_281_370,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Region;

    #[test]
    fn master_clock_values() {
        assert_eq!(Region::Ntsc.master_clock_hz(), 21_477_272);
        assert_eq!(Region::Pal.master_clock_hz(), 21_281_370);
    }
}

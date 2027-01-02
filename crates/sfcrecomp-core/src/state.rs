//! Save states déterministes de la machine SNES (M5-D).
//!
//! Format binaire versionné, sans dépendance externe :
//!
//! ```text
//! offset  taille  contenu
//! 0       8       magie "SFCSTATE"
//! 8       2       version (u16 LE, STATE_VERSION)
//! 10      4       longueur du payload (u32 LE)
//! 14      8       checksum FNV-1a 64 du payload (u64 LE)
//! 22      N       payload (sections dans l'ordre canonique, LE)
//! ```
//!
//! Le payload contient l'état complet nécessaire au comportement futur :
//! région, CPU 65816 (état + halt + cycles), identité de cartouche
//! (empreinte FNV-1a 64 + longueur + métadonnées, la ROM n'est pas dupliquée),
//! SRAM, bus/registres I/O, DMA/HDMA, contrôleurs, horloge/trame/synchro, PPU
//! (mémoires, registres, pipelines, framebuffers, configuration widescreen),
//! APU/SPC700/S-DSP (ARAM, registres, timers, moniteur IPL, voix, écho,
//! échantillons en attente), état protocole du DSP-1 HLE (version 2) et, en
//! version 3, open bus internes PPU1/PPU2 (`$213E`/`$213F`/`$213B`/`$213C-D`).
//! La version 4 ajoute le moteur du coprocesseur (HLE ou µPD77C25) ; la version 5
//! change l'état du HLE DSP-1.
//!
//! Le backend recompilé (`Snes::recompiled`) n'est pas sérialisé : après
//! restauration, il reste rattaché à la machine et continue de s'exécuter sur
//! l'état CPU/bus restauré. La trace CPU (`Cpu::trace`) n'est pas sérialisée
//! (outil de debug).
//!
//! `Snes::load_state` est transactionnel : toutes les vérifications (en-tête,
//! checksum, identité de cartouche, bornes, discriminants) sont faites avant
//! de modifier la machine ; en cas d'erreur, l'état courant est intact.

use crate::Region;
use crate::cartridge::{Coprocessor, Mapping};
use crate::cpu::HaltState;
use crate::system::Snes;

/// Magie d'en-tête d'un save state.
pub const STATE_MAGIC: &[u8; 8] = b"SFCSTATE";
/// Version courante du format de save state.
pub const STATE_VERSION: u16 = 6;
/// Plus ancienne version relue. Sans coprocesseur, le payload n'a pas changé
/// depuis la v3 ; la v4 est aussi relue avec un firmware DSP.
pub const STATE_VERSION_MIN: u16 = 3;
/// Taille de l'en-tête binaire.
pub const STATE_HEADER_LEN: usize = 8 + 2 + 4 + 8;

/// Encode la région en discriminant stable (0 = NTSC, 1 = PAL).
pub(crate) fn region_to_u8(region: Region) -> u8 {
    match region {
        Region::Ntsc => 0,
        Region::Pal => 1,
    }
}

/// Décode une région depuis son discriminant stable.
pub(crate) fn region_from_u8(v: u8) -> Result<Region, String> {
    match v {
        0 => Ok(Region::Ntsc),
        1 => Ok(Region::Pal),
        _ => Err(format!("état invalide : région inconnue ({v})")),
    }
}

/// Encode le coprocesseur cartouche en discriminant stable.
pub(crate) fn coprocessor_to_u8(coprocessor: Coprocessor) -> u8 {
    match coprocessor {
        Coprocessor::None => 0,
        Coprocessor::Dsp1 => 1,
        Coprocessor::Dsp2 => 2,
        Coprocessor::Dsp3 => 3,
        Coprocessor::Dsp4 => 4,
        Coprocessor::Sa1 => 5,
    }
}

/// Décode un coprocesseur cartouche depuis son discriminant stable.
pub(crate) fn coprocessor_from_u8(v: u8) -> Result<Coprocessor, String> {
    match v {
        0 => Ok(Coprocessor::None),
        1 => Ok(Coprocessor::Dsp1),
        2 => Ok(Coprocessor::Dsp2),
        3 => Ok(Coprocessor::Dsp3),
        4 => Ok(Coprocessor::Dsp4),
        5 => Ok(Coprocessor::Sa1),
        other => Err(format!("état invalide : coprocesseur inconnu ({other})")),
    }
}

/// Encode le mapping cartouche en discriminant stable.
pub(crate) fn mapping_to_u8(mapping: Mapping) -> u8 {
    match mapping {
        Mapping::LoRom => 0,
        Mapping::HiRom => 1,
        Mapping::ExLoRom => 2,
        Mapping::LoRomSatellaview => 4,
        Mapping::Sa1 => 5,
        Mapping::ExHiRom => 3,
    }
}

/// Décode un mapping cartouche depuis son discriminant stable.
pub(crate) fn mapping_from_u8(v: u8) -> Result<Mapping, String> {
    match v {
        0 => Ok(Mapping::LoRom),
        1 => Ok(Mapping::HiRom),
        2 => Ok(Mapping::ExLoRom),
        4 => Ok(Mapping::LoRomSatellaview),
        5 => Ok(Mapping::Sa1),
        3 => Ok(Mapping::ExHiRom),
        _ => Err(format!("état invalide : mapping cartouche inconnu ({v})")),
    }
}

/// FNV-1a 64 (même fonction que le manifeste recompilé / le harnais).
pub(crate) fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Écrivain binaire little-endian pour le payload d'un save state.
#[derive(Default)]
pub(crate) struct StateWriter {
    buf: Vec<u8>,
}

impl StateWriter {
    pub(crate) fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub(crate) fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub(crate) fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    pub(crate) fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub(crate) fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub(crate) fn i8(&mut self, v: i8) {
        self.u8(v as u8);
    }

    pub(crate) fn i16(&mut self, v: i16) {
        self.u16(v as u16);
    }

    pub(crate) fn i32(&mut self, v: i32) {
        self.u32(v as u32);
    }

    pub(crate) fn bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Longueur préfixée (u32) suivie des octets.
    pub(crate) fn bytes_prefixed(&mut self, data: &[u8]) {
        self.u32(data.len() as u32);
        self.bytes(data);
    }

    pub(crate) fn u16_slice(&mut self, data: &[u16]) {
        for &v in data {
            self.u16(v);
        }
    }

    pub(crate) fn i16_slice(&mut self, data: &[i16]) {
        for &v in data {
            self.i16(v);
        }
    }

    pub(crate) fn i32_slice(&mut self, data: &[i32]) {
        for &v in data {
            self.i32(v);
        }
    }

    pub(crate) fn u64_slice(&mut self, data: &[u64]) {
        for &v in data {
            self.u64(v);
        }
    }
}

/// Lecteur binaire borné pour le payload d'un save state : toute lecture
/// au-delà de la fin renvoie une erreur explicite (jamais de panique).
pub(crate) struct StateReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> StateReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let rem = self.remaining();
        if n > rem {
            return Err(format!(
                "état tronqué : {n} octets attendus au décalage {}, {rem} restants",
                self.pos
            ));
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn bool(&mut self) -> Result<bool, String> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(format!("état invalide : booléen {v} (attendu 0 ou 1)")),
        }
    }

    pub(crate) fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub(crate) fn i8(&mut self) -> Result<i8, String> {
        Ok(self.u8()? as i8)
    }

    pub(crate) fn i16(&mut self) -> Result<i16, String> {
        Ok(self.u16()? as i16)
    }

    pub(crate) fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }

    pub(crate) fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        self.take(n)
    }

    /// Lit une longueur préfixée (u32) puis les octets correspondants.
    pub(crate) fn vec_u8(&mut self) -> Result<Vec<u8>, String> {
        let len = self.u32()? as usize;
        if len > self.remaining() {
            return Err(format!(
                "état tronqué : vecteur de {len} octets, {} restants",
                self.remaining()
            ));
        }
        Ok(self.take(len)?.to_vec())
    }

    /// Lit un vecteur de `u64` (longueur u32 + valeurs LE).
    pub(crate) fn vec_u64(&mut self) -> Result<Vec<u64>, String> {
        let len = self.u32()? as usize;
        if len
            .checked_mul(8)
            .is_none_or(|bytes| bytes > self.remaining())
        {
            return Err(format!(
                "état tronqué : vecteur de {len} u64, {} octets restants",
                self.remaining()
            ));
        }
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.u64()?);
        }
        Ok(out)
    }

    /// Lit un vecteur de `i16` (longueur u32 + valeurs LE).
    pub(crate) fn vec_i16(&mut self) -> Result<Vec<i16>, String> {
        let len = self.u32()? as usize;
        if len
            .checked_mul(2)
            .is_none_or(|bytes| bytes > self.remaining())
        {
            return Err(format!(
                "état tronqué : vecteur de {len} i16, {} octets restants",
                self.remaining()
            ));
        }
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.i16()?);
        }
        Ok(out)
    }

    pub(crate) fn fill_u8(&mut self, dst: &mut [u8]) -> Result<(), String> {
        dst.copy_from_slice(self.take(dst.len())?);
        Ok(())
    }

    pub(crate) fn fill_bool(&mut self, dst: &mut [bool]) -> Result<(), String> {
        for slot in dst {
            *slot = self.bool()?;
        }
        Ok(())
    }

    pub(crate) fn fill_u16(&mut self, dst: &mut [u16]) -> Result<(), String> {
        for slot in dst {
            *slot = self.u16()?;
        }
        Ok(())
    }

    pub(crate) fn fill_i16(&mut self, dst: &mut [i16]) -> Result<(), String> {
        for slot in dst {
            *slot = self.i16()?;
        }
        Ok(())
    }

    pub(crate) fn fill_i32(&mut self, dst: &mut [i32]) -> Result<(), String> {
        for slot in dst {
            *slot = self.i32()?;
        }
        Ok(())
    }
}

/// Encode une région sous forme de discriminant stable.
pub(crate) fn halt_to_u8(halt: HaltState) -> u8 {
    match halt {
        HaltState::Running => 0,
        HaltState::WaitingInterrupt => 1,
        HaltState::Stopped => 2,
    }
}

/// Décode un état de veille CPU depuis son discriminant stable.
pub(crate) fn halt_from_u8(v: u8) -> Result<HaltState, String> {
    match v {
        0 => Ok(HaltState::Running),
        1 => Ok(HaltState::WaitingInterrupt),
        2 => Ok(HaltState::Stopped),
        _ => Err(format!("état invalide : HaltState inconnu ({v})")),
    }
}

impl Snes {
    /// Sérialise l'état complet de la machine en snapshot déterministe
    /// (en-tête magie + version + taille + checksum FNV-1a 64 + payload).
    ///
    /// Le backend recompilé éventuellement rattaché n'est pas inclus : après
    /// [`Snes::load_state`], il reste en place et continue sur l'état restauré.
    pub fn save_state(&self) -> Result<Vec<u8>, String> {
        let mut w = StateWriter::new();
        w.u8(region_to_u8(self.region));
        self.cpu.write_state(&mut w);
        self.bus.write_state(&mut w);
        let payload = w.into_bytes();
        let len = u32::try_from(payload.len())
            .map_err(|_| "état trop volumineux pour le format (u32)".to_string())?;
        let mut out = Vec::with_capacity(STATE_HEADER_LEN + payload.len());
        out.extend_from_slice(STATE_MAGIC);
        out.extend_from_slice(&STATE_VERSION.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&fnv1a64(&payload).to_le_bytes());
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Restaure un snapshot produit par [`Snes::save_state`] sur cette
    /// machine (même cartouche/ROM et même région requis).
    ///
    /// Vérifie l'en-tête, la version, la taille, le checksum, l'identité de la
    /// cartouche, la taille de SRAM et tous les discriminants/cbornes avant
    /// de modifier la machine : en cas d'erreur, l'état courant est inchangé
    /// et le backend recompilé reste attaché.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), String> {
        let (version, payload) = decode_envelope(data)?;
        let minimum = match self.bus.cart.coprocessor {
            Coprocessor::None => STATE_VERSION_MIN,
            Coprocessor::Sa1 => 6,
            _ if self.bus.dsp1.is_some() => 5,
            _ => 4,
        };
        if version < minimum {
            return Err(format!(
                "version d'état non supportée : {version} pour une cartouche à coprocesseur (attendu {STATE_VERSION})"
            ));
        }
        let mut r = StateReader::new(payload);
        let region = region_from_u8(r.u8()?)?;
        if region != self.region {
            return Err(format!(
                "état incompatible : région {region:?} != {:?}",
                self.region
            ));
        }
        let cpu = crate::cpu::Cpu::read_state(&mut r)?;
        let bus_state = crate::bus::Bus::read_state(&mut r, &self.bus.cart, region)?;
        if r.remaining() != 0 {
            return Err(format!(
                "état invalide : {} octet(s) excédentaire(s) en fin de payload",
                r.remaining()
            ));
        }
        // Commit transactionnel : toutes les validations ont réussi.
        self.cpu = cpu;
        self.bus.apply_state(bus_state);
        // Les codes de triche ne sont pas sérialisés (configuration de
        // session) : réapplique immédiatement les écritures PAR après reprise.
        self.bus.apply_par_cheats();
        Ok(())
    }
}

/// Valide l'en-tête (magie, version, taille, checksum) et retourne la version
/// et le payload.
fn decode_envelope(data: &[u8]) -> Result<(u16, &[u8]), String> {
    if data.len() < STATE_HEADER_LEN {
        return Err(format!(
            "état tronqué : en-tête incomplet ({} octets < {STATE_HEADER_LEN})",
            data.len()
        ));
    }
    if &data[..8] != STATE_MAGIC {
        return Err("format d'état invalide : magie inattendue".to_string());
    }
    let version = u16::from_le_bytes([data[8], data[9]]);
    if !(STATE_VERSION_MIN..=STATE_VERSION).contains(&version) {
        return Err(format!(
            "version d'état non supportée : {version} (attendu {STATE_VERSION})"
        ));
    }
    let payload_len = u32::from_le_bytes([data[10], data[11], data[12], data[13]]) as usize;
    let expected_checksum = u64::from_le_bytes([
        data[14], data[15], data[16], data[17], data[18], data[19], data[20], data[21],
    ]);
    let actual_len = data.len() - STATE_HEADER_LEN;
    if actual_len != payload_len {
        return Err(format!(
            "taille d'état incohérente : {actual_len} octets de payload, {payload_len} annoncés"
        ));
    }
    let payload = &data[STATE_HEADER_LEN..];
    let actual_checksum = fnv1a64(payload);
    if actual_checksum != expected_checksum {
        return Err(format!(
            "checksum d'état invalide (attendu {expected_checksum:016x}, obtenu {actual_checksum:016x})"
        ));
    }
    Ok((version, payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Bus, InputDevice};
    use crate::cartridge::Cartridge;
    use crate::cpu::{Cpu, CpuBus};
    use crate::system::{RecompiledBackend, Snes};
    use std::cell::Cell;
    use std::rc::Rc;

    /// Construit une cartouche LoROM 32 Ko avec un programme 65816 de test,
    /// ses vecteurs NMI/reset et une table HDMA à l'adresse $9000 (offset ROM
    /// 0x1000) : balayage BG1HOFS (2 octets par ligne, canal 4).
    fn rich_lorom() -> Cartridge {
        let mut rom = vec![0u8; 0x8000];

        // --- Programme 65816 (mode émulation) ---
        let mut code = vec![
            0x78, // SEI
            0xD8, // CLD
            0xA2, 0xFF, // LDX #$FF
            0x9A, // TXS
            0xA9, 0x00, // LDA #$00
        ];
        for zp in 0x00u8..=0x04u8 {
            code.extend_from_slice(&[0x85, zp]); // STA $00..$04
        }
        code.extend_from_slice(&[
            0xA9, 0x81, // LDA #$81 (NMI + auto joypad)
            0x8D, 0x00, 0x42, // STA $4200
        ]);
        // Boucle principale à $8016 : INC $02 ; LDA $02 ; STA $2140 ;
        // LDA $4218 ; STA $03 ; LDA $4219 ; STA $04 ; JMP $8016
        let main_addr = 0x8000u16 + code.len() as u16;
        code.extend_from_slice(&[
            0xE6,
            0x02, // INC $02
            0xA5,
            0x02, // LDA $02
            0x8D,
            0x40,
            0x21, // STA $2140 (port APU)
            0xAD,
            0x18,
            0x42, // LDA $4218
            0x85,
            0x03, // STA $03
            0xAD,
            0x19,
            0x42, // LDA $4219
            0x85,
            0x04, // STA $04
            0x4C,
            (main_addr & 0xFF) as u8,
            (main_addr >> 8) as u8, // JMP main
        ]);
        // Handler NMI à $8040 : met à jour BG1VOFS depuis $00 (le scroll
        // horizontal BG1HOFS est piloté par HDMA), change la couleur CGRAM 1
        // (palette BG1) selon le joypad et le compteur de frames, accumule le
        // joypad dans $01, acquitte NMI, RTI.
        let nmi_addr = 0x8040u16;
        let mut nmi = vec![
            0xE6, 0x00, // INC $00
            0xA5, 0x00, // LDA $00
            0x8D, 0x0E, 0x21, // STA $210E (BG1VOFS lo)
            0x4A, // LSR A
            0x8D, 0x0E, 0x21, // STA $210E (BG1VOFS hi)
            0xA9, 0x01, // LDA #$01
            0x8D, 0x21, 0x21, // STA $2121 (CGADD = 1, palette BG1)
            0xAD, 0x18, 0x42, // LDA $4218 (joypad 1 bas)
            0x8D, 0x22, 0x21, // STA $2122 (CGRAM lo)
            0xA5, 0x00, // LDA $00
            0x8D, 0x22, 0x21, // STA $2122 (CGRAM hi)
            0xAD, 0x18, 0x42, // LDA $4218
            0x65, 0x01, // ADC $01
            0x85, 0x01, // STA $01
            0xAD, 0x10, 0x42, // LDA $4210 (ack NMI)
            0x40, // RTI
        ];
        while nmi.len() < 0x20 {
            nmi.push(0xEA);
        }
        rom[0x0000..code.len()].copy_from_slice(&code);
        rom[0x0040..0x0040 + nmi.len()].copy_from_slice(&nmi);

        // --- Table HDMA à $9000 (offset ROM 0x1000) : canal 4, mode 2
        // (écriture de 2 octets vers $210D = BG1HOFS par ligne). Deux blocs
        // repeat (bit 7) de 112 lignes chacun (224 lignes visibles NTSC),
        // avec le flux de données séquentiel attendu par le modèle HDMA du
        // cœur, puis terminateur 0x00.
        let mut table = Vec::with_capacity(2 * (1 + 224) + 1);
        for block in 0..2u16 {
            table.push(0x80 | 112u8);
            for line in 0..112u16 {
                let n = block * 112 + line;
                let scroll = (n * 9 + block * 37) & 0x3FF;
                table.push(scroll as u8);
                table.push((scroll >> 8) as u8);
            }
        }
        table.push(0x00);
        rom[0x1000..0x1000 + table.len()].copy_from_slice(&table);

        // --- En-tête LoROM + vecteurs (mode émulation : $FFFA/$FFFC/$FFFE) ---
        let h = &mut rom[0x7FC0..0x8000];
        h[0x15] = 0x20;
        h[0x16] = 0x02; // SRAM batterie
        h[0x17] = 0x05;
        h[0x18] = 0x01; // SRAM 2 Ko
        h[0x19] = 0x01; // NTSC
        let checksum: u16 = 0x1234;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3A..0x3C].copy_from_slice(&nmi_addr.to_le_bytes()); // $FFFA NMI
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes()); // $FFFC reset
        h[0x3E..0x40].copy_from_slice(&nmi_addr.to_le_bytes()); // $FFFE IRQ/BRK

        Cartridge::from_bytes(rom).expect("cartouche synthétique valide")
    }

    fn dsp_write_pairs(pairs: &[(u8, u8)]) -> Vec<u8> {
        let mut out = Vec::new();
        for &(reg, val) in pairs {
            // MOV $F2,#reg ; MOV $F3,#val (opcode SPC700 8F imm dp).
            out.extend_from_slice(&[0x8F, reg, 0xF2, 0x8F, val, 0xF3]);
        }
        out
    }

    /// Construit une Snes synthétique riche : CPU 65816 en boucle + NMI,
    /// PPU (BG1 64 tuiles, OBJ, color math, CGRAM/OAM/VRAM, HDMA de scroll),
    /// APU/SPC700 en cours d'exécution avec S-DSP (voix 0 échantillon BRR en
    /// boucle, voix 1 bruit, écho, timers, ports), SRAM et entrées joypad.
    fn build_rich_snes() -> Snes {
        let mut snes = Snes::new(rich_lorom(), None);
        snes.set_port_device(0, InputDevice::Standard);
        snes.set_port_device(1, InputDevice::Standard);
        snes.reset();

        // SRAM : quelques octets écrits (dirty).
        for i in 0..16u32 {
            snes.bus
                .cpu_write(0x700000 + i, (0x30u8.wrapping_add(i as u8)).wrapping_mul(7));
        }

        // PPU : tuiles 4 bpp 0..7, tilemap 32×32 à 0x1000, CGRAM, OAM.
        {
            let ppu = &mut snes.bus.ppu;
            for tile in 0..8usize {
                for row in 0..8usize {
                    let base = tile * 16;
                    ppu.vram[base + row] = ((tile * 131 + row * 37 + 0x25) as u16)
                        | ((((tile * 17 + row * 5) as u8) as u16) << 8);
                    ppu.vram[base + 8 + row] = ((tile * 53 + row * 71 + 0x5A) as u16)
                        | ((((tile * 29 + row * 3) as u8) as u16) << 8);
                }
            }
            for row in 0..32usize {
                for col in 0..32usize {
                    let tile = ((row * 3 + col * 5) % 8) as u16;
                    let pal = ((row + col) & 3) as u16;
                    let prio = ((row ^ col) & 1) as u16;
                    ppu.vram[0x1000 + row * 32 + col] = tile | (pal << 10) | (prio << 13);
                }
            }
            for (i, slot) in ppu.cgram.iter_mut().enumerate() {
                *slot = ((i * 0x3B5) ^ 0x5A3A) as u16 & 0x7FFF;
            }
            ppu.cgram[0] = 0x7C00;
            for i in 0..12usize {
                let base = i * 4;
                ppu.oam[base] = (20 + i * 18) as u8;
                ppu.oam[base + 1] = (30 + i * 14) as u8;
                ppu.oam[base + 2] = (i % 4) as u8;
                ppu.oam[base + 3] = (((i % 8) << 1) as u8) | 0x30;
            }
        }

        // Registres PPU + HDMA (canal 4 : BG1HOFS par ligne, table $9000).
        let write = |snes: &mut Snes, addr: u16, val: u8| {
            snes.bus.cpu_write(u32::from(addr), val);
        };
        write(&mut snes, 0x2100, 0x0F); // INIDISP
        write(&mut snes, 0x2101, 0x00); // OBSEL
        write(&mut snes, 0x2105, 0x01); // BGMODE 1
        write(&mut snes, 0x2107, 0x10); // BG1SC : tilemap $1000
        write(&mut snes, 0x210B, 0x00); // BG12NBA
        write(&mut snes, 0x212C, 0x11); // TM : BG1 + OBJ
        write(&mut snes, 0x2130, 0x02); // CGWSEL
        write(&mut snes, 0x2131, 0x21); // CGADSUB : BG1 + backdrop
        write(&mut snes, 0x2132, 0x3F); // COLDATA rouge 31
        write(&mut snes, 0x2132, 0x4A); // COLDATA vert 10
        write(&mut snes, 0x2132, 0x85); // COLDATA bleu 5
        write(&mut snes, 0x4340, 0x02); // HDMA ch4 : mode 2 (2 octets même reg)
        write(&mut snes, 0x4341, 0x0D); // BBAD = $210D (BG1HOFS)
        write(&mut snes, 0x4342, 0x00); // table low
        write(&mut snes, 0x4343, 0x90); // table high ($9000)
        write(&mut snes, 0x4344, 0x00); // table bank 0
        write(&mut snes, 0x420C, 0x10); // HDMAEN : canal 4

        // APU : ARAM (table DIR, échantillon BRR bouclé), programme SPC700
        // qui configure le S-DSP (voix 0 BRR, voix 1 bruit, écho), les timers
        // et boucle sur les ports/timers.
        {
            let aram = &mut snes.bus.apu.aram;
            // DIR à 0x0400 : sample 0 -> start 0x0500, loop 0x0500.
            aram[0x0400] = 0x00;
            aram[0x0401] = 0x05;
            aram[0x0402] = 0x00;
            aram[0x0403] = 0x05;
            // Bloc BRR bouclé à 0x0500 (header END|LOOP = 0x03, 8 octets).
            aram[0x0500] = 0x03;
            aram[0x0501..0x0509].copy_from_slice(&[0x11, 0x22, 0x44, 0x88, 0xCC, 0x77, 0x33, 0x0F]);

            let mut prog = Vec::new();
            // Timers SPC : cibles $30/$50 puis activation timer0+1 ($F1=3).
            prog.extend_from_slice(&[0x8F, 0x30, 0xFA, 0x8F, 0x50, 0xFB, 0x8F, 0x03, 0xF1]);
            prog.extend_from_slice(&dsp_write_pairs(&[
                (0x1C, 0x7F), // MVOLL
                (0x1D, 0x7F), // MVOLR
                (0x2C, 0x40), // EVOLL
                (0x3C, 0x40), // EVOLR
                (0x0D, 0x20), // EFB
                (0x0F, 0x20), // FIR0
                (0x1F, 0x20), // FIR1
                (0x2F, 0x20), // FIR2
                (0x5D, 0x04), // DIR = page 0x0400
                (0x6D, 0x06), // ESA = page 0x0600 (buffer d'écho)
                (0x7B, 0x04), // EDL
                (0x4D, 0x01), // EON : voix 0 dans l'écho
                (0x2D, 0x02), // PMON : voix 1 modulée par 0
                (0x3D, 0x02), // NON : voix 1 en bruit
                (0x6C, 0x00), // FLG : reset/mute off, écho actif
                // Voix 0 : BRR bouclé, volume max, pitch 0x1000, GAIN direct.
                (0x00, 0x7F),
                (0x01, 0x7F),
                (0x02, 0x00),
                (0x03, 0x10),
                (0x04, 0x00),
                (0x05, 0x00),
                (0x06, 0x00),
                (0x07, 0x7F),
                // Voix 1 : bruit, pitch 0x1000, GAIN direct.
                (0x10, 0x30),
                (0x11, 0x30),
                (0x12, 0x00),
                (0x13, 0x10),
                (0x14, 0x00),
                (0x15, 0x00),
                (0x16, 0x00),
                (0x17, 0x7F),
                (0x4C, 0x03), // KON : voix 0 + 1
            ]));
            // Boucle : MOV A,$FD ; MOV $F4,A ; INC A ; MOV $F5,A ; BRA -9.
            prog.extend_from_slice(&[0xE4, 0xFD, 0xC4, 0xF4, 0xBC, 0xC4, 0xF5, 0x2F, 0xF7]);
            aram[0x0200..0x0200 + prog.len()].copy_from_slice(&prog);
            snes.bus.apu.start_running(0x0200);
        }
        snes
    }

    /// Motif déterministe d'entrées joypad (format interne 12 bits) selon la
    /// frame absolue.
    fn pad_for_frame(frame: u64) -> (u16, u16) {
        let p1 = ((frame.wrapping_mul(0x9E37) ^ (frame >> 2)) & 0x0FFF) as u16;
        let p2 = ((frame.wrapping_mul(0x7F4B) ^ (frame << 1)) & 0x0FFF) as u16;
        (p1 | 0x0001, p2)
    }

    /// Avance de `frames` frames en mettant à jour les joypads à chaque frame
    /// (même schedule que la frame absolue) et en vidant l'audio produit dans
    /// `audio`. Retourne les hashes de frame.
    fn advance_frames(snes: &mut Snes, frames: u64, audio: &mut Vec<i16>) -> Vec<u64> {
        let mut hashes = Vec::with_capacity(frames as usize);
        let target = snes.frames() + frames;
        let mut last_frame = snes.frames();
        while snes.frames() < target {
            let (p1, p2) = pad_for_frame(snes.frames());
            snes.bus.joypad1 = p1;
            snes.bus.joypad2 = p2;
            snes.step();
            if snes.frames() != last_frame {
                last_frame = snes.frames();
                hashes.push(snes.frame_hash());
                snes.drain_audio(audio);
            }
        }
        hashes
    }

    /// Backend factice : prouve que le backend rattaché survit à
    /// `load_state` et continue d'être appelé (repli interpréteur ensuite).
    struct MockBackend {
        calls: Rc<Cell<u64>>,
    }

    impl RecompiledBackend for MockBackend {
        fn try_step(&mut self, _cpu: &mut Cpu, _bus: &mut Bus) -> Option<u32> {
            self.calls.set(self.calls.get() + 1);
            None
        }
    }

    #[test]
    fn state_envelope_rejects_bad_magic_version_size_checksum() {
        let cart = rich_lorom();
        let mut snes = Snes::new(cart, None);
        snes.reset();
        let state = snes.save_state().expect("save_state");
        assert_eq!(&state[..8], STATE_MAGIC);
        assert_eq!(u16::from_le_bytes([state[8], state[9]]), STATE_VERSION);
        assert!(state.len() > 3_000_000, "payload complet attendu");

        // Magie invalide.
        let mut bad = state.clone();
        bad[0] ^= 0xFF;
        assert!(snes.load_state(&bad).unwrap_err().contains("magie"));
        // Version inconnue.
        let mut bad = state.clone();
        bad[8] = bad[8].wrapping_add(1);
        assert!(snes.load_state(&bad).unwrap_err().contains("version"));
        // Troncature (payload et en-tête).
        assert!(
            snes.load_state(&state[..state.len() - 1])
                .unwrap_err()
                .contains("taille")
        );
        assert!(
            snes.load_state(&state[..10])
                .unwrap_err()
                .contains("tronqué")
        );
        assert!(snes.load_state(&[]).unwrap_err().contains("tronqué"));
        // Octet excédentaire.
        let mut bad = state.clone();
        bad.push(0);
        assert!(snes.load_state(&bad).unwrap_err().contains("taille"));
        // Corruptions du payload.
        for pos in [STATE_HEADER_LEN, STATE_HEADER_LEN + 17, state.len() - 1] {
            let mut bad = state.clone();
            bad[pos] ^= 0x01;
            let err = snes.load_state(&bad).unwrap_err();
            assert!(err.contains("checksum"), "pos {pos}: {err}");
        }
        // Checksum d'en-tête altéré.
        let mut bad = state.clone();
        bad[14] ^= 0x01;
        let err = snes.load_state(&bad).unwrap_err();
        assert!(err.contains("checksum") || err.contains("taille"));
    }

    #[test]
    fn state_semantic_errors_with_valid_checksum_are_transactional() {
        // Reconstruit une enveloppe valide (taille + checksum recalculés)
        // autour d'un payload corrompu : les validations sémantiques doivent
        // refuser sans modifier l'état courant.
        let build_with_payload = |payload: &[u8]| -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(STATE_MAGIC);
            out.extend_from_slice(&STATE_VERSION.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&fnv1a64(payload).to_le_bytes());
            out.extend_from_slice(payload);
            out
        };
        let cart = rich_lorom();
        let mut snes = Snes::new(cart, None);
        snes.reset();
        advance_frames(&mut snes, 2, &mut Vec::new());
        let state = snes.save_state().unwrap();
        let payload = &state[STATE_HEADER_LEN..];
        let before = state.clone();

        // HaltState invalide (offset payload : 1 région + 16 octets CpuState
        // = 17).
        let mut bad_payload = payload.to_vec();
        bad_payload[17] = 9;
        let err = snes
            .load_state(&build_with_payload(&bad_payload))
            .unwrap_err();
        assert!(err.contains("HaltState"), "{err}");
        assert_eq!(
            snes.save_state().unwrap(),
            before,
            "état modifié malgré erreur"
        );

        // Région inconnue.
        let mut bad_payload = payload.to_vec();
        bad_payload[0] = 7;
        let err = snes
            .load_state(&build_with_payload(&bad_payload))
            .unwrap_err();
        assert!(err.contains("région"), "{err}");
        assert_eq!(snes.save_state().unwrap(), before);

        // Payload tronqué mais enveloppe cohérente (checksum recalculé).
        let err = snes
            .load_state(&build_with_payload(&payload[..payload.len() - 4]))
            .unwrap_err();
        assert!(err.contains("tronqué"), "{err}");
        assert_eq!(snes.save_state().unwrap(), before);
    }

    #[test]
    fn state_load_rejects_other_cartridge_or_region_and_keeps_state() {
        let cart = rich_lorom();
        let mut a = Snes::new(cart, None);
        a.reset();
        advance_frames(&mut a, 2, &mut Vec::new());
        let state_a = a.save_state().unwrap();

        // Même ROM, région forcée différente : refus avant mutation.
        let cart_same = rich_lorom();
        let mut pal = Snes::new(cart_same, Some(Region::Pal));
        pal.reset();
        advance_frames(&mut pal, 1, &mut Vec::new());
        let before_pal = pal.save_state().unwrap();
        let err = pal.load_state(&state_a).unwrap_err();
        assert!(err.contains("région"), "{err}");
        assert_eq!(pal.save_state().unwrap(), before_pal);

        // ROM différente (même taille) : refus par empreinte.
        let mut rom = vec![0u8; 0x8000];
        let h = &mut rom[0x7FC0..0x8000];
        h[0x15] = 0x20;
        h[0x17] = 0x05;
        h[0x18] = 0x01;
        h[0x19] = 0x01;
        let checksum: u16 = 0x1234;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom[0] = 0xEA;
        let cart_other = Cartridge::from_bytes(rom).unwrap();
        let mut other = Snes::new(cart_other, None);
        other.reset();
        let err = other.load_state(&state_a).unwrap_err();
        assert!(err.contains("cartouche"), "{err}");
    }

    #[test]
    fn state_rich_scene_replay_is_bit_identical_with_audio_and_inputs() {
        let mut snes = build_rich_snes();
        let mut audio_warmup = Vec::new();
        advance_frames(&mut snes, 5, &mut audio_warmup);
        // Scène active : audio et PPU/HDMA ont produit du contenu.
        assert!(
            audio_warmup.iter().any(|&s| s != 0),
            "le S-DSP doit produire de l'audio"
        );
        assert!(snes.bus.ppu.vram.iter().any(|&w| w != 0));
        // Snapshot à la frame N.
        let saved = snes.save_state().expect("save_state");
        let hash_saved = snes.frame_hash();

        // Round-trip immédiat : load -> même hash de frame.
        snes.load_state(&saved).expect("load_state");
        assert_eq!(snes.frame_hash(), hash_saved);
        // save -> load -> save est canonique (octet pour octet).
        assert_eq!(snes.save_state().unwrap(), saved);

        // Référence : M frames avec entrées variables, hashes + audio.
        let mut audio_ref = Vec::new();
        let hashes_ref = advance_frames(&mut snes, 12, &mut audio_ref);
        let end_ref = snes.save_state().unwrap();
        assert!(!audio_ref.is_empty());
        assert!(hashes_ref.windows(2).any(|w| w[0] != w[1]));

        // Restaure et rejoue les mêmes M frames : tout doit être identique.
        snes.load_state(&saved).expect("load_state replay");
        let mut audio_replay = Vec::new();
        let hashes_replay = advance_frames(&mut snes, 12, &mut audio_replay);
        let end_replay = snes.save_state().unwrap();
        assert_eq!(hashes_ref, hashes_replay, "hashes de frame divergents");
        assert_eq!(
            audio_ref, audio_replay,
            "audio divergent après restauration"
        );
        assert_eq!(
            end_ref, end_replay,
            "état final divergent (octets) après rejeu"
        );
    }

    #[test]
    fn state_midframe_replay_restores_ppu_pipeline_and_dsp_cursors() {
        let mut snes = build_rich_snes();
        advance_frames(&mut snes, 4, &mut Vec::new());
        // Se place en pleine ligne visible (pipeline BG/sprites en cours,
        // HDMA déjà consommé une partie de la table, S-DSP en cours de bloc).
        while snes.bus.v_line != 100 {
            snes.step();
        }
        assert_eq!(snes.bus.v_line, 100);
        let saved = snes.save_state().unwrap();

        let mut audio_ref = Vec::new();
        let hashes_ref = advance_frames(&mut snes, 2, &mut audio_ref);
        let end_ref = snes.save_state().unwrap();
        assert_eq!(hashes_ref.len(), 2);
        assert!(!audio_ref.is_empty());

        snes.load_state(&saved).unwrap();
        let mut audio_replay = Vec::new();
        let hashes_replay = advance_frames(&mut snes, 2, &mut audio_replay);
        let end_replay = snes.save_state().unwrap();
        assert_eq!(hashes_ref, hashes_replay, "hashes mid-frame divergents");
        assert_eq!(audio_ref, audio_replay, "audio mid-frame divergent");
        assert_eq!(
            end_ref, end_replay,
            "état final divergent après rejeu mid-frame"
        );
    }

    #[test]
    fn state_keeps_attached_recompiled_backend_across_load() {
        let calls = Rc::new(Cell::new(0u64));
        let mut snes = build_rich_snes();
        snes.recompiled = Some(Box::new(MockBackend {
            calls: Rc::clone(&calls),
        }));
        advance_frames(&mut snes, 3, &mut Vec::new());
        let saved = snes.save_state().unwrap();
        let calls_before = calls.get();
        assert!(calls_before > 0);
        // Restaure : le backend reste rattaché et continue d'être appelé.
        snes.load_state(&saved).unwrap();
        assert!(snes.recompiled.is_some());
        let mut audio = Vec::new();
        advance_frames(&mut snes, 2, &mut audio);
        assert!(calls.get() > calls_before);
        // Rejeu identique avec backend attaché vs interpréteur seul : on
        // repart du même snapshot avant de capturer hashes + audio.
        snes.load_state(&saved).unwrap();
        let mut audio2 = Vec::new();
        let hashes_backend = advance_frames(&mut snes, 3, &mut audio2);
        let mut plain = build_rich_snes();
        advance_frames(&mut plain, 3, &mut Vec::new());
        plain.load_state(&saved).unwrap();
        let mut audio_plain = Vec::new();
        let hashes_plain = advance_frames(&mut plain, 3, &mut audio_plain);
        assert_eq!(hashes_backend, hashes_plain);
        assert!(
            audio2 == audio_plain,
            "audio divergent backend vs interpréteur"
        );
        assert!(snes.recompiled.is_some());
    }

    #[test]
    fn state_wai_halt_round_trip() {
        // Programme : LDA #$80 ; STA $4200 ; WAI ; NOP (WAI en attente de NMI).
        let code = [0xA9, 0x80, 0x8D, 0x00, 0x42, 0xCB, 0xEA];
        let mut rom = vec![0u8; 0x8000];
        rom[..code.len()].copy_from_slice(&code);
        let h = &mut rom[0x7FC0..0x8000];
        h[0x15] = 0x20;
        h[0x17] = 0x05;
        h[0x18] = 0x00;
        h[0x19] = 0x01;
        let checksum: u16 = 0x1234;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        let cart = Cartridge::from_bytes(rom).unwrap();
        let mut snes = Snes::new(cart, None);
        snes.reset();
        snes.step(); // LDA
        snes.step(); // STA $4200
        snes.step(); // WAI
        assert_eq!(snes.cpu.halt, HaltState::WaitingInterrupt);
        let saved = snes.save_state().unwrap();
        // Avance jusqu'à la reprise par NMI, capture le hash.
        let mut ref_hashes = Vec::new();
        let target = snes.frames() + 2;
        while snes.frames() < target {
            snes.step();
            if snes.frames() >= 1 {
                ref_hashes.push(snes.frame_hash());
            }
        }
        // Restaure : l'état WAI est restauré, puis même reprise.
        snes.load_state(&saved).unwrap();
        assert_eq!(snes.cpu.halt, HaltState::WaitingInterrupt);
        let mut replay_hashes = Vec::new();
        while snes.frames() < target {
            snes.step();
            if snes.frames() >= 1 {
                replay_hashes.push(snes.frame_hash());
            }
        }
        assert_eq!(ref_hashes, replay_hashes);
    }

    #[test]
    fn state_controllers_mouse_scope_serialization_round_trip() {
        // Vérifie que les états souris/SuperScope/multitap sont restaurés à
        // l'identique (save -> load -> save canonique + lectures série).
        let mut snes = Snes::new(rich_lorom(), None);
        snes.set_port_device(0, InputDevice::Mouse);
        snes.set_port_device(1, InputDevice::SuperScope);
        snes.reset();
        snes.set_mouse_state(0, true, false, 17, -9);
        snes.set_superscope_state(
            1,
            crate::bus::SuperScopeInput {
                x: 123,
                y: 87,
                fire: true,
                cursor: true,
                turbo: false,
                pause: false,
            },
        );
        let saved = snes.save_state().unwrap();
        snes.load_state(&saved).unwrap();
        assert_eq!(snes.save_state().unwrap(), saved);

        // Strobe + lectures série identiques après restauration.
        let mut a = snes;
        a.bus.cpu_write(0x4016, 1);
        a.bus.cpu_write(0x4016, 0);
        let mut reads_a = Vec::new();
        for _ in 0..8 {
            reads_a.push(a.bus.cpu_read(0x4016));
            reads_a.push(a.bus.cpu_read(0x4017));
        }
        let mut b = Snes::new(rich_lorom(), None);
        b.set_port_device(0, InputDevice::Mouse);
        b.set_port_device(1, InputDevice::SuperScope);
        b.reset();
        b.load_state(&saved).unwrap();
        b.bus.cpu_write(0x4016, 1);
        b.bus.cpu_write(0x4016, 0);
        let mut reads_b = Vec::new();
        for _ in 0..8 {
            reads_b.push(b.bus.cpu_read(0x4016));
            reads_b.push(b.bus.cpu_read(0x4017));
        }
        assert_eq!(reads_a, reads_b);
    }

    fn dsp1_state_cart() -> Cartridge {
        let mut rom = vec![0u8; 0x10000];
        rom[0] = 0xEA; // NOP
        let h = &mut rom[0x7FC0..0x8000];
        h[..12].copy_from_slice(b"DSP1 STATE  ");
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

    #[test]
    fn state_reads_v3_rejects_v2_and_roundtrips_dsp1_protocol() {
        let mut base = Snes::new(rich_lorom(), None);
        base.reset();
        let base_state = base.save_state().unwrap();
        // Sans coprocesseur, le payload n'a pas changé depuis la v3 : lisible.
        for version in STATE_VERSION_MIN..STATE_VERSION {
            let mut old = base_state.clone();
            old[8..10].copy_from_slice(&version.to_le_bytes());
            base.load_state(&old).unwrap();
        }
        for old_version in [1, 2, STATE_VERSION + 1] {
            let mut old = base_state.clone();
            old[8..10].copy_from_slice(&old_version.to_le_bytes());
            let err = base.load_state(&old).unwrap_err();
            assert!(err.contains("version"), "{err}");
        }

        let mut a = Snes::new(dsp1_state_cart(), None);
        a.reset();
        assert!(a.bus.dsp1.is_some());
        // Commande multiply 0x00 + premier mot 0x4000 + octet bas du second
        // mot : transaction volontairement laissée en cours de collecte.
        for byte in [0x00, 0x00, 0x40, 0x00] {
            a.bus.cpu_write(0x20_8000, byte);
        }
        assert_eq!(
            a.bus.dsp1.as_ref().unwrap().phase(),
            crate::dsp1::Dsp1Phase::Input
        );
        let saved = a.save_state().unwrap();

        let mut b = Snes::new(dsp1_state_cart(), None);
        b.reset();
        // L'état du HLE a changé en v5.
        for version in [3u16, 4] {
            let mut old = saved.clone();
            old[8..10].copy_from_slice(&version.to_le_bytes());
            assert!(b.load_state(&old).unwrap_err().contains("coprocesseur"));
        }
        b.load_state(&saved).unwrap();
        assert_eq!(b.save_state().unwrap(), saved, "save->load->save canonique");
        assert_eq!(
            b.bus.dsp1.as_ref().unwrap().phase(),
            crate::dsp1::Dsp1Phase::Input
        );

        // Termine la transaction sur les deux machines et compare les sorties.
        for machine in [&mut a, &mut b] {
            machine.bus.cpu_write(0x20_8000, 0x40);
        }
        let out_a = [
            a.bus.cpu_read(0x20_8000),
            a.bus.cpu_read(0x20_8000),
            a.bus.cpu_read(0x20_8000),
        ];
        let out_b = [
            b.bus.cpu_read(0x20_8000),
            b.bus.cpu_read(0x20_8000),
            b.bus.cpu_read(0x20_8000),
        ];
        assert_eq!(out_a, [0x00, 0x20, 0x80]);
        assert_eq!(out_b, out_a);
        assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());

        // Même ROM mais coprocesseur désactivé : état refusé sans mutation.
        let mut plain = Snes::new(
            dsp1_state_cart().with_coprocessor(crate::cartridge::Coprocessor::None),
            None,
        );
        plain.reset();
        let before = plain.save_state().unwrap();
        let err = plain.load_state(&saved).unwrap_err();
        assert!(err.contains("coprocesseur"), "{err}");
        assert_eq!(plain.save_state().unwrap(), before);
    }

    #[test]
    fn state_roundtrips_nec_dsp_and_refuses_engine_mismatch() {
        let machine = |firmware: bool| {
            let mut cart = dsp1_state_cart();
            if firmware {
                cart.firmware = Some(crate::necdsp::test_firmware());
            }
            let mut snes = Snes::new(cart, None);
            snes.reset();
            snes
        };
        let mut a = machine(true);
        assert!(a.bus.necdsp.is_some() && a.bus.dsp1.is_none());
        // Transaction coupée au milieu du second mot : $4000 * $4000.
        for byte in [0x00, 0x40, 0x00] {
            for _ in 0..16 {
                a.step();
            }
            assert_eq!(a.bus.cpu_read(0x20_C000) & 0x80, 0x80);
            a.bus.cpu_write(0x20_8000, byte);
        }
        let saved = a.save_state().unwrap();
        let mut b = machine(true);
        // Avec firmware, la v4 reste relue.
        let mut v4 = saved.clone();
        v4[8..10].copy_from_slice(&4u16.to_le_bytes());
        b.load_state(&v4).unwrap();
        assert_eq!(b.save_state().unwrap(), saved);
        for machine in [&mut a, &mut b] {
            machine.bus.cpu_write(0x20_8000, 0x40);
            for _ in 0..16 {
                machine.step();
            }
            let out = [
                machine.bus.cpu_read(0x20_8000),
                machine.bus.cpu_read(0x20_8000),
            ];
            assert_eq!(out, [0x00, 0x20]);
        }
        assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());

        // Un état µPD77C25 exige le firmware, et inversement.
        let mut hle = machine(false);
        let hle_state = hle.save_state().unwrap();
        assert!(hle.load_state(&saved).unwrap_err().contains("firmware"));
        assert_eq!(hle.save_state().unwrap(), hle_state);
        assert!(a.load_state(&hle_state).unwrap_err().contains("firmware"));
    }

    #[test]
    fn state_roundtrip_preserves_ppu_open_bus_latches_and_cgram_flipflop() {
        let mut a = Snes::new(rich_lorom(), None);
        a.reset();
        a.bus.cpu_write(0x2100, 0x80); // forced blank
        a.bus.ppu.oam_internal = 0x40;
        a.bus.ppu.oam[0x40] = 0x9C;
        assert_eq!(a.bus.cpu_read(0x2138), 0x9C);
        assert_eq!(a.bus.ppu.ppu1_open_bus, 0x9C);

        a.bus.cpu_write(0x2121, 0x00);
        a.bus.cpu_write(0x2122, 0x21);
        a.bus.cpu_write(0x2122, 0x43);
        a.bus.cpu_write(0x2121, 0x00);
        assert_eq!(a.bus.cpu_read(0x213B), 0x21); // bas, flip-flop -> haut
        assert_eq!(a.bus.ppu.ppu2_open_bus, 0x21);
        a.bus.ppu.slhv_latch = true;
        a.bus.ppu.ophct = 0x0123;
        a.bus.ppu.opvct = 0x0045;
        a.bus.ppu.ophct_toggle = true;
        a.bus.ppu.opvct_toggle = false;

        let saved = a.save_state().unwrap();
        let mut b = Snes::new(rich_lorom(), None);
        b.reset();
        b.load_state(&saved).unwrap();
        assert_eq!(b.save_state().unwrap(), saved, "save->load->save canonique");
        assert_eq!(b.bus.ppu.ppu1_open_bus, 0x9C);
        assert_eq!(b.bus.ppu.ppu2_open_bus, 0x21);
        assert!(b.bus.ppu.slhv_latch);
        assert_eq!(b.bus.ppu.ophct, 0x0123);
        assert_eq!(b.bus.ppu.opvct, 0x0045);
        assert!(b.bus.ppu.ophct_toggle);
        assert!(!b.bus.ppu.opvct_toggle);
        assert!(b.bus.ppu.cgram_byte);

        // L'open bus PPU1 restauré est utilisé par les miroirs même si
        // l'open bus CPU externe diffère.
        b.bus.open_bus = 0x55;
        assert_eq!(b.bus.cpu_read(0x2104), 0x9C);
        // Le flip-flop CGRAM restauré en phase haute lit bien l'octet haut.
        assert_eq!(b.bus.cpu_read(0x213B), 0x43);
        assert!(!b.bus.ppu.cgram_byte);
    }
}

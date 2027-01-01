//! Interpréteur du NEC µPD77C25, la puce des coprocesseurs DSP-1/2/3/4.
//!
//! Le firmware (8 Kio : 2048 instructions de 24 bits puis 1024 mots de
//! données) est fourni par l'utilisateur et n'est jamais embarqué (voir
//! `docs/DSP1.md`). Sans firmware, le DSP-1 retombe sur le HLE [`crate::dsp1`].
//!
//! Jeu d'instructions réécrit d'après la documentation du µPD77C25 : mots
//! `OP`/`RT` (opération ALU + transfert), `JP` (saut) et `LD` (immédiat).
//! La puce exécute une instruction par cycle à 7,6 MHz ; elle est rattrapée à
//! chaque accès hôte, ce qui reste déterministe.

use std::fmt;
use std::sync::Arc;

use crate::state::{StateReader, StateWriter};

/// Taille d'un dump combiné programme + données.
pub const FIRMWARE_SIZE: usize = 0x2000;
/// Fréquence d'exécution (une instruction par cycle).
pub const CLOCK_HZ: u64 = 7_600_000;

const PROGRAM_WORDS: usize = 2048;
const DATA_WORDS: usize = 1024;
const RAM_WORDS: usize = 256;
const PC_MASK: u16 = (PROGRAM_WORDS - 1) as u16;
const RP_MASK: u16 = (DATA_WORDS - 1) as u16;
const STACK_LEVELS: usize = 4;

// Registre de statut SR.
const SR_RQM: u16 = 0x8000;
const SR_DRS: u16 = 0x1000;
const SR_DRC: u16 = 0x0400;
/// Bits de SR modifiables par le programme (RQM et DRS sont matériels).
const SR_WRITABLE: u16 = 0x6F83;

/// Programme et table de données d'un µPD77C25.
#[derive(Clone, PartialEq, Eq)]
pub struct NecFirmware {
    program: Vec<u32>,
    data: Vec<u16>,
}

impl fmt::Debug for NecFirmware {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NecFirmware { .. }")
    }
}

impl NecFirmware {
    /// Décode un dump combiné little-endian de 8 Kio.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != FIRMWARE_SIZE {
            return Err(format!(
                "firmware DSP invalide : {} octets (attendu {FIRMWARE_SIZE})",
                bytes.len()
            ));
        }
        let (program, data) = bytes.split_at(PROGRAM_WORDS * 3);
        Ok(Self {
            program: program
                .chunks_exact(3)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]))
                .collect(),
            data: data
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect(),
        })
    }
}

/// Drapeaux d'un accumulateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Flags {
    s0: bool,
    s1: bool,
    z: bool,
    c: bool,
    ov0: bool,
    ov1: bool,
}

impl Flags {
    fn to_u8(self) -> u8 {
        (self.s0 as u8)
            | (self.s1 as u8) << 1
            | (self.z as u8) << 2
            | (self.c as u8) << 3
            | (self.ov0 as u8) << 4
            | (self.ov1 as u8) << 5
    }

    fn from_u8(v: u8) -> Result<Self, String> {
        if v & 0xC0 != 0 {
            return Err(format!("état DSP invalide : drapeaux ${v:02X}"));
        }
        let bit = |n: u8| v & (1 << n) != 0;
        Ok(Self {
            s0: bit(0),
            s1: bit(1),
            z: bit(2),
            c: bit(3),
            ov0: bit(4),
            ov1: bit(5),
        })
    }
}

/// État complet de la puce (le firmware, immuable, est partagé).
#[derive(Debug, Clone)]
pub struct NecDsp {
    firmware: Arc<NecFirmware>,
    ram: [u16; RAM_WORDS],
    stack: [u16; STACK_LEVELS],
    sp: u8,
    pc: u16,
    rp: u16,
    dp: u8,
    /// Accumulateurs A et B et leurs drapeaux.
    acc: [u16; 2],
    flags: [Flags; 2],
    k: u16,
    l: u16,
    m: u16,
    n: u16,
    tr: u16,
    trb: u16,
    sr: u16,
    dr: u16,
    so: u16,
    /// Instructions exécutées depuis le reset.
    cycles: u64,
}

impl NecDsp {
    pub fn new(firmware: Arc<NecFirmware>) -> Self {
        Self {
            firmware,
            ram: [0; RAM_WORDS],
            stack: [0; STACK_LEVELS],
            sp: 0,
            pc: 0,
            rp: RP_MASK,
            dp: 0,
            acc: [0; 2],
            flags: [Flags::default(); 2],
            k: 0,
            l: 0,
            m: 0,
            n: 0,
            tr: 0,
            trb: 0,
            sr: 0,
            dr: 0,
            so: 0,
            cycles: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(Arc::clone(&self.firmware));
    }

    /// Exécute la puce jusqu'à l'instant `master` de l'horloge SNES.
    pub fn run_until(&mut self, master: u64, master_hz: u32) {
        let target = (master as u128 * CLOCK_HZ as u128 / master_hz as u128) as u64;
        while self.cycles < target {
            // Attente de l'hôte (`JRQM $`) : rien ne change avant un accès DR.
            if self.sr & SR_RQM != 0 {
                let op = self.firmware.program[self.pc as usize];
                if op >> 22 == 2
                    && (op >> 13) & 0x1FF == 0x0BE
                    && (op >> 2) as u16 & PC_MASK == self.pc
                {
                    self.cycles = target;
                    return;
                }
            }
            self.step();
        }
    }

    // ------------------------------------------------------- ports hôte

    /// Lecture du registre de statut : octet haut de SR.
    pub fn read_status(&self) -> u8 {
        (self.sr >> 8) as u8
    }

    /// Lecture du registre de données (8 bits, ou 16 bits octet bas d'abord).
    pub fn read_data(&mut self) -> u8 {
        let high = self.advance_transfer();
        if high {
            (self.dr >> 8) as u8
        } else {
            self.dr as u8
        }
    }

    /// Écriture du registre de données (même séquencement que la lecture).
    pub fn write_data(&mut self, value: u8) {
        let high = self.advance_transfer();
        if high {
            self.dr = (self.dr & 0x00FF) | (value as u16) << 8;
        } else {
            self.dr = (self.dr & 0xFF00) | value as u16;
        }
    }

    /// Fait avancer le transfert DR ; renvoie vrai pour l'octet haut.
    fn advance_transfer(&mut self) -> bool {
        if self.sr & SR_DRC != 0 {
            self.sr &= !SR_RQM;
            false
        } else if self.sr & SR_DRS == 0 {
            self.sr |= SR_DRS;
            false
        } else {
            self.sr &= !(SR_RQM | SR_DRS);
            true
        }
    }

    // ------------------------------------------------------- exécution

    fn step(&mut self) {
        let op = self.firmware.program[self.pc as usize];
        self.pc = (self.pc + 1) & PC_MASK;
        self.cycles += 1;
        match op >> 22 {
            0 => self.exec_op(op),
            1 => {
                self.exec_op(op);
                self.sp = (self.sp + STACK_LEVELS as u8 - 1) % STACK_LEVELS as u8;
                self.pc = self.stack[self.sp as usize];
            }
            2 => self.exec_jump(op),
            _ => self.store((op & 15) as u8, (op >> 6) as u16),
        }
        // Le multiplieur recalcule K*L à chaque cycle : M = bits 30-15, N = bits
        // 14-0 suivis d'un zéro.
        let product = (self.k as i16 as i32) * (self.l as i16 as i32);
        self.m = (product >> 15) as u16;
        self.n = (product << 1) as u16;
    }

    fn exec_op(&mut self, op: u32) {
        let dst = (op & 15) as u8;
        let idb = self.source(((op >> 4) & 15) as u8);
        let alu = ((op >> 16) & 15) as u8;
        if alu != 0 {
            let operand = match (op >> 20) & 3 {
                0 => self.ram[self.dp as usize],
                1 => idb,
                2 => self.m,
                _ => self.n,
            };
            self.exec_alu(alu, ((op >> 15) & 1) as usize, operand);
        }
        self.store(dst, idb);
        // Un chargement explicite de DP ou RP l'emporte sur son ajustement.
        if dst != 4 {
            let low = self.dp & 0x0F;
            let low = match (op >> 13) & 3 {
                1 => low.wrapping_add(1) & 0x0F,
                2 => low.wrapping_sub(1) & 0x0F,
                3 => 0,
                _ => low,
            };
            self.dp = ((self.dp & 0xF0) | low) ^ (((op >> 9) & 15) as u8) << 4;
        }
        if dst != 5 && op & 0x100 != 0 {
            self.rp = self.rp.wrapping_sub(1) & RP_MASK;
        }
    }

    fn source(&mut self, src: u8) -> u16 {
        match src {
            0 => self.trb,
            1 => self.acc[0],
            2 => self.acc[1],
            3 => self.tr,
            4 => self.dp as u16,
            5 => self.rp,
            6 => self.firmware.data[self.rp as usize],
            // SGN : valeur de saturation selon le signe de l'accumulateur A.
            7 => 0x8000 - self.flags[0].s1 as u16,
            8 => {
                self.sr |= SR_RQM;
                self.dr
            }
            9 => self.dr,
            10 => self.sr,
            // Entrée série : non câblée sur les cartouches SNES.
            11 | 12 => 0,
            13 => self.k,
            14 => self.l,
            _ => self.ram[self.dp as usize],
        }
    }

    fn store(&mut self, dst: u8, value: u16) {
        match dst {
            0 => {}
            1 => self.acc[0] = value,
            2 => self.acc[1] = value,
            3 => self.tr = value,
            4 => self.dp = value as u8,
            5 => self.rp = value & RP_MASK,
            6 => {
                self.dr = value;
                self.sr |= SR_RQM;
            }
            7 => self.sr = (self.sr & !SR_WRITABLE) | (value & SR_WRITABLE),
            8 | 9 => self.so = value,
            10 => self.k = value,
            11 => {
                self.k = value;
                self.l = self.firmware.data[self.rp as usize];
            }
            12 => {
                self.l = value;
                self.k = self.ram[(self.dp | 0x40) as usize];
            }
            13 => self.l = value,
            14 => self.trb = value,
            _ => self.ram[self.dp as usize] = value,
        }
    }

    /// Opération ALU sur l'accumulateur `sel` ; la retenue entrante vient de
    /// l'autre accumulateur.
    fn exec_alu(&mut self, alu: u8, sel: usize, operand: u16) {
        let q = self.acc[sel];
        let carry_in = self.flags[sel ^ 1].c;
        let mut flags = self.flags[sel];
        let p = if matches!(alu, 8 | 9) { 1 } else { operand };
        let (r, carry, overflow) = match alu {
            1 => (q | p, false, false),
            2 => (q & p, false, false),
            3 => (q ^ p, false, false),
            // SUB, SBB, DEC.
            4 | 6 | 8 => {
                let borrow = (alu == 6 && carry_in) as u32;
                let wide = (q as u32).wrapping_sub(p as u32).wrapping_sub(borrow);
                let r = wide as u16;
                (r, wide > 0xFFFF, (q ^ p) & (q ^ r) & 0x8000 != 0)
            }
            // ADD, ADC, INC.
            5 | 7 | 9 => {
                let wide = q as u32 + p as u32 + (alu == 7 && carry_in) as u32;
                let r = wide as u16;
                (r, wide > 0xFFFF, !(q ^ p) & (q ^ r) & 0x8000 != 0)
            }
            10 => (!q, false, false),
            11 => (((q as i16) >> 1) as u16, q & 1 != 0, false),
            12 => (q << 1 | carry_in as u16, q & 0x8000 != 0, false),
            13 => (q << 2 | 0x3, false, false),
            14 => (q << 4 | 0xF, false, false),
            _ => (q.rotate_left(8), false, false),
        };
        flags.s0 = r & 0x8000 != 0;
        flags.z = r == 0;
        flags.c = carry;
        flags.ov0 = overflow;
        // OV1/S1 suivent jusqu'à trois additions successives : S1 garde le
        // signe du premier débordement, qu'un débordement opposé annule.
        if !flags.ov1 {
            flags.s1 = flags.s0;
        }
        flags.ov1 = match alu {
            4..=9 if overflow && flags.ov1 => flags.s0 == flags.s1,
            4..=9 => overflow || flags.ov1,
            _ => false,
        };
        self.flags[sel] = flags;
        self.acc[sel] = r;
    }

    fn exec_jump(&mut self, op: u32) {
        let target = (op >> 2) as u16 & PC_MASK;
        let [a, b] = self.flags;
        let low = self.dp & 0x0F;
        let rqm = self.sr & SR_RQM != 0;
        let taken = match (op >> 13) & 0x1FF {
            0x000 => {
                self.pc = self.so & PC_MASK;
                return;
            }
            0x080 => !a.c,
            0x082 => a.c,
            0x084 => !b.c,
            0x086 => b.c,
            0x088 => !a.z,
            0x08A => a.z,
            0x08C => !b.z,
            0x08E => b.z,
            0x090 => !a.ov0,
            0x092 => a.ov0,
            0x094 => !b.ov0,
            0x096 => b.ov0,
            0x098 => !a.ov1,
            0x09A => a.ov1,
            0x09C => !b.ov1,
            0x09E => b.ov1,
            0x0A0 => !a.s0,
            0x0A2 => a.s0,
            0x0A4 => !b.s0,
            0x0A6 => b.s0,
            0x0A8 => !a.s1,
            0x0AA => a.s1,
            0x0AC => !b.s1,
            0x0AE => b.s1,
            0x0B0 => low == 0,
            0x0B1 => low != 0,
            0x0B2 => low == 0x0F,
            0x0B3 => low != 0x0F,
            // Liaison série inactive : SIACK et SOACK restent à 0.
            0x0B4 | 0x0B8 => true,
            0x0B6 | 0x0BA => false,
            0x0BC => !rqm,
            0x0BE => rqm,
            0x100 | 0x101 => true,
            0x140 | 0x141 => {
                self.stack[self.sp as usize] = self.pc;
                self.sp = (self.sp + 1) % STACK_LEVELS as u8;
                true
            }
            _ => false,
        };
        if taken {
            self.pc = target;
        }
    }

    // ------------------------------------------------------- save states

    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        for &word in &self.ram {
            w.u16(word);
        }
        for &word in &self.stack {
            w.u16(word);
        }
        w.u8(self.sp);
        w.u8(self.dp);
        for word in [
            self.pc,
            self.rp,
            self.acc[0],
            self.acc[1],
            self.k,
            self.l,
            self.m,
            self.n,
            self.tr,
            self.trb,
            self.sr,
            self.dr,
            self.so,
        ] {
            w.u16(word);
        }
        w.u8(self.flags[0].to_u8());
        w.u8(self.flags[1].to_u8());
        w.u64(self.cycles);
    }

    pub(crate) fn read_state(
        r: &mut StateReader,
        firmware: Arc<NecFirmware>,
    ) -> Result<Self, String> {
        let mut dsp = Self::new(firmware);
        for word in &mut dsp.ram {
            *word = r.u16()?;
        }
        for word in &mut dsp.stack {
            *word = r.u16()?;
        }
        dsp.sp = r.u8()?;
        dsp.dp = r.u8()?;
        let [acc_a, acc_b] = &mut dsp.acc;
        for word in [
            &mut dsp.pc,
            &mut dsp.rp,
            acc_a,
            acc_b,
            &mut dsp.k,
            &mut dsp.l,
            &mut dsp.m,
            &mut dsp.n,
            &mut dsp.tr,
            &mut dsp.trb,
            &mut dsp.sr,
            &mut dsp.dr,
            &mut dsp.so,
        ] {
            *word = r.u16()?;
        }
        dsp.flags[0] = Flags::from_u8(r.u8()?)?;
        dsp.flags[1] = Flags::from_u8(r.u8()?)?;
        dsp.cycles = r.u64()?;
        if dsp.sp as usize >= STACK_LEVELS
            || dsp.pc > PC_MASK
            || dsp.rp > RP_MASK
            || dsp.stack.iter().any(|&pc| pc > PC_MASK)
        {
            return Err("état DSP invalide : registre hors bornes".to_string());
        }
        Ok(dsp)
    }
}

/// Firmware synthétique de test : multiplie deux mots Q15 reçus de l'hôte.
#[cfg(test)]
pub(crate) fn test_firmware() -> Arc<NecFirmware> {
    const JRQM: u32 = 0x0BE;
    let jp = |cond: u32, to: u32| 2 << 22 | cond << 13 | to << 2;
    let op = |src: u32, dst: u32| src << 4 | dst;
    let program = [
        op(8, 0),          // 0 : DR -> rien, demande le premier mot (RQM)
        jp(JRQM, 1),       // 1 : attend l'hôte
        op(8, 10),         // 2 : DR -> K, RQM
        jp(JRQM, 3),       // 3
        op(9, 13),         // 4 : DR -> L
        2 << 20 | 5 << 16, // 5 : A += M
        op(1, 6),          // 6 : A -> DR, RQM
        jp(JRQM, 7),       // 7 : attend la lecture
        3 << 20 | 3 << 16, // 8 : A ^= N (occupe l'ALU)
        1 << 20 | 2 << 16, // 9 : A &= TRB (0) -> A = 0
        jp(0x100, 0),      // 10 : recommence
    ];
    let mut bytes = vec![0u8; FIRMWARE_SIZE];
    for (i, word) in program.iter().enumerate() {
        bytes[i * 3..i * 3 + 3].copy_from_slice(&word.to_le_bytes()[..3]);
    }
    Arc::new(NecFirmware::from_bytes(&bytes).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dsp() -> NecDsp {
        NecDsp::new(test_firmware())
    }

    fn alu(dsp: &mut NecDsp, op: u8, q: u16, p: u16) -> (u16, Flags) {
        dsp.acc[0] = q;
        dsp.exec_alu(op, 0, p);
        (dsp.acc[0], dsp.flags[0])
    }

    #[test]
    fn firmware_size_is_checked_and_words_are_little_endian() {
        assert!(NecFirmware::from_bytes(&[0; 100]).is_err());
        let mut bytes = vec![0u8; FIRMWARE_SIZE];
        bytes[..3].copy_from_slice(&[0x12, 0x34, 0x56]);
        bytes[0x1800..0x1802].copy_from_slice(&[0xCD, 0xAB]);
        let fw = NecFirmware::from_bytes(&bytes).unwrap();
        assert_eq!(fw.program[0], 0x56_3412);
        assert_eq!(fw.data[0], 0xABCD);
    }

    #[test]
    fn host_protocol_multiplies_and_waits_for_rqm() {
        let mut d = dsp();
        assert_eq!(d.read_status() & 0x80, 0);
        let mut now = 0;
        let mut run = |d: &mut NecDsp| {
            now += 1_000;
            d.run_until(now, 21_477_270);
        };
        for (x, y, expected) in [
            (0x4000i16, 0x4000i16, 0x2000i16),
            (-0x4000, 0x2000, -0x1000),
        ] {
            for byte in [x.to_le_bytes(), y.to_le_bytes()].concat() {
                run(&mut d);
                assert_ne!(d.read_status() & 0x80, 0, "RQM attendu");
                d.write_data(byte);
            }
            assert_eq!(d.read_status() & 0x80, 0, "RQM acquitté par l'octet haut");
            run(&mut d);
            let out = i16::from_le_bytes([d.read_data(), d.read_data()]);
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn idle_skip_is_equivalent_to_stepping() {
        let mut a = dsp();
        let mut b = dsp();
        a.run_until(21_477, 21_477_270);
        while b.cycles < a.cycles {
            b.step();
        }
        let dump = |d: &NecDsp| {
            let mut w = StateWriter::new();
            d.write_state(&mut w);
            w.into_bytes()
        };
        assert_eq!(a.cycles, 7_599);
        assert_eq!(dump(&a), dump(&b));
        let bytes = dump(&a);
        let restored = NecDsp::read_state(&mut StateReader::new(&bytes), test_firmware()).unwrap();
        assert_eq!(dump(&restored), bytes);
    }

    #[test]
    fn alu_results_and_carries() {
        let mut d = dsp();
        assert_eq!(alu(&mut d, 5, 0xFFFF, 1).0, 0);
        assert!(d.flags[0].c && d.flags[0].z && !d.flags[0].ov0);
        let (r, f) = alu(&mut d, 4, 0, 1);
        assert_eq!(r, 0xFFFF);
        assert!(f.c && f.s0 && !f.ov0);
        assert_eq!(alu(&mut d, 11, 0x8001, 0).0, 0xC000);
        assert!(d.flags[0].c);
        d.flags[1].c = true;
        assert_eq!(alu(&mut d, 7, 1, 2).0, 4);
        assert_eq!(alu(&mut d, 6, 5, 2).0, 2);
        assert_eq!(alu(&mut d, 12, 0x4000, 0).0, 0x8001);
        assert_eq!(alu(&mut d, 13, 1, 0).0, 7);
        assert_eq!(alu(&mut d, 14, 1, 0).0, 0x1F);
        assert_eq!(alu(&mut d, 15, 0x1234, 0).0, 0x3412);
    }

    #[test]
    fn overflow_flags_track_direction_and_cancel() {
        let mut d = dsp();
        // Débordement positif : SGN sature à $7FFF.
        let (_, f) = alu(&mut d, 5, 0x7FFF, 1);
        assert!(f.ov0 && f.ov1 && f.s1);
        assert_eq!(d.source(7), 0x7FFF);
        // Débordement opposé : OV1 revient à 0.
        let (r, f) = alu(&mut d, 4, 0x8000, 1);
        assert_eq!(r, 0x7FFF);
        assert!(f.ov0 && !f.ov1);
        // Débordement négatif : SGN sature à $8000.
        alu(&mut d, 1, 0, 0);
        let (_, f) = alu(&mut d, 5, 0x8000, 0xFFFF);
        assert!(f.ov1 && !f.s1);
        assert_eq!(d.source(7), 0x8000);
    }

    #[test]
    fn call_and_return_use_a_four_level_stack() {
        let mut d = dsp();
        d.pc = 5;
        d.exec_jump(2 << 22 | 0x140 << 13 | 0x123 << 2);
        assert_eq!((d.pc, d.sp, d.stack[0]), (0x123, 1, 5));
        for _ in 0..3 {
            d.exec_jump(2 << 22 | 0x140 << 13);
        }
        assert_eq!(d.sp, 0);
    }
}

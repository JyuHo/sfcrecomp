//! Implémentation de l'interpréteur 65816 (cycles, bus, drapeaux, BCD).

use super::cycle_flags::{E as CF_E, L as CF_L, M as CF_M, RWB, VDA, VPA, VPB, X as CF_X};
use super::{
    CpuBus, CpuState, Cycle, FLAG_C, FLAG_D, FLAG_I, FLAG_M, FLAG_N, FLAG_V, FLAG_X, FLAG_Z,
    HaltState,
};

/// Opération décodée d'un opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::upper_case_acronyms)]
pub enum Op {
    Brk,
    Cop,
    Wdm,
    Ora,
    And,
    Eor,
    Adc,
    Sbc,
    Cmp,
    Lda,
    Sta,
    Asl,
    Rol,
    Lsr,
    Ror,
    Inc,
    Dec,
    IncA,
    DecA,
    Bit,
    Tsb,
    Trb,
    Stz,
    Ldx,
    Ldy,
    Stx,
    Sty,
    Cpx,
    Cpy,
    Bpl,
    Bmi,
    Bvc,
    Bvs,
    Bcc,
    Bcs,
    Bne,
    Beq,
    Bra,
    Brl,
    Clc,
    Sec,
    Cli,
    Sei,
    Clv,
    Cld,
    Sed,
    Rep,
    Sep,
    Nop,
    Xba,
    Xce,
    Php,
    Plp,
    Pha,
    Pla,
    Phx,
    Plx,
    Phy,
    Ply,
    Phb,
    Plb,
    Phk,
    Phd,
    Pld,
    Pea,
    Pei,
    Per,
    Jmp,
    Jml,
    Jsr,
    Jsl,
    Rts,
    Rtl,
    Rti,
    JsrIndX,
    Wai,
    Stp,
    Inx,
    Dex,
    Iny,
    Dey,
    Tcs,
    Tsc,
    Tcd,
    Tdc,
    Tax,
    Txa,
    Tay,
    Tya,
    Tsx,
    Txs,
    Txy,
    Tyx,
    Mvn,
    Mvp,
}

/// Mode d'adressage décodé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddrMode {
    /// Impliqué / registre (2 cycles : opcode + cycle interne).
    Imp,
    /// Accumulateur (2 cycles).
    Acc,
    /// Immédiat (largeur selon l'opération / les drapeaux M ou X).
    Imm,
    Dp,
    DpX,
    DpY,
    DpS,
    DpInd,
    DpIndX,
    DpIndY,
    DpLong,
    DpLongY,
    DpSY,
    Abs,
    AbsX,
    AbsY,
    Long,
    LongX,
    Rel8,
    Rel16,
    Block,
    /// Opération spéciale avec séquence de cycles dédiée.
    Special,
}

use AddrMode::*;
use Op::*;

/// Décode un opcode 65816 en (opération, mode d'adressage).
pub fn decode(opcode: u8) -> (Op, AddrMode) {
    match opcode {
        // Rangée 0x00
        0x00 => (Brk, Special),
        0x01 => (Ora, DpIndX),
        0x02 => (Cop, Special),
        0x03 => (Ora, DpS),
        0x04 => (Tsb, Dp),
        0x05 => (Ora, Dp),
        0x06 => (Asl, Dp),
        0x07 => (Ora, DpLong),
        0x08 => (Php, Imp),
        0x09 => (Ora, Imm),
        0x0A => (Asl, Acc),
        0x0B => (Phd, Imp),
        0x0C => (Tsb, Abs),
        0x0D => (Ora, Abs),
        0x0E => (Asl, Abs),
        0x0F => (Ora, Long),
        // Rangée 0x10
        0x10 => (Bpl, Rel8),
        0x11 => (Ora, DpIndY),
        0x12 => (Ora, DpInd),
        0x13 => (Ora, DpSY),
        0x14 => (Trb, Dp),
        0x15 => (Ora, DpX),
        0x16 => (Asl, DpX),
        0x17 => (Ora, DpLongY),
        0x18 => (Clc, Imp),
        0x19 => (Ora, AbsY),
        0x1A => (IncA, Acc),
        0x1B => (Tcs, Imp),
        0x1C => (Trb, Abs),
        0x1D => (Ora, AbsX),
        0x1E => (Asl, AbsX),
        0x1F => (Ora, LongX),
        // Rangée 0x20
        0x20 => (Jsr, Special),
        0x21 => (And, DpIndX),
        0x22 => (Jsl, Special),
        0x23 => (And, DpS),
        0x24 => (Bit, Dp),
        0x25 => (And, Dp),
        0x26 => (Rol, Dp),
        0x27 => (And, DpLong),
        0x28 => (Plp, Imp),
        0x29 => (And, Imm),
        0x2A => (Rol, Acc),
        0x2B => (Pld, Imp),
        0x2C => (Bit, Abs),
        0x2D => (And, Abs),
        0x2E => (Rol, Abs),
        0x2F => (And, Long),
        // Rangée 0x30
        0x30 => (Bmi, Rel8),
        0x31 => (And, DpIndY),
        0x32 => (And, DpInd),
        0x33 => (And, DpSY),
        0x34 => (Bit, DpX),
        0x35 => (And, DpX),
        0x36 => (Rol, DpX),
        0x37 => (And, DpLongY),
        0x38 => (Sec, Imp),
        0x39 => (And, AbsY),
        0x3A => (DecA, Acc),
        0x3B => (Tsc, Imp),
        0x3C => (Bit, AbsX),
        0x3D => (And, AbsX),
        0x3E => (Rol, AbsX),
        0x3F => (And, LongX),
        // Rangée 0x40
        0x40 => (Rti, Imp),
        0x41 => (Eor, DpIndX),
        0x42 => (Wdm, Special),
        0x43 => (Eor, DpS),
        0x44 => (Mvp, Block),
        0x45 => (Eor, Dp),
        0x46 => (Lsr, Dp),
        0x47 => (Eor, DpLong),
        0x48 => (Pha, Imp),
        0x49 => (Eor, Imm),
        0x4A => (Lsr, Acc),
        0x4B => (Phk, Imp),
        0x4C => (Jmp, Abs),
        0x4D => (Eor, Abs),
        0x4E => (Lsr, Abs),
        0x4F => (Eor, Long),
        // Rangée 0x50
        0x50 => (Bvc, Rel8),
        0x51 => (Eor, DpIndY),
        0x52 => (Eor, DpInd),
        0x53 => (Eor, DpSY),
        0x54 => (Mvn, Block),
        0x55 => (Eor, DpX),
        0x56 => (Lsr, DpX),
        0x57 => (Eor, DpLongY),
        0x58 => (Cli, Imp),
        0x59 => (Eor, AbsY),
        0x5A => (Phy, Imp),
        0x5B => (Tcd, Imp),
        0x5C => (Jml, Special),
        0x5D => (Eor, AbsX),
        0x5E => (Lsr, AbsX),
        0x5F => (Eor, LongX),
        // Rangée 0x60
        0x60 => (Rts, Imp),
        0x61 => (Adc, DpIndX),
        0x62 => (Per, Rel16),
        0x63 => (Adc, DpS),
        0x64 => (Stz, Dp),
        0x65 => (Adc, Dp),
        0x66 => (Ror, Dp),
        0x67 => (Adc, DpLong),
        0x68 => (Pla, Imp),
        0x69 => (Adc, Imm),
        0x6A => (Ror, Acc),
        0x6B => (Rtl, Imp),
        0x6C => (Jmp, Special),
        0x6D => (Adc, Abs),
        0x6E => (Ror, Abs),
        0x6F => (Adc, Long),
        // Rangée 0x70
        0x70 => (Bvs, Rel8),
        0x71 => (Adc, DpIndY),
        0x72 => (Adc, DpInd),
        0x73 => (Adc, DpSY),
        0x74 => (Stz, DpX),
        0x75 => (Adc, DpX),
        0x76 => (Ror, DpX),
        0x77 => (Adc, DpLongY),
        0x78 => (Sei, Imp),
        0x79 => (Adc, AbsY),
        0x7A => (Ply, Imp),
        0x7B => (Tdc, Imp),
        0x7C => (Jmp, Special),
        0x7D => (Adc, AbsX),
        0x7E => (Ror, AbsX),
        0x7F => (Adc, LongX),
        // Rangée 0x80
        0x80 => (Bra, Rel8),
        0x81 => (Sta, DpIndX),
        0x82 => (Brl, Rel16),
        0x83 => (Sta, DpS),
        0x84 => (Sty, Dp),
        0x85 => (Sta, Dp),
        0x86 => (Stx, Dp),
        0x87 => (Sta, DpLong),
        0x88 => (Dey, Imp),
        0x89 => (Bit, Imm),
        0x8A => (Txa, Imp),
        0x8B => (Phb, Imp),
        0x8C => (Sty, Abs),
        0x8D => (Sta, Abs),
        0x8E => (Stx, Abs),
        0x8F => (Sta, Long),
        // Rangée 0x90
        0x90 => (Bcc, Rel8),
        0x91 => (Sta, DpIndY),
        0x92 => (Sta, DpInd),
        0x93 => (Sta, DpSY),
        0x94 => (Sty, DpX),
        0x95 => (Sta, DpX),
        0x96 => (Stx, DpY),
        0x97 => (Sta, DpLongY),
        0x98 => (Tya, Imp),
        0x99 => (Sta, AbsY),
        0x9A => (Txs, Imp),
        0x9B => (Txy, Imp),
        0x9C => (Stz, Abs),
        0x9D => (Sta, AbsX),
        0x9E => (Stz, AbsX),
        0x9F => (Sta, LongX),
        // Rangée 0xA0
        0xA0 => (Ldy, Imm),
        0xA1 => (Lda, DpIndX),
        0xA2 => (Ldx, Imm),
        0xA3 => (Lda, DpS),
        0xA4 => (Ldy, Dp),
        0xA5 => (Lda, Dp),
        0xA6 => (Ldx, Dp),
        0xA7 => (Lda, DpLong),
        0xA8 => (Tay, Imp),
        0xA9 => (Lda, Imm),
        0xAA => (Tax, Imp),
        0xAB => (Plb, Imp),
        0xAC => (Ldy, Abs),
        0xAD => (Lda, Abs),
        0xAE => (Ldx, Abs),
        0xAF => (Lda, Long),
        // Rangée 0xB0
        0xB0 => (Bcs, Rel8),
        0xB1 => (Lda, DpIndY),
        0xB2 => (Lda, DpInd),
        0xB3 => (Lda, DpSY),
        0xB4 => (Ldy, DpX),
        0xB5 => (Lda, DpX),
        0xB6 => (Ldx, DpY),
        0xB7 => (Lda, DpLongY),
        0xB8 => (Clv, Imp),
        0xB9 => (Lda, AbsY),
        0xBA => (Tsx, Imp),
        0xBB => (Tyx, Imp),
        0xBC => (Ldy, AbsX),
        0xBD => (Lda, AbsX),
        0xBE => (Ldx, AbsY),
        0xBF => (Lda, LongX),
        // Rangée 0xC0
        0xC0 => (Cpy, Imm),
        0xC1 => (Cmp, DpIndX),
        0xC2 => (Rep, Imm),
        0xC3 => (Cmp, DpS),
        0xC4 => (Cpy, Dp),
        0xC5 => (Cmp, Dp),
        0xC6 => (Dec, Dp),
        0xC7 => (Cmp, DpLong),
        0xC8 => (Iny, Imp),
        0xC9 => (Cmp, Imm),
        0xCA => (Dex, Imp),
        0xCB => (Wai, Imp),
        0xCC => (Cpy, Abs),
        0xCD => (Cmp, Abs),
        0xCE => (Dec, Abs),
        0xCF => (Cmp, Long),
        // Rangée 0xD0
        0xD0 => (Bne, Rel8),
        0xD1 => (Cmp, DpIndY),
        0xD2 => (Cmp, DpInd),
        0xD3 => (Cmp, DpSY),
        0xD4 => (Pei, Special),
        0xD5 => (Cmp, DpX),
        0xD6 => (Dec, DpX),
        0xD7 => (Cmp, DpLongY),
        0xD8 => (Cld, Imp),
        0xD9 => (Cmp, AbsY),
        0xDA => (Phx, Imp),
        0xDB => (Stp, Imp),
        0xDC => (Jml, Special),
        0xDD => (Cmp, AbsX),
        0xDE => (Dec, AbsX),
        0xDF => (Cmp, LongX),
        // Rangée 0xE0
        0xE0 => (Cpx, Imm),
        0xE1 => (Sbc, DpIndX),
        0xE2 => (Sep, Imm),
        0xE3 => (Sbc, DpS),
        0xE4 => (Cpx, Dp),
        0xE5 => (Sbc, Dp),
        0xE6 => (Inc, Dp),
        0xE7 => (Sbc, DpLong),
        0xE8 => (Inx, Imp),
        0xE9 => (Sbc, Imm),
        0xEA => (Nop, Imp),
        0xEB => (Xba, Imp),
        0xEC => (Cpx, Abs),
        0xED => (Sbc, Abs),
        0xEE => (Inc, Abs),
        0xEF => (Sbc, Long),
        // Rangée 0xF0
        0xF0 => (Beq, Rel8),
        0xF1 => (Sbc, DpIndY),
        0xF2 => (Sbc, DpInd),
        0xF3 => (Sbc, DpSY),
        0xF4 => (Pea, Special),
        0xF5 => (Sbc, DpX),
        0xF6 => (Inc, DpX),
        0xF7 => (Sbc, DpLongY),
        0xF8 => (Sed, Imp),
        0xF9 => (Sbc, AbsY),
        0xFA => (Plx, Imp),
        0xFB => (Xce, Imp),
        0xFC => (JsrIndX, Special),
        0xFD => (Sbc, AbsX),
        0xFE => (Inc, AbsX),
        0xFF => (Sbc, LongX),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
    Rmw,
}

#[derive(Debug, Clone, Copy)]
enum Src {
    Imm(u16),
    Mem(u32),
}

struct Exec<'a, B: CpuBus> {
    bus: &'a mut B,
    trace: Option<&'a mut Vec<Cycle>>,
    pc: u16,
    s: u16,
    p: u8,
    a: u16,
    x: u16,
    y: u16,
    dbr: u8,
    d: u16,
    pbr: u8,
    e: bool,
    halt: HaltState,
    cycles: u32,
    /// Verrou mémoire (MLB) actif pendant les accès d'une instruction RMW.
    lock: bool,
    /// Accès données en banque 0 avec retenue 16 bits (adressage direct).
    wrap16: bool,
}

/// Exécute une instruction à partir de `state` et retourne le nouvel état,
/// l'état de veille et le nombre de cycles.
pub(super) fn execute<B: CpuBus>(
    state: CpuState,
    bus: &mut B,
    trace: Option<&mut Vec<Cycle>>,
) -> (CpuState, HaltState, u32) {
    let mut ex = Exec {
        bus,
        trace,
        pc: state.pc,
        s: state.s,
        p: state.p,
        a: state.a,
        x: state.x,
        y: state.y,
        dbr: state.dbr,
        d: state.d,
        pbr: state.pbr,
        e: state.e & 1 != 0,
        halt: HaltState::Running,
        cycles: 0,
        lock: false,
        wrap16: false,
    };
    ex.run();
    ex.finish()
}

/// Séquence d'interruption matérielle (NMI/IRQ) : empile PBR/PC/P et saute
/// au vecteur.
pub(super) fn interrupt<B: CpuBus>(
    state: CpuState,
    bus: &mut B,
    trace: Option<&mut Vec<Cycle>>,
    vector_native: u16,
    vector_emulation: u16,
    _is_brk: bool,
) -> (CpuState, u32) {
    let mut ex = Exec {
        bus,
        trace,
        pc: state.pc,
        s: state.s,
        p: state.p,
        a: state.a,
        x: state.x,
        y: state.y,
        dbr: state.dbr,
        d: state.d,
        pbr: state.pbr,
        e: state.e & 1 != 0,
        halt: HaltState::Running,
        cycles: 0,
        lock: false,
        wrap16: false,
    };
    if !_is_brk {
        // IRQ/NMI matériels : 2 cycles perdus (lecture code + idle) avant
        // l'empilement, comme Mesen/65816.
        let pc_addr = ((ex.pbr as u32) << 16) | ex.pc as u32;
        ex.bus.cpu_read(pc_addr);
        ex.cycles = ex.cycles.wrapping_add(1);
        ex.bus.cpu_cycle(1);
        ex.cycles = ex.cycles.wrapping_add(1);
        ex.bus.cpu_cycle(1);
    }
    if !ex.e {
        ex.push8_stack(ex.pbr);
    }
    ex.push8_stack((ex.pc >> 8) as u8);
    ex.push8_stack(ex.pc as u8);
    ex.push8_stack(ex.p);
    ex.p |= FLAG_I;
    ex.p &= !FLAG_D;
    ex.bus.cpu_set_i_flag(true);
    let vector = if ex.e {
        vector_emulation
    } else {
        vector_native
    };
    let lo = ex.vector_read(vector) as u16;
    let hi = ex.vector_read(vector.wrapping_add(1)) as u16;
    ex.pc = lo | (hi << 8);
    ex.pbr = 0;
    let (st, _, cycles) = ex.finish();
    (st, cycles)
}

impl<B: CpuBus> Exec<'_, B> {
    // ---------------------------------------------------------------- cycles

    #[inline]
    fn flag_bits(&self) -> u8 {
        let mut f = 0u8;
        if self.e {
            f |= CF_E;
        }
        if self.p & FLAG_M != 0 {
            f |= CF_M;
        }
        if self.p & FLAG_X != 0 {
            f |= CF_X;
        }
        if self.lock {
            f |= CF_L;
        }
        f
    }

    fn emit(&mut self, addr: Option<u32>, value: Option<u8>, bus_flags: u8, read: bool) {
        self.cycles = self.cycles.wrapping_add(1);
        self.bus.cpu_cycle(1);
        let fb = self.flag_bits();
        if let Some(trace) = self.trace.as_deref_mut() {
            let mut f = bus_flags | fb;
            if read {
                f |= RWB;
            }
            trace.push(Cycle {
                addr,
                value,
                flags: f,
            });
        }
    }

    fn fetch_opcode(&mut self) -> u8 {
        let addr = self.pc_addr();
        let v = self.bus.cpu_read(addr);
        self.emit(Some(addr), Some(v), VDA | VPA, true);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch8(&mut self) -> u8 {
        let addr = self.pc_addr();
        let v = self.bus.cpu_read(addr);
        self.emit(Some(addr), Some(v), VPA, true);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self) -> u16 {
        let lo = self.fetch8() as u16;
        let hi = self.fetch8() as u16;
        lo | (hi << 8)
    }

    fn internal(&mut self, addr: u32) {
        self.emit(Some(addr & 0x00FF_FFFF), None, 0, true);
    }

    /// Cycle interne de AddrMode_Imp/Acc (Mesen `IdleOrRead`) : lecture
    /// factice au PC si un NMI/IRQ est en attente, sinon cycle interne simple.
    fn idle_or_read(&mut self) {
        let addr = self.pc_addr();
        if let Some(v) = self.bus.cpu_idle_or_read(addr) {
            self.emit(Some(addr), Some(v), 0, true);
        } else {
            self.emit(Some(addr), None, 0, true);
        }
    }

    fn data_read(&mut self, addr: u32) -> u8 {
        let addr = addr & 0x00FF_FFFF;
        let v = self.bus.cpu_read(addr);
        self.emit(Some(addr), Some(v), VDA, true);
        v
    }

    fn data_write(&mut self, addr: u32, value: u8) {
        let addr = addr & 0x00FF_FFFF;
        self.bus.cpu_write(addr, value);
        self.emit(Some(addr), Some(value), VDA, false);
    }

    fn data_read_bank0(&mut self, addr: u16) -> u8 {
        self.data_read(addr as u32)
    }

    /// Lecture de vecteur (VDA + VPB), ex. BRK/COP/NMI/IRQ.
    fn vector_read(&mut self, addr: u16) -> u8 {
        let addr = addr as u32;
        let v = self.bus.cpu_read(addr);
        self.emit(Some(addr), Some(v), VDA | VPB, true);
        v
    }

    fn pc_addr(&self) -> u32 {
        ((self.pbr as u32) << 16) | self.pc as u32
    }

    /// Adresse de la dernière instruction/opérande lue dans la banque programme.
    fn op_addr(&self) -> u32 {
        ((self.pbr as u32) << 16) | self.pc.wrapping_sub(1) as u32
    }

    fn read_width(&mut self, addr: u32, width: u8) -> u16 {
        let lo = self.data_read(addr) as u16;
        if width == 2 {
            let hi = self.data_read(self.next_data_addr(addr)) as u16;
            lo | (hi << 8)
        } else {
            lo
        }
    }

    fn write_width(&mut self, addr: u32, value: u16, width: u8) {
        self.data_write(addr, value as u8);
        if width == 2 {
            self.data_write(self.next_data_addr(addr), (value >> 8) as u8);
        }
    }

    /// Écriture RMW : octet de poids fort d'abord (comportement du 65816).
    fn write_width_rmw(&mut self, addr: u32, value: u16, width: u8) {
        if width == 2 {
            self.data_write(self.next_data_addr(addr), (value >> 8) as u8);
        }
        self.data_write(addr, value as u8);
    }

    // ----------------------------------------------------------- pile (S)

    /// Push 8-bit « pile » : en mode émulation, S reste dans la page 1
    /// (0x0100-0x01FF) pour les opérations 8 bits (PHA, JSR, BRK, COP…).
    fn push8_stack(&mut self, value: u8) {
        let addr = self.s as u32;
        self.data_write(addr, value);
        if self.e {
            self.s = 0x0100 | (self.s.wrapping_sub(1) & 0x00FF);
        } else {
            self.s = self.s.wrapping_sub(1);
        }
    }

    /// Pull 8-bit « pile » (page 1 en mode émulation).
    fn pull8_stack(&mut self) -> u8 {
        if self.e {
            self.s = 0x0100 | (self.s.wrapping_add(1) & 0x00FF);
        } else {
            self.s = self.s.wrapping_add(1);
        }
        let addr = self.s as u32;
        self.data_read(addr)
    }

    /// Push 8-bit avec arithmétique S 16 bits (JSL, octets d'un push 16 bits).
    fn push8_plain(&mut self, value: u8) {
        let addr = self.s as u32;
        self.data_write(addr, value);
        self.s = self.s.wrapping_sub(1);
    }

    /// Push 16 bits (PEA, PHD, PER, PEI) : octet haut à S, octet bas à S-1,
    /// S décrémenté de 2 en arithmétique 16 bits ; la sortie d'instruction
    /// renormalise S à 0x01xx en mode émulation.
    fn push16_plain(&mut self, value: u16) {
        self.push8_plain((value >> 8) as u8);
        self.push8_plain(value as u8);
    }

    /// Pull 16 bits (PLD, PLA/PLX/PLY 16 bits) en arithmétique S 16 bits.
    fn pull16_plain(&mut self) -> u16 {
        self.s = self.s.wrapping_add(1);
        let lo = self.data_read(self.s as u32) as u16;
        self.s = self.s.wrapping_add(1);
        let hi = self.data_read(self.s as u32) as u16;
        lo | (hi << 8)
    }

    /// Pull 8-bit avec arithmétique S 16 bits (RTL, octets d'un pull 16 bits).
    fn pull8_plain(&mut self) -> u8 {
        self.s = self.s.wrapping_add(1);
        self.data_read(self.s as u32)
    }

    fn next_data_addr(&self, addr: u32) -> u32 {
        if self.wrap16 {
            (addr & 0x00FF_0000) | ((addr as u16).wrapping_add(1)) as u32
        } else {
            addr.wrapping_add(1) & 0x00FF_FFFF
        }
    }

    // ---------------------------------------------------------- drapeaux

    fn set_flag(&mut self, flag: u8, on: bool) {
        if on {
            self.p |= flag;
        } else {
            self.p &= !flag;
        }
    }

    fn flag(&self, flag: u8) -> bool {
        self.p & flag != 0
    }

    fn set_nz8(&mut self, v: u8) {
        self.p &= !(FLAG_N | FLAG_Z);
        if v & 0x80 != 0 {
            self.p |= FLAG_N;
        }
        if v == 0 {
            self.p |= FLAG_Z;
        }
    }

    fn set_nz16(&mut self, v: u16) {
        self.p &= !(FLAG_N | FLAG_Z);
        if v & 0x8000 != 0 {
            self.p |= FLAG_N;
        }
        if v == 0 {
            self.p |= FLAG_Z;
        }
    }

    fn set_nz(&mut self, v: u16, width: u8) {
        if width == 2 {
            self.set_nz16(v);
        } else {
            self.set_nz8(v as u8);
        }
    }

    fn m16(&self) -> bool {
        self.p & FLAG_M == 0
    }

    fn x16(&self) -> bool {
        self.p & FLAG_X == 0
    }

    fn width_m(&self) -> u8 {
        if self.m16() { 2 } else { 1 }
    }

    fn width_x(&self) -> u8 {
        if self.x16() { 2 } else { 1 }
    }

    fn index_x(&self) -> u16 {
        if self.x16() { self.x } else { self.x & 0x00FF }
    }

    fn index_y(&self) -> u16 {
        if self.x16() { self.y } else { self.y & 0x00FF }
    }

    fn a_value(&self, width: u8) -> u16 {
        if width == 2 { self.a } else { self.a & 0x00FF }
    }

    fn write_a(&mut self, value: u16, width: u8) {
        if width == 2 {
            self.a = value;
        } else {
            self.a = (self.a & 0xFF00) | (value & 0x00FF);
        }
    }

    fn write_x(&mut self, value: u16, width: u8) {
        if width == 2 {
            self.x = value;
        } else {
            self.x = value & 0x00FF;
        }
    }

    fn write_y(&mut self, value: u16, width: u8) {
        if width == 2 {
            self.y = value;
        } else {
            self.y = value & 0x00FF;
        }
    }

    fn apply_pull_p(&mut self, value: u8) {
        self.p = value;
        if self.e {
            self.p |= FLAG_M | FLAG_X;
        }
        if self.p & FLAG_X != 0 {
            self.x &= 0x00FF;
            self.y &= 0x00FF;
        }
    }

    // ------------------------------------------------- adressage effectif

    fn dl_nonzero(&self) -> bool {
        self.d & 0x00FF != 0
    }

    fn resolve(&mut self, mode: AddrMode, kind: Kind, width: u8) -> Src {
        match mode {
            Imm => Src::Imm(self.fetch_imm(width)),
            _ => Src::Mem(self.resolve_ea(mode, kind)),
        }
    }

    fn fetch_imm(&mut self, width: u8) -> u16 {
        if width == 2 {
            self.fetch16()
        } else {
            self.fetch8() as u16
        }
    }

    /// Adresse directe indexée : en mode émulation avec DL = 0, l'addition
    /// de l'offset et de l'index reste dans la page (pas de retenue dans D).
    fn direct_indexed_addr(&self, off: u8, idx: u16) -> u16 {
        if self.e && !self.dl_nonzero() {
            (self.d & 0xFF00) | (off as u16).wrapping_add(idx) & 0x00FF
        } else {
            self.d.wrapping_add(off as u16).wrapping_add(idx)
        }
    }

    /// Adresse d'un octet de pointeur en page directe : en mode émulation
    /// avec DL = 0, les octets du pointeur bouclent dans la page de 256 octets.
    fn dp_ptr_addr(&self, base: u16, delta: u16) -> u16 {
        if self.e && !self.dl_nonzero() {
            (base & 0xFF00) | (base as u8).wrapping_add(delta as u8) as u16
        } else {
            base.wrapping_add(delta)
        }
    }

    fn resolve_ea(&mut self, mode: AddrMode, kind: Kind) -> u32 {
        self.wrap16 = matches!(mode, Dp | DpX | DpY | DpS);
        match mode {
            Dp => {
                let off = self.fetch8();
                if self.dl_nonzero() {
                    let a = self.op_addr();
                    self.internal(a);
                }
                self.d.wrapping_add(off as u16) as u32
            }
            DpX | DpY => {
                let off = self.fetch8();
                if self.dl_nonzero() {
                    let a = self.op_addr();
                    self.internal(a);
                }
                let a = self.op_addr();
                self.internal(a);
                let idx = if mode == DpX {
                    self.index_x()
                } else {
                    self.index_y()
                };
                self.direct_indexed_addr(off, idx) as u32
            }
            DpS => {
                let off = self.fetch8();
                let a = self.op_addr();
                self.internal(a);
                self.s.wrapping_add(off as u16) as u32
            }
            DpInd => {
                let off = self.fetch8();
                if self.dl_nonzero() {
                    let a = self.op_addr();
                    self.internal(a);
                }
                let ptr_addr = self.d.wrapping_add(off as u16);
                let lo = self.data_read_bank0(ptr_addr) as u32;
                let hi = self.data_read_bank0(self.dp_ptr_addr(ptr_addr, 1)) as u32;
                ((self.dbr as u32) << 16) | ((hi << 8) | lo)
            }
            DpIndX => {
                let off = self.fetch8();
                if self.dl_nonzero() {
                    let a = self.op_addr();
                    self.internal(a);
                }
                let a = self.op_addr();
                self.internal(a);
                let ptr_addr = self.direct_indexed_addr(off, self.index_x());
                let lo = self.data_read_bank0(ptr_addr) as u32;
                let hi = self.data_read_bank0(self.dp_ptr_addr(ptr_addr, 1)) as u32;
                ((self.dbr as u32) << 16) | ((hi << 8) | lo)
            }
            DpIndY => {
                let off = self.fetch8();
                if self.dl_nonzero() {
                    let a = self.op_addr();
                    self.internal(a);
                }
                let ptr_addr = self.d.wrapping_add(off as u16);
                let lo = self.data_read_bank0(ptr_addr) as u16;
                let hi = self.data_read_bank0(self.dp_ptr_addr(ptr_addr, 1)) as u16;
                let ptr = (hi << 8) | lo;
                let idx = self.index_y() as u32;
                let sum = ptr as u32 + idx;
                let crosses = ((ptr >> 8) & 0xFF) != ((sum >> 8) & 0xFF) as u16;
                if kind != Kind::Read || self.x16() || crosses {
                    let fix = ((self.dbr as u32) << 16) | ((ptr & 0xFF00) as u32) | (sum & 0x00FF);
                    self.internal(fix);
                }
                (((self.dbr as u32) << 16).wrapping_add(sum)) & 0x00FF_FFFF
            }
            DpLong => {
                let off = self.fetch8();
                if self.dl_nonzero() {
                    let a = self.op_addr();
                    self.internal(a);
                }
                let ptr_addr = self.d.wrapping_add(off as u16);
                let lo = self.data_read_bank0(ptr_addr) as u32;
                let hi = self.data_read_bank0(ptr_addr.wrapping_add(1)) as u32;
                let bank = self.data_read_bank0(ptr_addr.wrapping_add(2)) as u32;
                (bank << 16) | (hi << 8) | lo
            }
            DpLongY => {
                let off = self.fetch8();
                if self.dl_nonzero() {
                    let a = self.op_addr();
                    self.internal(a);
                }
                let ptr_addr = self.d.wrapping_add(off as u16);
                let lo = self.data_read_bank0(ptr_addr) as u32;
                let hi = self.data_read_bank0(ptr_addr.wrapping_add(1)) as u32;
                let bank = self.data_read_bank0(ptr_addr.wrapping_add(2)) as u32;
                let ptr24 = (bank << 16) | (hi << 8) | lo;
                ptr24.wrapping_add(self.index_y() as u32) & 0x00FF_FFFF
            }
            DpSY => {
                let off = self.fetch8();
                let a = self.op_addr();
                self.internal(a);
                let ptr_addr = self.s.wrapping_add(off as u16);
                let lo = self.data_read_bank0(ptr_addr) as u16;
                let hi = self.data_read_bank0(ptr_addr.wrapping_add(1)) as u16;
                // Cycle interne : adresse du sommet du pointeur (octet haut).
                self.internal(ptr_addr.wrapping_add(1) as u32);
                let ptr = (hi << 8) | lo;
                let sum = ptr as u32 + self.index_y() as u32;
                (((self.dbr as u32) << 16).wrapping_add(sum)) & 0x00FF_FFFF
            }
            Abs => {
                let base = self.fetch16() as u32;
                ((self.dbr as u32) << 16) | base
            }
            AbsX | AbsY => {
                let base = self.fetch16();
                let idx = if mode == AbsX {
                    self.index_x()
                } else {
                    self.index_y()
                };
                let sum = base as u32 + idx as u32;
                let crosses = ((base >> 8) & 0xFF) != (((sum >> 8) & 0xFF) as u16);
                if kind != Kind::Read || self.x16() || crosses {
                    let fix = ((self.dbr as u32) << 16) | ((base & 0xFF00) as u32) | (sum & 0x00FF);
                    self.internal(fix);
                }
                (((self.dbr as u32) << 16).wrapping_add(sum)) & 0x00FF_FFFF
            }
            Long => {
                let lo = self.fetch8() as u32;
                let hi = self.fetch8() as u32;
                let bank = self.fetch8() as u32;
                (bank << 16) | (hi << 8) | lo
            }
            LongX => {
                let lo = self.fetch8() as u32;
                let hi = self.fetch8() as u32;
                let bank = self.fetch8() as u32;
                let base = (bank << 16) | (hi << 8) | lo;
                base.wrapping_add(self.index_x() as u32) & 0x00FF_FFFF
            }
            _ => unreachable!("resolve_ea sur mode non mémoire : {mode:?}"),
        }
    }

    // ------------------------------------------------------- exécution

    fn run(&mut self) {
        if self.e {
            self.s = 0x0100 | (self.s & 0x00FF);
            self.p |= FLAG_M | FLAG_X;
            self.x &= 0x00FF;
            self.y &= 0x00FF;
        }
        let opcode = self.fetch_opcode();
        let (op, mode) = decode(opcode);

        match op {
            Ora | And | Eor | Adc | Sbc | Cmp | Lda | Ldx | Ldy | Cpx | Cpy | Bit => {
                if op == Bit && mode == Imm {
                    self.exec_bit_imm();
                } else {
                    self.exec_read_op(op, mode);
                }
            }
            Sta | Stx | Sty | Stz => self.exec_store(op, mode),
            Asl | Rol | Lsr | Ror | Inc | Dec => {
                if mode == Acc {
                    self.exec_accumulator(op);
                } else {
                    self.exec_rmw(op, mode);
                }
            }
            Tsb | Trb => self.exec_rmw(op, mode),
            IncA | DecA => self.exec_incdec_a(op),
            Bpl | Bmi | Bvc | Bvs | Bcc | Bcs | Bne | Beq => self.exec_branch(op),
            Bra => self.exec_bra(),
            Brl => self.exec_brl(),
            Clc | Sec | Cli | Sei | Clv | Cld | Sed | Nop | Tcs | Tsc | Tcd | Tdc | Tax | Txa
            | Tay | Tya | Tsx | Txs | Txy | Tyx | Inx | Dex | Iny | Dey | Php | Plp | Pha | Pla
            | Phx | Plx | Phy | Ply | Phb | Plb | Phk | Phd | Pld | Xce => {
                self.exec_implied(op);
            }
            Rep | Sep => self.exec_rep_sep(op),
            Xba => self.exec_xba(),
            Rti => self.exec_rti(),
            Rts => self.exec_rts(),
            Rtl => self.exec_rtl(),
            Jsr => self.exec_jsr(),
            Jsl => self.exec_jsl(),
            Jmp => self.exec_jmp(opcode),
            Jml => self.exec_jml(opcode),
            JsrIndX => self.exec_jsr_indx(),
            Brk | Cop => self.exec_brk_cop(op),
            Wdm => self.exec_wdm(),
            Pea => self.exec_pea(),
            Pei => self.exec_pei(),
            Per => self.exec_per(),
            Wai | Stp => self.exec_wai_stp(op),
            Mvn | Mvp => self.exec_block_move(op),
        }
    }

    fn width_for(&self, op: Op) -> u8 {
        match op {
            Ldx | Ldy | Stx | Sty | Cpx | Cpy => self.width_x(),
            _ => self.width_m(),
        }
    }

    fn finish(mut self) -> (CpuState, HaltState, u32) {
        if self.e {
            self.s = 0x0100 | (self.s & 0x00FF);
            self.p |= FLAG_M | FLAG_X;
            self.x &= 0x00FF;
            self.y &= 0x00FF;
        }
        self.bus.cpu_set_i_flag(self.p & FLAG_I != 0);
        let state = CpuState {
            pc: self.pc,
            s: self.s,
            p: self.p,
            a: self.a,
            x: self.x,
            y: self.y,
            dbr: self.dbr,
            d: self.d,
            pbr: self.pbr,
            e: self.e as u8,
        };
        (state, self.halt, self.cycles)
    }

    // --------------------------------------------------- opérations lecture

    fn exec_read_op(&mut self, op: Op, mode: AddrMode) {
        let width = self.width_for(op);
        let operand = self.resolve(mode, Kind::Read, width);
        let value = match operand {
            Src::Imm(v) => v,
            Src::Mem(addr) => self.read_width(addr, width),
        };
        let mask: u16 = if width == 2 { 0xFFFF } else { 0x00FF };
        let val = value & mask;

        match op {
            Lda => {
                self.write_a(val, width);
                self.set_nz(val, width);
            }
            Ldx => {
                let v = if width == 2 { val } else { val & 0x00FF };
                self.write_x(v, width);
                self.set_nz(v, width);
            }
            Ldy => {
                let v = if width == 2 { val } else { val & 0x00FF };
                self.write_y(v, width);
                self.set_nz(v, width);
            }
            Ora => {
                let a = self.a_value(width) | val;
                self.write_a(a, width);
                self.set_nz(a, width);
            }
            And => {
                let a = self.a_value(width) & val;
                self.write_a(a, width);
                self.set_nz(a, width);
            }
            Eor => {
                let a = self.a_value(width) ^ val;
                self.write_a(a, width);
                self.set_nz(a, width);
            }
            Adc => self.exec_adc(val, width),
            Sbc => self.exec_sbc(val, width),
            Cmp => self.exec_cmp(self.a_value(width), val, width),
            Cpx => {
                let reg = if width == 2 { self.x } else { self.x & 0x00FF };
                self.exec_cmp(reg, val, width);
            }
            Cpy => {
                let reg = if width == 2 { self.y } else { self.y & 0x00FF };
                self.exec_cmp(reg, val, width);
            }
            Bit => {
                // BIT mémoire : N/V viennent de l'opérande, Z de A & opérande.
                if width == 2 {
                    self.set_flag(FLAG_N, val & 0x8000 != 0);
                    self.set_flag(FLAG_V, val & 0x4000 != 0);
                    self.set_flag(FLAG_Z, self.a & val == 0);
                } else {
                    let b = val as u8;
                    self.set_flag(FLAG_N, b & 0x80 != 0);
                    self.set_flag(FLAG_V, b & 0x40 != 0);
                    self.set_flag(FLAG_Z, (self.a & 0x00FF) as u8 & b == 0);
                }
            }
            _ => unreachable!(),
        }
    }

    fn exec_bit_imm(&mut self) {
        let width = self.width_m();
        let imm = self.fetch_imm(width);
        let mask: u16 = if width == 2 { 0xFFFF } else { 0x00FF };
        let z = (self.a & imm & mask) == 0;
        self.set_flag(FLAG_Z, z);
    }

    fn exec_cmp(&mut self, reg: u16, val: u16, width: u8) {
        let (mask, sign): (u32, u32) = if width == 2 {
            (0xFFFF, 0x8000)
        } else {
            (0xFF, 0x80)
        };
        let diff = ((reg as u32).wrapping_sub(val as u32)) & mask;
        self.set_flag(FLAG_C, reg >= val);
        self.set_flag(FLAG_N, diff & sign != 0);
        self.set_flag(FLAG_Z, diff == 0);
    }

    fn exec_adc(&mut self, val: u16, width: u8) {
        let a = self.a_value(width);
        let c = self.flag(FLAG_C) as u8;
        let dec = self.flag(FLAG_D);
        let (res, carry, v) = if width == 2 {
            if dec {
                decimal_adc(a, val, c, 4)
            } else {
                binary_adc(a, val, c, true)
            }
        } else if dec {
            decimal_adc(a & 0xFF, val & 0xFF, c, 2)
        } else {
            binary_adc(a & 0xFF, val & 0xFF, c, false)
        };
        let mask = if width == 2 { 0xFFFF } else { 0xFF };
        let res = res & mask;
        self.write_a(res, width);
        self.set_nz(res, width);
        self.set_flag(FLAG_C, carry);
        self.set_flag(FLAG_V, v);
    }

    fn exec_sbc(&mut self, val: u16, width: u8) {
        let a = self.a_value(width);
        let c = self.flag(FLAG_C) as u8;
        let dec = self.flag(FLAG_D);
        let (res, carry, v) = if width == 2 {
            if dec {
                decimal_sbc(a, val, c, 4)
            } else {
                binary_sbc(a, val, c, true)
            }
        } else if dec {
            decimal_sbc(a & 0xFF, val & 0xFF, c, 2)
        } else {
            binary_sbc(a & 0xFF, val & 0xFF, c, false)
        };
        let mask = if width == 2 { 0xFFFF } else { 0xFF };
        let res = res & mask;
        self.write_a(res, width);
        self.set_nz(res, width);
        self.set_flag(FLAG_C, carry);
        self.set_flag(FLAG_V, v);
    }

    // ---------------------------------------------------- opérations écriture

    fn exec_store(&mut self, op: Op, mode: AddrMode) {
        let width = self.width_for(op);
        let addr = self.resolve_ea(mode, Kind::Write);
        let value = match op {
            Sta => self.a_value(width),
            Stx => {
                if width == 2 {
                    self.x
                } else {
                    self.x & 0x00FF
                }
            }
            Sty => {
                if width == 2 {
                    self.y
                } else {
                    self.y & 0x00FF
                }
            }
            Stz => 0,
            _ => unreachable!(),
        };
        self.write_width(addr, value, width);
    }

    // ------------------------------------------------------ RMW mémoire

    fn exec_rmw(&mut self, op: Op, mode: AddrMode) {
        let width = self.width_m();
        let addr = self.resolve_ea(mode, Kind::Rmw);
        self.lock = true;
        let old = self.read_width(addr, width);
        let last_addr = if width == 2 {
            self.next_data_addr(addr)
        } else {
            addr
        };
        if self.e {
            // En mode émulation, le cycle intermédiaire des RMW est une
            // écriture factice (sans VDA/VPA) de l'ancienne valeur.
            self.emit(Some(last_addr), Some(old as u8), 0, false);
        } else {
            self.internal(last_addr);
        }
        let mask: u16 = if width == 2 { 0xFFFF } else { 0x00FF };

        let new = match op {
            Asl => {
                let c = old & (mask ^ (mask >> 1)) != 0;
                let res = (old << 1) & mask;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Lsr => {
                let c = old & 1 != 0;
                let res = old >> 1;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Rol => {
                let c_in = self.flag(FLAG_C) as u16;
                let c = old & (mask ^ (mask >> 1)) != 0;
                let res = ((old << 1) | c_in) & mask;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Ror => {
                let c_in = self.flag(FLAG_C) as u16;
                let c = old & 1 != 0;
                let high_bit = if width == 2 { 0x8000 } else { 0x0080 };
                let res = ((old >> 1) | (c_in * high_bit)) & mask;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Inc => {
                let res = old.wrapping_add(1) & mask;
                self.set_nz(res, width);
                res
            }
            Dec => {
                let res = old.wrapping_sub(1) & mask;
                self.set_nz(res, width);
                res
            }
            Tsb => {
                let a = self.a_value(width) & mask;
                let z = (a & old) == 0;
                self.set_flag(FLAG_Z, z);
                old | a
            }
            Trb => {
                let a = self.a_value(width) & mask;
                let z = (a & old) == 0;
                self.set_flag(FLAG_Z, z);
                old & !a & mask
            }
            _ => unreachable!(),
        };
        self.write_width_rmw(addr, new, width);
        self.lock = false;
    }

    // ---------------------------------------------- opérations accumulateur

    fn exec_accumulator(&mut self, op: Op) {
        let width = self.width_m();
        self.idle_or_read();
        let old = self.a_value(width);
        let mask: u16 = if width == 2 { 0xFFFF } else { 0x00FF };
        let new = match op {
            Asl => {
                let c = old & (mask ^ (mask >> 1)) != 0;
                let res = (old << 1) & mask;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Lsr => {
                let c = old & 1 != 0;
                let res = old >> 1;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Rol => {
                let c_in = self.flag(FLAG_C) as u16;
                let c = old & (mask ^ (mask >> 1)) != 0;
                let res = ((old << 1) | c_in) & mask;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Ror => {
                let c_in = self.flag(FLAG_C) as u16;
                let c = old & 1 != 0;
                let high_bit = if width == 2 { 0x8000 } else { 0x0080 };
                let res = ((old >> 1) | (c_in * high_bit)) & mask;
                self.set_nz(res, width);
                self.set_flag(FLAG_C, c);
                res
            }
            Inc => {
                let res = old.wrapping_add(1) & mask;
                self.set_nz(res, width);
                res
            }
            Dec => {
                let res = old.wrapping_sub(1) & mask;
                self.set_nz(res, width);
                res
            }
            _ => unreachable!(),
        };
        self.write_a(new, width);
    }

    fn exec_incdec_a(&mut self, op: Op) {
        let width = self.width_m();
        self.idle_or_read();
        let old = self.a_value(width);
        let mask: u16 = if width == 2 { 0xFFFF } else { 0x00FF };
        let res = if op == IncA {
            old.wrapping_add(1) & mask
        } else {
            old.wrapping_sub(1) & mask
        };
        self.write_a(res, width);
        self.set_nz(res, width);
    }

    // --------------------------------------------------------- branches

    fn branch_condition(&self, op: Op) -> bool {
        match op {
            Bpl => !self.flag(FLAG_N),
            Bmi => self.flag(FLAG_N),
            Bvc => !self.flag(FLAG_V),
            Bvs => self.flag(FLAG_V),
            Bcc => !self.flag(FLAG_C),
            Bcs => self.flag(FLAG_C),
            Bne => !self.flag(FLAG_Z),
            Beq => self.flag(FLAG_Z),
            _ => unreachable!(),
        }
    }

    fn exec_branch(&mut self, op: Op) {
        let rel = self.fetch8();
        if !self.branch_condition(op) {
            return;
        }
        let operand_addr = self.op_addr();
        self.internal(operand_addr);
        let next = self.pc;
        let target = next.wrapping_add(rel as i8 as i16 as u16);
        if self.e && (next & 0xFF00) != (target & 0xFF00) {
            self.internal(operand_addr);
        }
        self.pc = target;
    }

    fn exec_bra(&mut self) {
        let rel = self.fetch8();
        let operand_addr = self.op_addr();
        self.internal(operand_addr);
        let next = self.pc;
        let target = next.wrapping_add(rel as i8 as i16 as u16);
        if self.e && (next & 0xFF00) != (target & 0xFF00) {
            self.internal(operand_addr);
        }
        self.pc = target;
    }

    fn exec_brl(&mut self) {
        let rel = self.fetch16();
        let operand_addr = self.op_addr();
        self.internal(operand_addr);
        self.pc = self.pc.wrapping_add(rel);
    }

    // ---------------------------------------------------- opérations impliquées

    fn exec_implied(&mut self, op: Op) {
        // Mesen : seuls les opcodes passés par AddrMode_Imp utilisent
        // IdleOrRead ; les opérations de pile (PHA/PLA/PHX…) font des Idle
        // ordinaires (6 clocks) avant l'accès empilé.
        let impl_idle_or_read = matches!(
            op,
            Nop | Tcs
                | Tcd
                | Txs
                | Clc
                | Sec
                | Cli
                | Sei
                | Clv
                | Cld
                | Sed
                | Tsc
                | Tdc
                | Tax
                | Tay
                | Txa
                | Tya
                | Tsx
                | Txy
                | Tyx
                | Inx
                | Dex
                | Iny
                | Dey
                | Xce
        );
        if impl_idle_or_read {
            self.idle_or_read();
        } else {
            self.internal(self.pc_addr());
        }
        match op {
            Nop | Tcs | Tcd | Txs | Php => match op {
                Nop => {}
                Tcs => {
                    self.s = self.a;
                }
                Tcd => {
                    self.d = self.a;
                    self.set_nz16(self.d);
                }
                Txs => {
                    self.s = self.x;
                }
                Php => self.push8_stack(self.p),
                _ => unreachable!(),
            },
            Clc => self.set_flag(FLAG_C, false),
            Sec => self.set_flag(FLAG_C, true),
            Cli => self.set_flag(FLAG_I, false),
            Sei => self.set_flag(FLAG_I, true),
            Clv => self.set_flag(FLAG_V, false),
            Cld => self.set_flag(FLAG_D, false),
            Sed => self.set_flag(FLAG_D, true),
            Tsc => {
                self.a = self.s;
                self.set_nz16(self.s);
            }
            Tdc => {
                self.a = self.d;
                self.set_nz16(self.d);
            }
            Tax => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let v = self.a & mask;
                self.write_x(v, width);
                self.set_nz(v, width);
            }
            Tay => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let v = self.a & mask;
                self.write_y(v, width);
                self.set_nz(v, width);
            }
            Txa => {
                let width = self.width_m();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let v = self.x & mask;
                self.write_a(v, width);
                self.set_nz(v, width);
            }
            Tya => {
                let width = self.width_m();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let v = self.y & mask;
                self.write_a(v, width);
                self.set_nz(v, width);
            }
            Tsx => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let v = self.s & mask;
                self.write_x(v, width);
                self.set_nz(v, width);
            }
            Txy => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let v = self.x & mask;
                self.write_y(v, width);
                self.set_nz(v, width);
            }
            Tyx => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let v = self.y & mask;
                self.write_x(v, width);
                self.set_nz(v, width);
            }
            Inx => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let res = (self.x.wrapping_add(1)) & mask;
                self.write_x(res, width);
                self.set_nz(res, width);
            }
            Dex => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let res = (self.x.wrapping_sub(1)) & mask;
                self.write_x(res, width);
                self.set_nz(res, width);
            }
            Iny => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let res = (self.y.wrapping_add(1)) & mask;
                self.write_y(res, width);
                self.set_nz(res, width);
            }
            Dey => {
                let width = self.width_x();
                let mask = if width == 2 { 0xFFFF } else { 0x00FF };
                let res = (self.y.wrapping_sub(1)) & mask;
                self.write_y(res, width);
                self.set_nz(res, width);
            }
            Xce => {
                let old_e = self.e as u8;
                let old_c = self.p & 1;
                self.p = (self.p & !1) | old_e;
                self.e = old_c != 0;
                if self.e {
                    self.p |= FLAG_M | FLAG_X;
                    self.x &= 0x00FF;
                    self.y &= 0x00FF;
                    self.s = 0x0100 | (self.s & 0x00FF);
                }
            }
            Pha => {
                let width = self.width_m();
                if width == 2 {
                    self.push16_plain(self.a);
                } else {
                    self.push8_stack(self.a as u8);
                }
            }
            Phx => {
                let width = self.width_x();
                if width == 2 {
                    self.push16_plain(self.x);
                } else {
                    self.push8_stack(self.x as u8);
                }
            }
            Phy => {
                let width = self.width_x();
                if width == 2 {
                    self.push16_plain(self.y);
                } else {
                    self.push8_stack(self.y as u8);
                }
            }
            Phb => self.push8_stack(self.dbr),
            Phk => self.push8_stack(self.pbr),
            Phd => self.push16_plain(self.d),
            Pla => {
                let addr = self.pc_addr();
                self.internal(addr);
                let width = self.width_m();
                let v = if width == 2 {
                    self.pull16_plain()
                } else {
                    self.pull8_stack() as u16
                };
                self.write_a(v, width);
                self.set_nz(v, width);
            }
            Plx => {
                let addr = self.pc_addr();
                self.internal(addr);
                let width = self.width_x();
                let v = if width == 2 {
                    self.pull16_plain()
                } else {
                    self.pull8_stack() as u16
                };
                self.write_x(v, width);
                self.set_nz(v, width);
            }
            Ply => {
                let addr = self.pc_addr();
                self.internal(addr);
                let width = self.width_x();
                let v = if width == 2 {
                    self.pull16_plain()
                } else {
                    self.pull8_stack() as u16
                };
                self.write_y(v, width);
                self.set_nz(v, width);
            }
            Plp => {
                let addr = self.pc_addr();
                self.internal(addr);
                let v = self.pull8_stack();
                self.apply_pull_p(v);
            }
            Plb => {
                let addr = self.pc_addr();
                self.internal(addr);
                let v = self.pull8_plain();
                self.dbr = v;
                self.set_nz8(v);
            }
            Pld => {
                let addr = self.pc_addr();
                self.internal(addr);
                self.d = self.pull16_plain();
                let d = self.d;
                self.set_nz16(d);
            }
            _ => unreachable!(),
        }
    }

    fn exec_rep_sep(&mut self, op: Op) {
        let imm = self.fetch8();
        let operand_addr = self.op_addr();
        self.internal(operand_addr);
        if op == Rep {
            self.p &= !imm;
        } else {
            self.p |= imm;
        }
        if self.e {
            self.p |= FLAG_M | FLAG_X;
        }
        if self.p & FLAG_X != 0 {
            self.x &= 0x00FF;
            self.y &= 0x00FF;
        }
    }

    fn exec_xba(&mut self) {
        // Mesen : AddrMode_Imp (IdleOrRead) puis Idle() dans XBA().
        self.idle_or_read();
        let addr = self.pc_addr();
        self.internal(addr);
        self.a = self.a.rotate_left(8);
        let low = (self.a & 0x00FF) as u8;
        self.set_nz8(low);
    }

    // -------------------------------------------------------- pile / sauts

    fn exec_pea(&mut self) {
        let val = self.fetch16();
        self.push16_plain(val);
    }

    fn exec_pei(&mut self) {
        let off = self.fetch8();
        if self.dl_nonzero() {
            let a = self.op_addr();
            self.internal(a);
        }
        let ptr_addr = self.d.wrapping_add(off as u16);
        let lo = self.data_read_bank0(ptr_addr) as u16;
        let hi = self.data_read_bank0(ptr_addr.wrapping_add(1)) as u16;
        self.push16_plain(lo | (hi << 8));
    }

    fn exec_per(&mut self) {
        let rel = self.fetch16();
        let operand_addr = self.op_addr();
        self.internal(operand_addr);
        let value = self.pc.wrapping_add(rel);
        self.push16_plain(value);
    }

    fn exec_rti(&mut self) {
        let addr = self.pc_addr();
        self.internal(addr);
        self.internal(addr);
        let p = self.pull8_stack();
        let lo = self.pull8_stack() as u16;
        let hi = self.pull8_stack() as u16;
        let pc = lo | (hi << 8);
        if !self.e {
            self.pbr = self.pull8_stack();
        }
        self.pc = pc;
        self.apply_pull_p(p);
    }

    fn exec_rts(&mut self) {
        let addr = self.pc_addr();
        self.internal(addr);
        self.internal(addr);
        let lo = self.pull8_stack() as u16;
        let hi = self.pull8_stack() as u16;
        let target = lo | (hi << 8);
        self.internal(self.s as u32);
        self.pc = target.wrapping_add(1);
    }

    fn exec_rtl(&mut self) {
        let addr = self.pc_addr();
        self.internal(addr);
        self.internal(addr);
        let lo = self.pull8_plain() as u16;
        let hi = self.pull8_plain() as u16;
        let target = lo | (hi << 8);
        self.pbr = self.pull8_plain();
        self.pc = target.wrapping_add(1);
    }

    fn exec_jsr(&mut self) {
        let target = self.fetch16();
        let return_addr = self.pc.wrapping_sub(1);
        let high_addr = self.op_addr();
        self.internal(high_addr);
        self.push8_stack((return_addr >> 8) as u8);
        self.push8_stack(return_addr as u8);
        self.pc = target;
    }

    fn exec_jsl(&mut self) {
        let target = self.fetch16();
        let old_s = self.s;
        self.push8_plain(self.pbr);
        self.internal(old_s as u32);
        let bank = self.fetch8();
        let return_addr = self.pc.wrapping_sub(1);
        self.push8_plain((return_addr >> 8) as u8);
        self.push8_plain(return_addr as u8);
        self.pc = target;
        self.pbr = bank;
    }

    fn exec_jmp(&mut self, opcode: u8) {
        match opcode {
            0x4C => {
                let target = self.fetch16();
                self.pc = target;
            }
            0x6C => {
                let ptr_addr = self.fetch16();
                let lo = self.data_read_bank0(ptr_addr) as u16;
                let hi = self.data_read_bank0(ptr_addr.wrapping_add(1)) as u16;
                self.pc = lo | (hi << 8);
            }
            0x7C => {
                let base = self.fetch16();
                let high_addr = self.op_addr();
                self.internal(high_addr);
                let ptr_addr = base.wrapping_add(self.index_x());
                let bank = (self.pbr as u32) << 16;
                let lo = self.data_read(bank | ptr_addr as u32) as u16;
                let hi = self.data_read(bank | ptr_addr.wrapping_add(1) as u32) as u16;
                self.pc = lo | (hi << 8);
            }
            _ => unreachable!(),
        }
    }

    fn exec_jml(&mut self, opcode: u8) {
        match opcode {
            0x5C => {
                let target = self.fetch16();
                let bank = self.fetch8();
                self.pc = target;
                self.pbr = bank;
            }
            0xDC => {
                let ptr_addr = self.fetch16();
                let lo = self.data_read_bank0(ptr_addr) as u16;
                let hi = self.data_read_bank0(ptr_addr.wrapping_add(1)) as u16;
                let bank = self.data_read_bank0(ptr_addr.wrapping_add(2));
                self.pc = lo | (hi << 8);
                self.pbr = bank;
            }
            _ => unreachable!(),
        }
    }

    fn exec_jsr_indx(&mut self) {
        let low = self.fetch8() as u16;
        let return_addr = self.pc.wrapping_sub(1);
        // Pousse l'adresse de l'octet haut de l'opérande (pc pointe dessus).
        let _ = return_addr;
        let push_high = self.pc;
        self.push8_plain((push_high >> 8) as u8);
        self.push8_plain(push_high as u8);
        let high = self.fetch8() as u16;
        let high_addr = self.op_addr();
        self.internal(high_addr);
        let base = low | (high << 8);
        let ptr_addr = base.wrapping_add(self.index_x());
        let bank = (self.pbr as u32) << 16;
        let lo = self.data_read(bank | ptr_addr as u32) as u16;
        let hi = self.data_read(bank | ptr_addr.wrapping_add(1) as u32) as u16;
        self.pc = lo | (hi << 8);
    }

    fn exec_brk_cop(&mut self, op: Op) {
        // Octet de signature (à la suite de l'opcode).
        let _sig = self.fetch8();
        if !self.e {
            self.push8_stack(self.pbr);
        }
        let return_addr = self.pc;
        self.push8_stack((return_addr >> 8) as u8);
        self.push8_stack(return_addr as u8);
        self.push8_stack(self.p);
        let vector: u16 = match (op, self.e) {
            (Brk, false) => 0xFFE6,
            (Brk, true) => 0xFFFE,
            (Cop, false) => 0xFFE4,
            (Cop, true) => 0xFFF4,
            _ => unreachable!(),
        };
        self.p |= FLAG_I;
        self.p &= !FLAG_D;
        self.bus.cpu_set_i_flag(true);
        let lo = self.vector_read(vector) as u16;
        let hi = self.vector_read(vector.wrapping_add(1)) as u16;
        self.pc = lo | (hi << 8);
        self.pbr = 0;
    }

    fn exec_wdm(&mut self) {
        // WDM : saute l'octet de signature sans le lire sur le bus (cycle interne).
        self.internal(self.pc_addr());
        self.pc = self.pc.wrapping_add(1);
    }

    fn exec_wai_stp(&mut self, op: Op) {
        if op == Wai {
            // Mesen : WAI n'ajoute aucun cycle après la lecture de l'opcode ;
            // l'attente consomme des cycles Idle (6 clocks) via PutHaltedState.
            self.halt = HaltState::WaitingInterrupt;
        } else {
            // STP : AddrMode_Imp (IdleOrRead) puis arrêt.
            self.idle_or_read();
            self.halt = HaltState::Stopped;
        }
    }

    fn exec_block_move(&mut self, op: Op) {
        // MVN/MVP sont interruptibles : une itération transfère un octet puis
        // remet PC sur l'opcode tant que A != $FFFF (modèle Mesen, qui
        // vérifie NMI/IRQ entre chaque octet).
        let dest_bank = self.fetch8();
        let src_bank = self.fetch8();
        let start_pc = self.pc.wrapping_sub(3);
        let increment = op == Mvn;
        let width = self.width_x();

        let src_addr = ((src_bank as u32) << 16) | (self.index_x() as u32);
        let dst_addr = ((dest_bank as u32) << 16) | (self.index_y() as u32);
        let val = self.data_read(src_addr);
        self.data_write(dst_addr, val);
        self.internal(dst_addr);
        self.internal(dst_addr);

        if increment {
            if width == 2 {
                self.x = self.x.wrapping_add(1);
                self.y = self.y.wrapping_add(1);
            } else {
                self.x = self.x.wrapping_add(1) & 0x00FF;
                self.y = self.y.wrapping_add(1) & 0x00FF;
            }
        } else if width == 2 {
            self.x = self.x.wrapping_sub(1);
            self.y = self.y.wrapping_sub(1);
        } else {
            self.x = self.x.wrapping_sub(1) & 0x00FF;
            self.y = self.y.wrapping_sub(1) & 0x00FF;
        }

        self.a = self.a.wrapping_sub(1);
        self.dbr = dest_bank;
        if self.a != 0xFFFF {
            self.pc = start_pc;
        }
    }
}

// ---------------------------------------------------------- arithmétique

/// ADC binaire sur `bits` = 8 (wide=false) ou 16 (wide=true).
/// Retourne (résultat, carry, overflow).
fn binary_adc(a: u16, b: u16, c: u8, wide: bool) -> (u16, bool, bool) {
    if wide {
        let sum = a as u32 + b as u32 + c as u32;
        let res = (sum & 0xFFFF) as u16;
        let carry = sum > 0xFFFF;
        let v = ((a ^ res) & (b ^ res) & 0x8000) != 0;
        (res, carry, v)
    } else {
        let aa = a & 0xFF;
        let bb = b & 0xFF;
        let sum = aa as u32 + bb as u32 + c as u32;
        let res = (sum & 0xFF) as u16;
        let carry = sum > 0xFF;
        let v = (((aa ^ res) & (bb ^ res)) & 0x80) != 0;
        (res, carry, v)
    }
}

/// SBC binaire (C = 1 signifie pas de retenue entrante / pas de borrow).
fn binary_sbc(a: u16, b: u16, c: u8, wide: bool) -> (u16, bool, bool) {
    let borrow = 1 - (c & 1);
    if wide {
        let diff = a as i32 - b as i32 - borrow as i32;
        let res = (diff & 0xFFFF) as u16;
        let carry = diff >= 0;
        let v = ((a ^ b) & (a ^ res) & 0x8000) != 0;
        (res, carry, v)
    } else {
        let aa = a & 0xFF;
        let bb = b & 0xFF;
        let diff = aa as i32 - bb as i32 - borrow as i32;
        let res = (diff & 0xFF) as u16;
        let carry = diff >= 0;
        let v = (((aa ^ bb) & (aa ^ res)) & 0x80) != 0;
        (res, carry, v)
    }
}

/// ADC décimal ; `nibbles` = 2 (8 bits) ou 4 (16 bits).
fn decimal_adc(a: u16, b: u16, c: u8, nibbles: u8) -> (u16, bool, bool) {
    let shift = 4 * (nibbles - 1);
    let sign: u16 = 1 << (4 * nibbles - 1);
    let mask: u16 = if nibbles == 4 { 0xFFFF } else { 0x00FF };
    let hi_mask: u16 = mask & (0x000F << shift);
    let mut res = 0u16;
    let mut carry = c & 1;
    let mut v = false;
    for i in 0..nibbles {
        let da = ((a >> (4 * i)) & 0xF) as u8;
        let db = ((b >> (4 * i)) & 0xF) as u8;
        let t = da + db + carry;
        let adj = t > 9;
        if i == nibbles - 1 {
            let s_hi = ((a & hi_mask) as u32 + (b & hi_mask) as u32 + ((carry as u32) << shift))
                & mask as u32;
            v = (((a & hi_mask) as u32 ^ s_hi) & ((b & hi_mask) as u32 ^ s_hi) & sign as u32) != 0;
        }
        let out = if adj { t + 6 } else { t };
        res |= ((out & 0xF) as u16) << (4 * i);
        carry = if adj { 1 } else { 0 };
    }
    (res, carry != 0, v)
}

/// SBC décimal.
fn decimal_sbc(a: u16, b: u16, c: u8, nibbles: u8) -> (u16, bool, bool) {
    let shift = 4 * (nibbles - 1);
    let sign: u16 = 1 << (4 * nibbles - 1);
    let mask: u16 = if nibbles == 4 { 0xFFFF } else { 0x00FF };
    let hi_mask: u16 = mask & (0x000F << shift);
    let mut res = 0u16;
    let mut borrow = 1 - (c & 1);
    let mut v = false;
    for i in 0..nibbles {
        let da = ((a >> (4 * i)) & 0xF) as i8;
        let db = ((b >> (4 * i)) & 0xF) as i8;
        let t = da - db - borrow as i8;
        let adj = t < 0;
        if i == nibbles - 1 {
            let s_hi = ((a & hi_mask) as u32)
                .wrapping_sub((b & hi_mask) as u32)
                .wrapping_sub((borrow as u32) << shift)
                & mask as u32;
            v = ((((a & hi_mask) as u32 ^ (b & hi_mask) as u32) & ((a & hi_mask) as u32 ^ s_hi))
                & sign as u32)
                != 0;
        }
        let out = if adj { t - 6 } else { t };
        res |= ((out as u8 & 0xF) as u16) << (4 * i);
        borrow = if adj { 1 } else { 0 };
    }
    (res, borrow == 0, v)
}

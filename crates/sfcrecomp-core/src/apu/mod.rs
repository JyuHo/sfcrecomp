//! APU SNES : S-SMP (SPC700) + ARAM 64 Ko + ports CPU + timers + S-DSP
//! (génération audio 32 kHz, voir `dsp`).
//!
//! Le chargement du programme SPC par le protocole IPL est émulé par une
//! machine à états native (sans embarquer la ROM IPL propriétaire).

mod dsp;
mod table;

pub use dsp::Dsp;
use table::{Instr, TABLE};

pub const PSW_N: u8 = 0x80;
pub const PSW_V: u8 = 0x40;
pub const PSW_P: u8 = 0x20;
pub const PSW_B: u8 = 0x10;
pub const PSW_H: u8 = 0x08;
pub const PSW_I: u8 = 0x04;
pub const PSW_Z: u8 = 0x02;
pub const PSW_C: u8 = 0x01;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Adc,
    Addw,
    And,
    And1,
    Asl,
    Bbc,
    Bbs,
    Bcc,
    Bcs,
    Beq,
    Bmi,
    Bne,
    Bpl,
    Bra,
    Brk,
    Bvc,
    Bvs,
    Call,
    Cbne,
    Clr1,
    Clrc,
    Clrp,
    Clrv,
    Cmp,
    Cmpw,
    Daa,
    Das,
    Dbnz,
    Dec,
    Decw,
    Di,
    Div,
    Ei,
    Eor,
    Eor1,
    Inc,
    Incw,
    Jmp,
    Lsr,
    Mov,
    Mov1,
    Movw,
    Mul,
    Nop,
    Not1,
    Notc,
    Or,
    Or1,
    Pcall,
    Pop,
    Push,
    Ret,
    Reti,
    Rol,
    Ror,
    Sbc,
    Set1,
    Setc,
    Setp,
    Sleep,
    Stop,
    Subw,
    Tcall,
    Tclr1,
    Tset1,
    Xcn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    None,
    A,
    Imm,
    Dp,
    DpX,
    Abs,
    AbsX,
    AbsY,
    IndX,
    IndDpX,
    IndDpY,
    DpImm,
    DpDp,
    PtrXPtrY,
    Acc,
    X,
    Y,
    Psw,
    Rel,
    DpRel,
    DpXRel,
    YRel,
    AbsBit,
    AbsBitInv,
    AbsBitToC,
    CToAbsBit,
    AImm,
    AIndX,
    AIndXInc,
    ADp,
    ADpX,
    AAbs,
    AAbsX,
    AAbsY,
    AIndDpX,
    AIndDpY,
    AX,
    AY,
    XA,
    YA,
    XSp,
    SpX,
    XImm,
    XDp,
    XDpY,
    XAbs,
    YImm,
    YDp,
    YDpX,
    YAbs,
    DpA,
    DpXreg,
    DpYreg,
    DpXA,
    DpXY,
    DpYX,
    AbsA,
    AbsXreg,
    AbsYreg,
    AbsXA,
    AbsYA,
    PtrXA,
    PtrXIncA,
    IndDpXA,
    IndDpYA,
    YaDp,
    DpYa,
    XAbsCmp,
    XImmCmp,
    XDpCmp,
    YAbsCmp,
    YImmCmp,
    YDpCmp,
    IndAbsX,
}

// Les variantes de mode CMP X/Y sont mappées vers XAbs/XDp/XImm/YAbs/YDp/YImm
// dans la table générée (voir table.rs) ; on garde XAbsCmp etc. pour éviter
// toute collision conceptuelle avec les modes MOV.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IplState {
    WaitCommand,
    WaitFirstCounter,
    TransferWaitCounter,
    Running,
}

pub struct Apu {
    pub aram: Box<[u8; 0x10000]>,
    /// Ports écrits par le CPU (lus par le SPC via $F4-$F7).
    pub in_port: [u8; 4],
    /// Ports écrits par le SPC (lus par le CPU via $2140-$2143).
    pub out_port: [u8; 4],

    pub control: u8,
    pub test: u8,
    pub dsp_addr: u8,
    dsp_readonly: bool,
    pub dsp: Dsp,
    dsp_accum: u32,
    flat_memory_for_test: bool,
    pub aux: [u8; 2],
    pub timer_target: [u8; 3],
    pub timer_out: [u8; 3],
    timer_accum: [u32; 3],

    // Registres SPC700.
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub psw: u8,
    halted: bool,
    pub cycles: u64,

    // Chargement IPL.
    ipl_state: IplState,
    ipl_addr: u16,
    ipl_counter: u8,
    ipl_dirty: bool,
    ipl_ready_cycle: u64,
    ipl_booted: bool,
    ipl_delay_accum: u32,
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

impl Apu {
    pub fn new() -> Self {
        let mut apu = Self {
            aram: Box::new([0u8; 0x10000]),
            in_port: [0; 4],
            out_port: [0; 4],
            control: 0xB0,
            test: 0x0A,
            dsp_addr: 0,
            dsp_readonly: false,
            dsp: Dsp::new(),
            dsp_accum: 0,
            flat_memory_for_test: false,
            aux: [0; 2],
            timer_target: [0; 3],
            timer_out: [0; 3],
            timer_accum: [0; 3],
            pc: 0,
            a: 0,
            x: 0,
            y: 0,
            sp: 0xEF,
            psw: 0,
            halted: false,
            cycles: 0,
            ipl_state: IplState::WaitCommand,
            ipl_addr: 0,
            ipl_counter: 0,
            ipl_dirty: false,
            ipl_ready_cycle: 0,
            ipl_booted: false,
            ipl_delay_accum: 0,
        };
        apu.reset();
        apu
    }

    pub fn reset(&mut self) {
        self.aram.fill(0);
        self.in_port = [0; 4];
        self.out_port = [0; 4];
        self.control = 0xB0;
        self.test = 0x0A;
        self.dsp_addr = 0;
        self.dsp_readonly = false;
        self.dsp.reset();
        self.dsp_accum = 0;
        self.flat_memory_for_test = false;
        self.aux = [0; 2];
        self.timer_target = [0; 3];
        self.timer_out = [0; 3];
        self.timer_accum = [0; 3];
        self.pc = 0;
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.sp = 0xEF;
        self.psw = 0;
        self.halted = false;
        self.cycles = 0;
        self.ipl_state = IplState::WaitCommand;
        self.ipl_addr = 0;
        self.ipl_counter = 0;
        self.ipl_dirty = false;
        self.ipl_ready_cycle = 0;
        self.ipl_booted = false;
        self.ipl_delay_accum = 0;
    }

    pub fn is_running(&self) -> bool {
        self.ipl_state == IplState::Running
    }

    // ------------------------------------------------------- ports CPU

    pub fn cpu_read_port(&self, idx: usize) -> u8 {
        self.out_port[idx & 3]
    }

    pub fn cpu_write_port(&mut self, idx: usize, val: u8) {
        self.in_port[idx & 3] = val;
        self.ipl_dirty = true;
    }

    /// À appeler à la fin de chaque instruction CPU : traite le protocole IPL
    /// une fois que tous les octets d'un éventuel accès 16 bits sont écrits.
    pub fn service_ipl(&mut self) {
        // Démarrage du moniteur IPL côté SPC700 : les ports $AA/$BB ne sont
        // publiés qu'après ~2427 cycles APU (≈ 50 900 clocks master, temps
        // mesuré sur Mesen pour l'exécution du boot IPL).
        if !self.ipl_booted && self.cycles >= 2427 {
            self.ipl_booted = true;
            self.out_port[0] = 0xAA;
            self.out_port[1] = 0xBB;
        }
        if self.ipl_booted
            && self.ipl_dirty
            && self.ipl_state != IplState::Running
            && self.cycles >= self.ipl_ready_cycle
        {
            self.ipl_dirty = false;
            let before = self.out_port;
            let before_state = self.ipl_state;
            self.poll_ipl();
            if self.out_port != before || self.ipl_state != before_state {
                // Latence de transfert IPL : ~24,79 cycles APU par octet
                // (calibrée sur Mesen : durée d'upload de F-Zero et boucle de
                // polling CPU).
                self.ipl_delay_accum += 754;
                let extra = self.ipl_delay_accum / 1000;
                self.ipl_delay_accum %= 1000;
                self.ipl_ready_cycle = self.cycles.wrapping_add(24 + extra as u64);
            }
        }
    }

    fn poll_ipl(&mut self) {
        match self.ipl_state {
            IplState::WaitCommand => {
                if self.in_port[0] == 0xCC {
                    let addr = self.in_port[2] as u16 | ((self.in_port[3] as u16) << 8);
                    self.out_port[0] = 0xCC;
                    if self.in_port[1] == 0 {
                        self.start_running(addr);
                    } else {
                        self.ipl_addr = addr;
                        self.ipl_state = IplState::WaitFirstCounter;
                    }
                }
            }
            IplState::WaitFirstCounter => {
                if self.in_port[0] == 0x00 {
                    self.ipl_counter = 0;
                    let addr = self.ipl_addr;
                    self.aram[addr as usize] = self.in_port[1];
                    self.ipl_addr = addr.wrapping_add(1);
                    self.out_port[0] = 0x00;
                    self.ipl_counter = self.ipl_counter.wrapping_add(1);
                    self.ipl_state = IplState::TransferWaitCounter;
                }
            }
            IplState::TransferWaitCounter => {
                let expected = self.ipl_counter;
                let got = self.in_port[0];
                if got == expected {
                    let addr = self.ipl_addr;
                    self.aram[addr as usize] = self.in_port[1];
                    self.ipl_addr = addr.wrapping_add(1);
                    self.out_port[0] = got;
                    self.ipl_counter = self.ipl_counter.wrapping_add(1);
                } else if got != self.out_port[0] {
                    // Fin de transfert : le CPU a sauté des valeurs de
                    // compteur pour signaler la fin (ou un nouveau bloc).
                    self.out_port[0] = got;
                    let addr = self.in_port[2] as u16 | ((self.in_port[3] as u16) << 8);
                    if self.in_port[1] == 0 {
                        self.start_running(addr);
                    } else {
                        self.ipl_addr = addr;
                        self.ipl_state = IplState::WaitFirstCounter;
                    }
                }
            }
            IplState::Running => {}
        }
    }

    fn start_running(&mut self, addr: u16) {
        self.ipl_state = IplState::Running;
        self.pc = addr;
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.sp = 0xEF;
        self.psw = 0;
        self.halted = false;
    }

    // ---------------------------------------------------- exécution SPC

    /// Exécute le SPC700 jusqu'à ce que `cycles` (horloge 1.024 MHz) atteigne
    /// `target`. En mode IPL (pas encore de programme), avance simplement
    /// l'horloge.
    pub fn run_until(&mut self, target: u64) {
        if self.ipl_state != IplState::Running {
            let delta = target.saturating_sub(self.cycles);
            self.cycles = self.cycles.max(target);
            self.advance_dsp(delta as u32);
            return;
        }
        let mut guard = 0u32;
        while self.cycles < target && !self.halted && guard < 100_000 {
            self.step_instruction();
            guard += 1;
        }
        if self.cycles < target {
            let delta = target - self.cycles;
            self.cycles = target;
            self.advance_dsp(delta as u32);
        }
    }

    /// Avance le S-DSP d'un échantillon tous les 32 cycles SPC700 (32 kHz).
    fn advance_dsp(&mut self, cycles: u32) {
        if cycles == 0 {
            return;
        }
        self.dsp_accum += cycles;
        while self.dsp_accum >= 32 {
            self.dsp_accum -= 32;
            let aram = &mut *self.aram;
            self.dsp.sample(aram);
        }
    }

    /// Vide le tampon PCM stéréo entrelacé (i16 L,R) produit par le S-DSP.
    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        out.extend_from_slice(&self.dsp.audio);
        self.dsp.audio.clear();
    }

    /// Prépare le SPC700 pour un test unitaire (état arbitraire, sans IPL).
    #[doc(hidden)]
    pub fn force_state_for_test(&mut self, pc: u16, a: u8, x: u8, y: u8, sp: u8, psw: u8) {
        self.ipl_state = IplState::Running;
        self.pc = pc;
        self.a = a;
        self.x = x;
        self.y = y;
        self.sp = sp;
        self.psw = psw;
        self.halted = false;
        self.flat_memory_for_test = true;
    }

    /// Exécute une seule instruction SPC700 (tests de conformité).
    #[doc(hidden)]
    pub fn step_for_test(&mut self) {
        self.step_instruction();
    }

    fn step_instruction(&mut self) {
        let opcode = self.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        let instr = TABLE[opcode as usize];
        let mut extra = 0u8;
        self.execute(opcode, instr, &mut extra);
        let total = instr.cycles.saturating_add(extra) as u64;
        self.cycles = self.cycles.wrapping_add(total);
        self.tick_timers(total as u32);
        self.advance_dsp(total as u32);
    }

    fn tick_timers(&mut self, cycles: u32) {
        for t in 0..3 {
            if self.control & (1 << t) == 0 {
                continue;
            }
            let rate = if t == 2 { 16u32 } else { 128u32 };
            let interval = (self.timer_target[t] as u32 + 1) * rate;
            self.timer_accum[t] += cycles;
            while self.timer_accum[t] >= interval {
                self.timer_accum[t] -= interval;
                self.timer_out[t] = (self.timer_out[t] + 1) & 0x0F;
            }
        }
    }

    // -------------------------------------------------- mémoire SPC

    fn read(&mut self, addr: u16) -> u8 {
        if !self.flat_memory_for_test {
            if (0x00F0..=0x00FF).contains(&addr) {
                return self.read_io(addr as u8);
            }
            if addr >= 0xFFC0 && (self.control & 0x80) != 0 {
                // ROM IPL non fournie : lecture neutre.
                return 0x00;
            }
        }
        self.aram[addr as usize]
    }

    fn write(&mut self, addr: u16, val: u8) {
        if !self.flat_memory_for_test && (0x00F0..=0x00FF).contains(&addr) {
            self.write_io(addr as u8, val);
        } else {
            self.aram[addr as usize] = val;
        }
    }

    fn read_io(&mut self, reg: u8) -> u8 {
        match reg {
            0xF2 => self.dsp_addr & 0x7F,
            0xF3 => self.dsp.read(self.dsp_addr),
            0xF4..=0xF7 => self.in_port[(reg - 0xF4) as usize],
            0xF8 | 0xF9 => self.aux[(reg - 0xF8) as usize],
            0xFD..=0xFF => {
                let i = (reg - 0xFD) as usize;
                let v = self.timer_out[i];
                self.timer_out[i] = 0;
                v
            }
            _ => 0,
        }
    }

    fn write_io(&mut self, reg: u8, val: u8) {
        match reg {
            0xF0 => self.test = val,
            0xF1 => {
                let old = self.control;
                if val & 0x10 != 0 {
                    self.in_port[0] = 0;
                    self.in_port[1] = 0;
                }
                if val & 0x20 != 0 {
                    self.in_port[2] = 0;
                    self.in_port[3] = 0;
                }
                for t in 0..3 {
                    let bit = 1 << t;
                    if val & bit != 0 && old & bit == 0 {
                        self.timer_accum[t] = 0;
                        self.timer_out[t] = 0;
                    }
                }
                self.control = val;
            }
            0xF2 => {
                self.dsp_addr = val & 0x7F;
                self.dsp_readonly = val & 0x80 != 0;
            }
            0xF3 => {
                if !self.dsp_readonly {
                    let aram = &mut *self.aram;
                    self.dsp.write(self.dsp_addr, val, aram);
                }
            }
            0xF4..=0xF7 => self.out_port[(reg - 0xF4) as usize] = val,
            0xF8 | 0xF9 => self.aux[(reg - 0xF8) as usize] = val,
            0xFA..=0xFC => self.timer_target[(reg - 0xFA) as usize] = val,
            _ => {}
        }
    }

    fn fetch8(&mut self) -> u8 {
        let v = self.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self) -> u16 {
        let lo = self.fetch8() as u16;
        let hi = self.fetch8() as u16;
        lo | (hi << 8)
    }

    fn dp_base(&self) -> u16 {
        ((self.psw as u16) & PSW_P as u16) << 3
    }

    fn dp_addr(&self, off: u8) -> u16 {
        self.dp_base() | off as u16
    }

    fn read16(&mut self, addr: u16) -> u16 {
        let lo = self.read(addr) as u16;
        let hi = self.read(addr.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    fn read16_dp(&mut self, off: u8) -> u16 {
        let base = self.dp_base();
        let lo = self.read(base | off as u16) as u16;
        let hi = self.read(base | off.wrapping_add(1) as u16) as u16;
        lo | (hi << 8)
    }

    fn write16_dp(&mut self, off: u8, val: u16) {
        let base = self.dp_base();
        self.write(base | off as u16, val as u8);
        self.write(base | off.wrapping_add(1) as u16, (val >> 8) as u8);
    }

    fn push(&mut self, val: u8) {
        let addr = 0x0100 | self.sp as u16;
        self.write(addr, val);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pop(&mut self) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        let addr = 0x0100 | self.sp as u16;
        self.read(addr)
    }

    fn set_nz8(&mut self, v: u8) {
        self.psw &= !(PSW_N | PSW_Z);
        if v & 0x80 != 0 {
            self.psw |= PSW_N;
        }
        if v == 0 {
            self.psw |= PSW_Z;
        }
    }

    fn set_nz16(&mut self, v: u16) {
        self.psw &= !(PSW_N | PSW_Z);
        if v & 0x8000 != 0 {
            self.psw |= PSW_N;
        }
        if v == 0 {
            self.psw |= PSW_Z;
        }
    }

    fn flag(&self, f: u8) -> bool {
        self.psw & f != 0
    }

    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.psw |= f;
        } else {
            self.psw &= !f;
        }
    }

    /// Adresse d'un opérande de lecture pour les opérations ALU style A.
    fn read_alu_operand(&mut self, mode: Mode) -> u8 {
        match mode {
            Mode::Imm => self.fetch8(),
            Mode::IndX => {
                let a = self.dp_addr(self.x);
                self.read(a)
            }
            Mode::Dp => {
                let off = self.fetch8();
                let a = self.dp_addr(off);
                self.read(a)
            }
            Mode::DpX => {
                let off = self.fetch8();
                let a = self.dp_addr(off.wrapping_add(self.x));
                self.read(a)
            }
            Mode::Abs => {
                let a = self.fetch16();
                self.read(a)
            }
            Mode::AbsX => {
                let a = self.fetch16().wrapping_add(self.x as u16);
                self.read(a)
            }
            Mode::AbsY => {
                let a = self.fetch16().wrapping_add(self.y as u16);
                self.read(a)
            }
            Mode::IndDpX => {
                let off = self.fetch8();
                let ptr = self.read16_dp(off.wrapping_add(self.x));
                self.read(ptr)
            }
            Mode::IndDpY => {
                let off = self.fetch8();
                let ptr = self.read16_dp(off).wrapping_add(self.y as u16);
                self.read(ptr)
            }
            _ => 0,
        }
    }

    fn read_a_mode(&mut self, mode: Mode) -> u8 {
        match mode {
            Mode::AImm => self.fetch8(),
            Mode::AIndX => {
                let a = self.dp_addr(self.x);
                self.read(a)
            }
            Mode::AIndXInc => {
                let a = self.dp_addr(self.x);
                let v = self.read(a);
                self.x = self.x.wrapping_add(1);
                v
            }
            Mode::ADp => {
                let off = self.fetch8();
                let a = self.dp_addr(off);
                self.read(a)
            }
            Mode::ADpX => {
                let off = self.fetch8();
                let a = self.dp_addr(off.wrapping_add(self.x));
                self.read(a)
            }
            Mode::AAbs => {
                let a = self.fetch16();
                self.read(a)
            }
            Mode::AAbsX => {
                let a = self.fetch16().wrapping_add(self.x as u16);
                self.read(a)
            }
            Mode::AAbsY => {
                let a = self.fetch16().wrapping_add(self.y as u16);
                self.read(a)
            }
            Mode::AIndDpX => {
                let off = self.fetch8();
                let ptr = self.read16_dp(off.wrapping_add(self.x));
                self.read(ptr)
            }
            Mode::AIndDpY => {
                let off = self.fetch8();
                let ptr = self.read16_dp(off).wrapping_add(self.y as u16);
                self.read(ptr)
            }
            _ => 0,
        }
    }

    fn alu_op(&mut self, op: Op, a: u8, m: u8) -> u8 {
        match op {
            Op::Or => {
                let r = a | m;
                self.set_nz8(r);
                r
            }
            Op::And => {
                let r = a & m;
                self.set_nz8(r);
                r
            }
            Op::Eor => {
                let r = a ^ m;
                self.set_nz8(r);
                r
            }
            Op::Adc => {
                let c = self.flag(PSW_C) as u16;
                let sum = a as u16 + m as u16 + c;
                let r = sum as u8;
                let h = ((a & 0x0F) as u16 + (m & 0x0F) as u16 + c) > 0x0F;
                let v = ((a as u16 ^ sum) & (m as u16 ^ sum) & 0x80) != 0;
                self.set_flag(PSW_C, sum > 0xFF);
                self.set_flag(PSW_H, h);
                self.set_flag(PSW_V, v);
                self.set_nz8(r);
                r
            }
            Op::Sbc => {
                let borrow = 1 - (self.flag(PSW_C) as i16);
                let diff = a as i16 - m as i16 - borrow;
                let r = diff as u8;
                let h = ((a & 0x0F) as i16 - (m & 0x0F) as i16 - borrow) >= 0;
                let v = ((a ^ m) & (a ^ r) & 0x80) != 0;
                self.set_flag(PSW_C, diff >= 0);
                self.set_flag(PSW_H, h);
                self.set_flag(PSW_V, v);
                self.set_nz8(r);
                r
            }
            _ => 0,
        }
    }

    fn do_compare(&mut self, reg: u8, m: u8) {
        let diff = reg as i16 - m as i16;
        self.set_flag(PSW_C, reg >= m);
        self.set_nz8(diff as u8);
    }

    fn execute(&mut self, opcode: u8, instr: Instr, extra: &mut u8) {
        let op = instr.op;
        let mode = instr.mode;
        match op {
            Op::Nop => {}
            Op::Or | Op::And | Op::Eor | Op::Adc | Op::Sbc => match mode {
                Mode::DpImm => {
                    let imm = self.fetch8();
                    let off = self.fetch8();
                    let addr = self.dp_addr(off);
                    let old = self.read(addr);
                    let r = self.alu_op(op, old, imm);
                    self.write(addr, r);
                }
                Mode::DpDp => {
                    let src = self.fetch8();
                    let dst = self.fetch8();
                    let sa = self.dp_addr(src);
                    let da = self.dp_addr(dst);
                    let old = self.read(da);
                    let m = self.read(sa);
                    let r = self.alu_op(op, old, m);
                    self.write(da, r);
                }
                Mode::PtrXPtrY => {
                    let da = self.dp_addr(self.x);
                    let sa = self.dp_addr(self.y);
                    let old = self.read(da);
                    let m = self.read(sa);
                    let r = self.alu_op(op, old, m);
                    self.write(da, r);
                }
                _ => {
                    let m = self.read_alu_operand(mode);
                    let a = self.a;
                    let r = self.alu_op(op, a, m);
                    self.a = r;
                }
            },
            Op::Cmp => match mode {
                Mode::XDpCmp | Mode::XDp => {
                    let off = self.fetch8();
                    let a = self.dp_addr(off);
                    let m = self.read(a);
                    let x = self.x;
                    self.do_compare(x, m);
                }
                Mode::XAbsCmp | Mode::XAbs => {
                    let a = self.fetch16();
                    let m = self.read(a);
                    let x = self.x;
                    self.do_compare(x, m);
                }
                Mode::XImmCmp | Mode::XImm => {
                    let m = self.fetch8();
                    let x = self.x;
                    self.do_compare(x, m);
                }
                Mode::YDpCmp | Mode::YDp => {
                    let off = self.fetch8();
                    let a = self.dp_addr(off);
                    let m = self.read(a);
                    let y = self.y;
                    self.do_compare(y, m);
                }
                Mode::YAbsCmp | Mode::YAbs => {
                    let a = self.fetch16();
                    let m = self.read(a);
                    let y = self.y;
                    self.do_compare(y, m);
                }
                Mode::YImmCmp | Mode::YImm => {
                    let m = self.fetch8();
                    let y = self.y;
                    self.do_compare(y, m);
                }
                Mode::DpImm => {
                    let imm = self.fetch8();
                    let off = self.fetch8();
                    let a = self.dp_addr(off);
                    let old = self.read(a);
                    self.do_compare(old, imm);
                }
                Mode::DpDp => {
                    let src = self.fetch8();
                    let dst = self.fetch8();
                    let sa = self.dp_addr(src);
                    let da = self.dp_addr(dst);
                    let old = self.read(da);
                    let m = self.read(sa);
                    self.do_compare(old, m);
                }
                Mode::PtrXPtrY => {
                    let da = self.dp_addr(self.x);
                    let sa = self.dp_addr(self.y);
                    let old = self.read(da);
                    let m = self.read(sa);
                    self.do_compare(old, m);
                }
                _ => {
                    let m = self.read_alu_operand(mode);
                    let a = self.a;
                    self.do_compare(a, m);
                }
            },
            Op::Mov => self.exec_mov(mode),
            Op::Movw => match mode {
                Mode::YaDp => {
                    let off = self.fetch8();
                    let v = self.read16_dp(off);
                    self.a = v as u8;
                    self.y = (v >> 8) as u8;
                    self.set_nz16(v);
                }
                Mode::DpYa => {
                    let off = self.fetch8();
                    let v = self.a as u16 | ((self.y as u16) << 8);
                    self.write16_dp(off, v);
                }
                _ => {}
            },
            Op::Addw | Op::Subw => {
                let off = self.fetch8();
                let m = self.read16_dp(off);
                let ya = self.a as u16 | ((self.y as u16) << 8);
                if op == Op::Addw {
                    let sum = ya as u32 + m as u32;
                    let res = sum as u16;
                    let h = ((ya & 0x0FFF) as u32 + (m & 0x0FFF) as u32) > 0x0FFF;
                    let v = (((ya ^ res) & (m ^ res)) & 0x8000) != 0;
                    self.a = res as u8;
                    self.y = (res >> 8) as u8;
                    self.set_nz16(res);
                    self.set_flag(PSW_C, sum > 0xFFFF);
                    self.set_flag(PSW_V, v);
                    self.set_flag(PSW_H, h);
                } else {
                    let diff = ya as i32 - m as i32;
                    let res = diff as u16;
                    let h = ((ya & 0x0FFF) as i32 - (m & 0x0FFF) as i32) >= 0;
                    let v = (((ya ^ m) & (ya ^ res)) & 0x8000) != 0;
                    self.a = res as u8;
                    self.y = (res >> 8) as u8;
                    self.set_nz16(res);
                    self.set_flag(PSW_C, diff >= 0);
                    self.set_flag(PSW_V, v);
                    self.set_flag(PSW_H, h);
                }
            }
            Op::Cmpw => {
                let off = self.fetch8();
                let m = self.read16_dp(off);
                let ya = self.a as u16 | ((self.y as u16) << 8);
                let diff = ya.wrapping_sub(m);
                self.set_nz16(diff);
                self.set_flag(PSW_C, ya >= m);
            }
            Op::Mul => {
                let prod = self.y as u16 * self.a as u16;
                self.a = prod as u8;
                self.y = (prod >> 8) as u8;
                let y = self.y;
                self.set_nz8(y);
            }
            Op::Div => {
                let ya = (self.a as u16) | ((self.y as u16) << 8);
                let y = self.y;
                let x = self.x;
                self.set_flag(PSW_H, (y & 0x0F) >= (x & 0x0F));
                self.set_flag(PSW_V, y >= x);
                if (y as u16) < ((x as u16) << 1) {
                    let q = if x == 0 { 0xFF } else { (ya / x as u16) as u8 };
                    let r = if x == 0 { 0xFF } else { (ya % x as u16) as u8 };
                    self.a = q;
                    self.y = r;
                } else {
                    let xs = x as u32;
                    let diff = (ya as u32) - (xs << 9);
                    let q = 255 - diff / (256 - xs);
                    let r = xs + diff % (256 - xs);
                    self.a = q as u8;
                    self.y = r as u8;
                }
                let a = self.a;
                self.set_nz8(a);
            }
            Op::Daa => {
                let mut a = self.a;
                let h = self.flag(PSW_H);
                let mut c = self.flag(PSW_C);
                if c || a > 0x99 {
                    a = a.wrapping_add(0x60);
                    c = true;
                } else {
                    c = false;
                }
                if h || (a & 0x0F) > 0x09 {
                    a = a.wrapping_add(0x06);
                }
                self.a = a;
                self.set_flag(PSW_C, c);
                self.set_nz8(a);
            }
            Op::Das => {
                let mut a = self.a;
                let h = self.flag(PSW_H);
                let mut c = self.flag(PSW_C);
                if !c || a > 0x99 {
                    a = a.wrapping_sub(0x60);
                    c = false;
                } else {
                    c = true;
                }
                if !h || (a & 0x0F) > 0x09 {
                    a = a.wrapping_sub(0x06);
                }
                self.a = a;
                self.set_flag(PSW_C, c);
                self.set_nz8(a);
            }
            Op::Xcn => {
                self.a = self.a.rotate_left(4);
                let a = self.a;
                self.set_nz8(a);
            }
            Op::Asl | Op::Lsr | Op::Rol | Op::Ror => self.exec_shift(op, mode),
            Op::Inc | Op::Dec => self.exec_incdec(op, mode),
            Op::Incw | Op::Decw => {
                let off = self.fetch8();
                let v = self.read16_dp(off);
                let nv = if op == Op::Incw {
                    v.wrapping_add(1)
                } else {
                    v.wrapping_sub(1)
                };
                self.write16_dp(off, nv);
                self.set_nz16(nv);
            }
            Op::Bpl
            | Op::Bmi
            | Op::Bvc
            | Op::Bvs
            | Op::Bcc
            | Op::Bcs
            | Op::Bne
            | Op::Beq
            | Op::Bra => {
                let rel = self.fetch8() as i8 as i16 as u16;
                let take = match op {
                    Op::Bpl => !self.flag(PSW_N),
                    Op::Bmi => self.flag(PSW_N),
                    Op::Bvc => !self.flag(PSW_V),
                    Op::Bvs => self.flag(PSW_V),
                    Op::Bcc => !self.flag(PSW_C),
                    Op::Bcs => self.flag(PSW_C),
                    Op::Bne => !self.flag(PSW_Z),
                    Op::Beq => self.flag(PSW_Z),
                    Op::Bra => true,
                    _ => false,
                };
                if take {
                    self.pc = self.pc.wrapping_add(rel);
                    if op != Op::Bra {
                        *extra = instr.taken_extra;
                    }
                }
            }
            Op::Bbs | Op::Bbc => {
                let off = self.fetch8();
                let rel = self.fetch8() as i8 as i16 as u16;
                let bit = (opcode >> 5) & 7;
                let addr = self.dp_addr(off);
                let v = self.read(addr);
                let set = v & (1 << bit) != 0;
                let is_bbs = opcode & 0x10 == 0;
                let take = if is_bbs { set } else { !set };
                if take {
                    self.pc = self.pc.wrapping_add(rel);
                    *extra = instr.taken_extra;
                }
            }
            Op::Cbne => {
                let (addr, rel) = if mode == Mode::DpXRel {
                    let off = self.fetch8();
                    let rel = self.fetch8() as i8 as i16 as u16;
                    (self.dp_addr(off.wrapping_add(self.x)), rel)
                } else {
                    let off = self.fetch8();
                    let rel = self.fetch8() as i8 as i16 as u16;
                    (self.dp_addr(off), rel)
                };
                let v = self.read(addr);
                let a = self.a;
                if a != v {
                    self.pc = self.pc.wrapping_add(rel);
                    *extra = instr.taken_extra;
                }
            }
            Op::Dbnz => match mode {
                Mode::DpRel => {
                    let off = self.fetch8();
                    let rel = self.fetch8() as i8 as i16 as u16;
                    let addr = self.dp_addr(off);
                    let v = self.read(addr).wrapping_sub(1);
                    self.write(addr, v);
                    if v != 0 {
                        self.pc = self.pc.wrapping_add(rel);
                        *extra = instr.taken_extra;
                    }
                }
                Mode::YRel => {
                    let rel = self.fetch8() as i8 as i16 as u16;
                    self.y = self.y.wrapping_sub(1);
                    if self.y != 0 {
                        self.pc = self.pc.wrapping_add(rel);
                        *extra = instr.taken_extra;
                    }
                }
                _ => {}
            },
            Op::Push => {
                let v = match mode {
                    Mode::A => self.a,
                    Mode::X => self.x,
                    Mode::Y => self.y,
                    Mode::Psw => self.psw,
                    _ => 0,
                };
                self.push(v);
            }
            Op::Pop => {
                let v = self.pop();
                match mode {
                    Mode::A => self.a = v,
                    Mode::X => self.x = v,
                    Mode::Y => self.y = v,
                    Mode::Psw => self.psw = v,
                    _ => {}
                }
            }
            Op::Clrc => self.set_flag(PSW_C, false),
            Op::Setc => self.set_flag(PSW_C, true),
            Op::Notc => {
                let c = self.flag(PSW_C);
                self.set_flag(PSW_C, !c);
            }
            Op::Clrv => {
                self.set_flag(PSW_V, false);
                self.set_flag(PSW_H, false);
            }
            Op::Clrp => self.set_flag(PSW_P, false),
            Op::Setp => self.set_flag(PSW_P, true),
            Op::Ei => self.set_flag(PSW_I, true),
            Op::Di => self.set_flag(PSW_I, false),
            Op::Set1 | Op::Clr1 => {
                let off = self.fetch8();
                let bit = (opcode >> 5) & 7;
                let addr = self.dp_addr(off);
                let mut v = self.read(addr);
                let is_set = opcode & 0x10 == 0;
                if is_set {
                    v |= 1 << bit;
                } else {
                    v &= !(1 << bit);
                }
                self.write(addr, v);
            }
            Op::Tset1 | Op::Tclr1 => {
                let addr = self.fetch16();
                let old = self.read(addr);
                let diff = self.a.wrapping_sub(old);
                let n = diff & 0x80 != 0;
                let z = diff == 0;
                self.set_flag(PSW_N, n);
                self.set_flag(PSW_Z, z);
                let newv = if op == Op::Tset1 {
                    old | self.a
                } else {
                    old & !self.a
                };
                self.write(addr, newv);
            }
            Op::Or1 | Op::And1 | Op::Eor1 | Op::Not1 | Op::Mov1 => {
                let w = self.fetch16();
                let addr = w & 0x1FFF;
                let bit = ((w >> 13) & 7) as u8;
                let v = self.read(addr);
                let b = (v >> bit) & 1 != 0;
                let c = self.flag(PSW_C);
                match (op, mode) {
                    (Op::Or1, Mode::AbsBit) => self.set_flag(PSW_C, c || b),
                    (Op::Or1, Mode::AbsBitInv) => self.set_flag(PSW_C, c || !b),
                    (Op::And1, Mode::AbsBit) => self.set_flag(PSW_C, c && b),
                    (Op::And1, Mode::AbsBitInv) => self.set_flag(PSW_C, c && !b),
                    (Op::Eor1, _) => self.set_flag(PSW_C, c ^ b),
                    (Op::Mov1, Mode::AbsBitToC) => self.set_flag(PSW_C, b),
                    (Op::Mov1, Mode::CToAbsBit) => {
                        let nv = if c { v | (1 << bit) } else { v & !(1 << bit) };
                        self.write(addr, nv);
                    }
                    (Op::Not1, _) => {
                        let nv = v ^ (1 << bit);
                        self.write(addr, nv);
                    }
                    _ => {}
                }
            }
            Op::Jmp => match mode {
                Mode::Abs => {
                    self.pc = self.fetch16();
                }
                Mode::IndAbsX => {
                    let base = self.fetch16().wrapping_add(self.x as u16);
                    let target = self.read16(base);
                    self.pc = target;
                }
                _ => {}
            },
            Op::Call => {
                let target = self.fetch16();
                let ret = self.pc;
                self.push((ret >> 8) as u8);
                self.push(ret as u8);
                self.pc = target;
            }
            Op::Pcall => {
                let up = self.fetch8();
                let ret = self.pc;
                self.push((ret >> 8) as u8);
                self.push(ret as u8);
                self.pc = 0xFF00 | up as u16;
            }
            Op::Tcall => {
                let n = (opcode >> 4) as u16;
                let ret = self.pc;
                self.push((ret >> 8) as u8);
                self.push(ret as u8);
                let vec = 0xFFDEu16.wrapping_sub(2 * n);
                let target = self.read16(vec);
                self.pc = target;
            }
            Op::Brk => {
                let ret = self.pc;
                self.push((ret >> 8) as u8);
                self.push(ret as u8);
                let p = self.psw;
                self.push(p);
                self.psw = (self.psw | PSW_B) & !PSW_I;
                let target = self.read16(0xFFDE);
                self.pc = target;
            }
            Op::Ret => {
                let lo = self.pop() as u16;
                let hi = self.pop() as u16;
                self.pc = lo | (hi << 8);
            }
            Op::Reti => {
                self.psw = self.pop();
                let lo = self.pop() as u16;
                let hi = self.pop() as u16;
                self.pc = lo | (hi << 8);
            }
            Op::Sleep | Op::Stop => {
                self.halted = true;
            }
        }
    }

    fn exec_mov(&mut self, mode: Mode) {
        match mode {
            Mode::AImm
            | Mode::AIndX
            | Mode::AIndXInc
            | Mode::ADp
            | Mode::ADpX
            | Mode::AAbs
            | Mode::AAbsX
            | Mode::AAbsY
            | Mode::AIndDpX
            | Mode::AIndDpY => {
                let v = self.read_a_mode(mode);
                self.a = v;
                self.set_nz8(v);
            }
            Mode::XImm => {
                let v = self.fetch8();
                self.x = v;
                self.set_nz8(v);
            }
            Mode::XDp => {
                let off = self.fetch8();
                let a = self.dp_addr(off);
                let v = self.read(a);
                self.x = v;
                self.set_nz8(v);
            }
            Mode::XDpY => {
                let off = self.fetch8();
                let a = self.dp_addr(off.wrapping_add(self.y));
                let v = self.read(a);
                self.x = v;
                self.set_nz8(v);
            }
            Mode::XAbs => {
                let a = self.fetch16();
                let v = self.read(a);
                self.x = v;
                self.set_nz8(v);
            }
            Mode::YImm => {
                let v = self.fetch8();
                self.y = v;
                self.set_nz8(v);
            }
            Mode::YDp => {
                let off = self.fetch8();
                let a = self.dp_addr(off);
                let v = self.read(a);
                self.y = v;
                self.set_nz8(v);
            }
            Mode::YDpX => {
                let off = self.fetch8();
                let a = self.dp_addr(off.wrapping_add(self.x));
                let v = self.read(a);
                self.y = v;
                self.set_nz8(v);
            }
            Mode::YAbs => {
                let a = self.fetch16();
                let v = self.read(a);
                self.y = v;
                self.set_nz8(v);
            }
            Mode::AX => {
                self.a = self.x;
                let v = self.a;
                self.set_nz8(v);
            }
            Mode::AY => {
                self.a = self.y;
                let v = self.a;
                self.set_nz8(v);
            }
            Mode::XA => {
                self.x = self.a;
                let v = self.x;
                self.set_nz8(v);
            }
            Mode::YA => {
                self.y = self.a;
                let v = self.y;
                self.set_nz8(v);
            }
            Mode::XSp => {
                self.x = self.sp;
                let v = self.x;
                self.set_nz8(v);
            }
            Mode::SpX => {
                self.sp = self.x;
            }
            Mode::DpA
            | Mode::DpXreg
            | Mode::DpYreg
            | Mode::DpXA
            | Mode::DpXY
            | Mode::DpYX
            | Mode::AbsA
            | Mode::AbsXreg
            | Mode::AbsYreg
            | Mode::AbsXA
            | Mode::AbsYA => {
                let (addr, val) = match mode {
                    Mode::DpA => {
                        let off = self.fetch8();
                        (self.dp_addr(off), self.a)
                    }
                    Mode::DpXreg => {
                        let off = self.fetch8();
                        (self.dp_addr(off), self.x)
                    }
                    Mode::DpYreg => {
                        let off = self.fetch8();
                        (self.dp_addr(off), self.y)
                    }
                    Mode::DpXA => {
                        let off = self.fetch8();
                        (self.dp_addr(off.wrapping_add(self.x)), self.a)
                    }
                    Mode::DpXY => {
                        let off = self.fetch8();
                        (self.dp_addr(off.wrapping_add(self.x)), self.y)
                    }
                    Mode::DpYX => {
                        let off = self.fetch8();
                        (self.dp_addr(off.wrapping_add(self.y)), self.x)
                    }
                    Mode::AbsA => {
                        let a = self.fetch16();
                        (a, self.a)
                    }
                    Mode::AbsXreg => {
                        let a = self.fetch16();
                        (a, self.x)
                    }
                    Mode::AbsYreg => {
                        let a = self.fetch16();
                        (a, self.y)
                    }
                    Mode::AbsXA => {
                        let a = self.fetch16().wrapping_add(self.x as u16);
                        (a, self.a)
                    }
                    Mode::AbsYA => {
                        let a = self.fetch16().wrapping_add(self.y as u16);
                        (a, self.a)
                    }
                    _ => (0, 0),
                };
                self.write(addr, val);
            }
            Mode::PtrXA => {
                let addr = self.dp_addr(self.x);
                let a = self.a;
                self.write(addr, a);
            }
            Mode::PtrXIncA => {
                let addr = self.dp_addr(self.x);
                let a = self.a;
                self.write(addr, a);
                self.x = self.x.wrapping_add(1);
            }
            Mode::IndDpXA => {
                let off = self.fetch8();
                let ptr = self.read16_dp(off.wrapping_add(self.x));
                let a = self.a;
                self.write(ptr, a);
            }
            Mode::IndDpYA => {
                let off = self.fetch8();
                let ptr = self.read16_dp(off).wrapping_add(self.y as u16);
                let a = self.a;
                self.write(ptr, a);
            }
            Mode::DpDp => {
                let src = self.fetch8();
                let dst = self.fetch8();
                let sa = self.dp_addr(src);
                let da = self.dp_addr(dst);
                let v = self.read(sa);
                self.write(da, v);
            }
            Mode::DpImm => {
                let imm = self.fetch8();
                let off = self.fetch8();
                let a = self.dp_addr(off);
                self.write(a, imm);
            }
            _ => {}
        }
    }

    fn exec_shift(&mut self, op: Op, mode: Mode) {
        let is_a = mode == Mode::Acc;
        let addr = match mode {
            Mode::Dp => {
                let off = self.fetch8();
                self.dp_addr(off)
            }
            Mode::DpX => {
                let off = self.fetch8();
                self.dp_addr(off.wrapping_add(self.x))
            }
            Mode::Abs => self.fetch16(),
            _ => 0,
        };
        let old = if is_a { self.a } else { self.read(addr) };
        let c = self.flag(PSW_C);
        let (new, new_c) = match op {
            Op::Asl => (old << 1, old & 0x80 != 0),
            Op::Lsr => (old >> 1, old & 0x01 != 0),
            Op::Rol => ((old << 1) | c as u8, old & 0x80 != 0),
            Op::Ror => ((old >> 1) | ((c as u8) << 7), old & 0x01 != 0),
            _ => (old, c),
        };
        if is_a {
            self.a = new;
        } else {
            self.write(addr, new);
        }
        self.set_nz8(new);
        self.set_flag(PSW_C, new_c);
    }

    fn exec_incdec(&mut self, op: Op, mode: Mode) {
        match mode {
            Mode::Acc => {
                self.a = if op == Op::Inc {
                    self.a.wrapping_add(1)
                } else {
                    self.a.wrapping_sub(1)
                };
                let a = self.a;
                self.set_nz8(a);
            }
            Mode::X => {
                self.x = if op == Op::Inc {
                    self.x.wrapping_add(1)
                } else {
                    self.x.wrapping_sub(1)
                };
                let x = self.x;
                self.set_nz8(x);
            }
            Mode::Y => {
                self.y = if op == Op::Inc {
                    self.y.wrapping_add(1)
                } else {
                    self.y.wrapping_sub(1)
                };
                let y = self.y;
                self.set_nz8(y);
            }
            Mode::Dp | Mode::DpX | Mode::Abs => {
                let addr = match mode {
                    Mode::Dp => {
                        let off = self.fetch8();
                        self.dp_addr(off)
                    }
                    Mode::DpX => {
                        let off = self.fetch8();
                        self.dp_addr(off.wrapping_add(self.x))
                    }
                    _ => self.fetch16(),
                };
                let old = self.read(addr);
                let new = if op == Op::Inc {
                    old.wrapping_add(1)
                } else {
                    old.wrapping_sub(1)
                };
                self.write(addr, new);
                self.set_nz8(new);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipl_upload_and_start() {
        let mut apu = Apu::new();
        // Les ports $AA/$BB ne sont publiés qu'après le boot IPL (~2427 cycles APU).
        assert_eq!(apu.out_port[0], 0x00);
        assert_eq!(apu.out_port[1], 0x00);
        apu.run_until(2426);
        apu.service_ipl();
        assert_eq!(apu.out_port[0], 0x00);
        apu.run_until(2427);
        apu.service_ipl();
        assert_eq!(apu.out_port[0], 0xAA);
        assert_eq!(apu.out_port[1], 0xBB);

        // Le CPU écrit l'adresse $0200, port1 non nul, puis $CC.
        apu.cpu_write_port(2, 0x00);
        apu.cpu_write_port(3, 0x02);
        apu.cpu_write_port(1, 0x01);
        apu.cpu_write_port(0, 0xCC);
        apu.service_ipl();
        apu.run_until(100);
        apu.service_ipl();
        assert_eq!(apu.out_port[0], 0xCC);

        // Transfert de 2 octets : NOP (00), NOP (00).
        for (i, byte) in [0x00u8, 0x00u8].iter().enumerate() {
            apu.run_until(apu.cycles + 30);
            apu.cpu_write_port(1, *byte);
            apu.cpu_write_port(0, i as u8);
            apu.service_ipl();
            assert_eq!(apu.out_port[0], i as u8);
        }
        // Fin : adresse $0210, port1 = 0, compteur +2 (2+1 = 3).
        apu.cpu_write_port(2, 0x10);
        apu.cpu_write_port(3, 0x02);
        apu.run_until(apu.cycles + 30);
        apu.cpu_write_port(1, 0x00);
        apu.cpu_write_port(0, 3);
        apu.service_ipl();
        apu.run_until(apu.cycles + 30);
        apu.service_ipl();
        assert_eq!(apu.out_port[0], 3);
        assert!(apu.is_running());
        // Le SPC a déjà exécuté quelques NOP depuis $0210 (NOP = 2 cycles).
        assert!(apu.pc >= 0x0210 && apu.pc <= 0x0220, "pc = {:04x}", apu.pc);
        assert_eq!(apu.aram[0x200], 0x00);
        assert_eq!(apu.aram[0x201], 0x00);
    }

    #[test]
    fn spc700_dp_operand_order_and_direct_page_wrap() {
        let mut apu = Apu::new();
        // 8F imm dp : MOV dp[$9C], #$17 ; FA src dst : MOV dp[$9C], dp[$35].
        apu.aram[0x0200] = 0x8F;
        apu.aram[0x0201] = 0x17;
        apu.aram[0x0202] = 0x9C;
        apu.aram[0x0203] = 0xFA;
        apu.aram[0x0204] = 0x35;
        apu.aram[0x0205] = 0x9C;
        apu.aram[0x35] = 0x42;
        apu.force_state_for_test(0x0200, 0, 0, 0, 0xEF, 0);
        apu.step_for_test();
        assert_eq!(apu.pc, 0x0203);
        assert_eq!(apu.aram[0x9C], 0x17);
        apu.step_for_test();
        assert_eq!(apu.pc, 0x0206);
        assert_eq!(apu.aram[0x9C], 0x42);

        // MOVW YA, dp[$FF] avec P=1 : mot à $01FF/$0100 (bouclage page directe).
        let mut apu = Apu::new();
        apu.aram[0x0200] = 0xBA; // MOVW YA, dp
        apu.aram[0x0201] = 0xFF;
        apu.aram[0x01FF] = 0x2E;
        apu.aram[0x0100] = 0x4D;
        apu.aram[0x0200 + 0x100] = 0xBA;
        apu.force_state_for_test(0x0200, 0, 0, 0, 0xEF, PSW_P);
        apu.step_for_test();
        assert_eq!(apu.a, 0x2E);
        assert_eq!(apu.y, 0x4D);
    }

    #[test]
    fn spc700_adc_dp_imm_and_subw_without_carry_in() {
        let mut apu = Apu::new();
        // 98 imm dp : ADC dp[$FE], #$4E (valeur initiale 0x01, C=0 -> 0x4F).
        apu.aram[0x0200] = 0x98;
        apu.aram[0x0201] = 0x4E;
        apu.aram[0x0202] = 0xFE;
        apu.aram[0xFE] = 0x01;
        apu.force_state_for_test(0x0200, 0, 0, 0, 0xEF, 0);
        apu.step_for_test();
        assert_eq!(apu.aram[0xFE], 0x4F);
        assert_eq!(apu.psw & PSW_C, 0);

        // 9A dp : SUBW YA, dp sans emprunt d'entrée (C=0) : 0x2FCF-0xCF90=0x603F.
        let mut apu = Apu::new();
        apu.aram[0x0200] = 0x9A;
        apu.aram[0x0201] = 0x63;
        apu.aram[0x163] = 0x90;
        apu.aram[0x164] = 0xCF;
        apu.force_state_for_test(0x0200, 0xCF, 0, 0x2F, 0xEF, PSW_P);
        apu.step_for_test();
        assert_eq!(apu.a, 0x3F);
        assert_eq!(apu.y, 0x60);
    }

    #[test]
    fn spc700_brk_and_div_overflow_quirks() {
        let mut apu = Apu::new();
        // BRK : pousse PC (0x5059), puis PSW d'origine (0x94), saute via $FFDE.
        apu.aram[0x5058] = 0x0F;
        apu.aram[0xFFDE] = 0x10;
        apu.aram[0xFFDF] = 0xF6;
        apu.force_state_for_test(0x5058, 0, 0, 0, 0x6B, 0x94);
        apu.step_for_test();
        assert_eq!(apu.pc, 0xF610);
        assert_eq!(apu.sp, 0x68);
        assert_eq!(apu.aram[0x016B], 0x50);
        assert_eq!(apu.aram[0x016A], 0x59);
        assert_eq!(apu.aram[0x0169], 0x94);
        assert_eq!(apu.psw, 0x90);

        // DIV YA=0xD1A6 (Y=0xD1, A=0xA6), X=0x52 : branche quotient > 511.
        let mut apu = Apu::new();
        apu.aram[0x0200] = 0x9E;
        apu.force_state_for_test(0x0200, 0xAA, 0x52, 0xD1, 0xEF, 0);
        apu.step_for_test();
        let ya = 0xD1AAu32;
        let x = 0x52u32;
        let diff = ya - (x << 9);
        assert_eq!(apu.a, (255 - diff / (256 - x)) as u8);
        assert_eq!(apu.y, (x + diff % (256 - x)) as u8);
    }

    #[test]
    fn run_simple_spc_program() {
        // Programme à $0200 : MOV A, #$42 (E8 42) ; MOV $F4, A (C4 F4) ; BRA -2 (2F FE)
        let mut apu = Apu::new();
        apu.aram[0x200] = 0xE8;
        apu.aram[0x201] = 0x42;
        apu.aram[0x202] = 0xC4;
        apu.aram[0x203] = 0xF4;
        apu.aram[0x204] = 0x2F;
        apu.aram[0x205] = 0xFE;
        apu.start_running(0x0200);
        apu.run_until(20);
        assert_eq!(apu.out_port[0], 0x42);
        assert_eq!(apu.a, 0x42);
    }
}

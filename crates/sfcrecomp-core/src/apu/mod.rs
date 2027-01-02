//! APU SNES : S-SMP (SPC700) + ARAM 64 Ko + ports CPU + timers + S-DSP
//! (génération audio 32 040 Hz, voir `dsp`).
//!
//! Le chargement du programme SPC par le protocole IPL est émulé par une
//! machine à états native (sans embarquer la ROM IPL propriétaire).

mod dsp;
mod table;

pub use dsp::Dsp;
use table::{Instr, TABLE};

use crate::state::{StateReader, StateWriter};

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

/// Compteur de timer SPC700 calqué sur SpcTimer de Mesen (deux étages :
/// stage1 bascule tous les `rate/2` cycles à vitesse interne 0, stage2
/// compte les fronts descendants de stage1 et incrémente la sortie quand il
/// atteint `target`, 0 valant 256).
#[derive(Debug, Clone, Copy)]
struct SpcTimer {
    rate: u8,
    enabled: bool,
    timers_enabled: bool,
    output: u8,
    stage0: u8,
    stage1: bool,
    prev_stage1: bool,
    stage2: u8,
    target: u8,
}

impl SpcTimer {
    fn new(rate: u8) -> Self {
        Self {
            rate,
            enabled: false,
            timers_enabled: true,
            // Matériel/Mesen à l'allumage : TnOUT = $F (le reset logiciel
            // SnesConsole::Reset les remet à 0, mais le power-on non).
            output: 0x0F,
            stage0: 0,
            stage1: false,
            prev_stage1: false,
            stage2: 0,
            target: 0,
        }
    }

    fn clock_timer(&mut self) {
        let current = if self.timers_enabled {
            self.stage1
        } else {
            false
        };
        let prev = self.prev_stage1;
        self.prev_stage1 = current;
        if !self.enabled || !prev || current {
            return;
        }
        let next = self.stage2.wrapping_add(1);
        self.stage2 = next;
        if next == self.target {
            self.stage2 = 0;
            self.output = self.output.wrapping_add(1);
        }
    }

    fn run(&mut self, step: u8) {
        let mut s0 = self.stage0 as u16 + step as u16;
        if s0 >= self.rate as u16 {
            s0 -= self.rate as u16;
            self.stage1 = !self.stage1;
            self.clock_timer();
        }
        self.stage0 = s0 as u8;
    }

    fn set_enabled(&mut self, enabled: bool) {
        if !self.enabled && enabled {
            self.stage2 = 0;
            self.output = 0;
        }
        self.enabled = enabled;
    }

    fn set_global_enabled(&mut self, enabled: bool) {
        self.timers_enabled = enabled;
        self.clock_timer();
    }

    fn get_output(&mut self) -> u8 {
        let v = self.output & 0x0F;
        self.output = 0;
        v
    }
}

fn write_spc_timer(w: &mut StateWriter, timer: &SpcTimer) {
    w.u8(timer.rate);
    w.bool(timer.enabled);
    w.bool(timer.timers_enabled);
    w.u8(timer.output);
    w.u8(timer.stage0);
    w.bool(timer.stage1);
    w.bool(timer.prev_stage1);
    w.u8(timer.stage2);
    w.u8(timer.target);
}

fn read_spc_timer(r: &mut StateReader) -> Result<SpcTimer, String> {
    Ok(SpcTimer {
        rate: r.u8()?,
        enabled: r.bool()?,
        timers_enabled: r.bool()?,
        output: r.u8()?,
        stage0: r.u8()?,
        stage1: r.bool()?,
        prev_stage1: r.bool()?,
        stage2: r.u8()?,
        target: r.u8()?,
    })
}

fn ipl_mon_to_u8(state: IplMonState) -> u8 {
    match state {
        IplMonState::BootAA => 0,
        IplMonState::BootBB => 1,
        IplMonState::WaitCmdCmp => 2,
        IplMonState::WaitCmdBne => 3,
        IplMonState::CmdBra => 4,
        IplMonState::CmdReadAddr => 5,
        IplMonState::CmdStoreAddr => 6,
        IplMonState::CmdReadRegs => 7,
        IplMonState::CmdEchoCmd => 8,
        IplMonState::CmdMovAY => 9,
        IplMonState::CmdMovXA => 10,
        IplMonState::CmdBneX => 11,
        IplMonState::CmdJmp => 12,
        IplMonState::TrWaitZero => 13,
        IplMonState::TrWaitZeroBne => 14,
        IplMonState::TrCmpY => 15,
        IplMonState::TrBneY => 16,
        IplMonState::TrEchoY => 17,
        IplMonState::TrReadData => 18,
        IplMonState::TrStore => 19,
        IplMonState::TrIncY => 20,
        IplMonState::TrBneWrap => 21,
        IplMonState::TrIncHigh => 22,
        IplMonState::TrBplAfterCmp => 23,
        IplMonState::TrCmpY2 => 24,
        IplMonState::TrBplAfterCmp2 => 25,
        IplMonState::ReadyAA => 26,
    }
}

fn ipl_mon_from_u8(v: u8) -> Result<IplMonState, String> {
    Ok(match v {
        0 => IplMonState::BootAA,
        1 => IplMonState::BootBB,
        2 => IplMonState::WaitCmdCmp,
        3 => IplMonState::WaitCmdBne,
        4 => IplMonState::CmdBra,
        5 => IplMonState::CmdReadAddr,
        6 => IplMonState::CmdStoreAddr,
        7 => IplMonState::CmdReadRegs,
        8 => IplMonState::CmdEchoCmd,
        9 => IplMonState::CmdMovAY,
        10 => IplMonState::CmdMovXA,
        11 => IplMonState::CmdBneX,
        12 => IplMonState::CmdJmp,
        13 => IplMonState::TrWaitZero,
        14 => IplMonState::TrWaitZeroBne,
        15 => IplMonState::TrCmpY,
        16 => IplMonState::TrBneY,
        17 => IplMonState::TrEchoY,
        18 => IplMonState::TrReadData,
        19 => IplMonState::TrStore,
        20 => IplMonState::TrIncY,
        21 => IplMonState::TrBneWrap,
        22 => IplMonState::TrIncHigh,
        23 => IplMonState::TrBplAfterCmp,
        24 => IplMonState::TrCmpY2,
        25 => IplMonState::TrBplAfterCmp2,
        26 => IplMonState::ReadyAA,
        other => return Err(format!("état invalide : IplMonState inconnu ({other})")),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IplState {
    Monitor,
    Running,
}

/// États du moniteur IPL logiciel (comportement du moniteur matériel,
/// sans embarquer les octets du ROM IPL). Chaque état correspond à une
/// instruction du protocole avec son coût en cycles SPC ; les écritures de
/// ports se produisent au cycle d'accès réel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IplMonState {
    BootAA,
    BootBB,
    WaitCmdCmp,
    WaitCmdBne,
    CmdBra,
    CmdReadAddr,
    CmdStoreAddr,
    CmdReadRegs,
    CmdEchoCmd,
    CmdMovAY,
    CmdMovXA,
    CmdBneX,
    CmdJmp,
    TrWaitZero,
    TrWaitZeroBne,
    TrCmpY,
    TrBneY,
    TrEchoY,
    TrReadData,
    TrStore,
    TrIncY,
    TrBneWrap,
    TrIncHigh,
    TrBplAfterCmp,
    TrCmpY2,
    TrBplAfterCmp2,
    /// Retour au moniteur par `$FFC9` : rejoue `$AA` sans initialisation.
    ReadyAA,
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
    flat_memory_for_test: bool,
    pub aux: [u8; 2],
    timers: [SpcTimer; 3],
    internal_speed: u8,
    external_speed: u8,
    write_enabled: bool,
    timers_globally_enabled: bool,
    timers_disabled: bool,

    // Registres SPC700.
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub psw: u8,
    halted: bool,
    pub cycles: u64,

    // Moniteur IPL (sans ROM IPL embarqué : machine à états temporelle).
    ipl_state: IplState,
    mon_state: IplMonState,
    mon_a: u8,
    mon_yreg: u8,
    mon_y: u8,
    mon_data: u8,
    mon_z: bool,
    mon_n: bool,
    cpu_port_writes_pending: Vec<(u64, usize, u8)>,
    // Écritures de ports $F4-$F7 accumulées pendant l'instruction SPC.
    out_writes_this_instr: Vec<(usize, u8)>,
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
            flat_memory_for_test: false,
            aux: [0; 2],
            timers: [SpcTimer::new(128), SpcTimer::new(128), SpcTimer::new(16)],
            internal_speed: 0,
            external_speed: 0,
            write_enabled: true,
            timers_globally_enabled: true,
            timers_disabled: false,
            pc: 0,
            a: 0,
            x: 0,
            y: 0,
            sp: 0xEF,
            psw: 0,
            halted: false,
            cycles: 0,
            ipl_state: IplState::Monitor,
            mon_state: IplMonState::BootAA,
            mon_a: 0,
            mon_yreg: 0,
            mon_y: 0,
            mon_data: 0,
            mon_z: false,
            mon_n: false,
            cpu_port_writes_pending: Vec::new(),
            out_writes_this_instr: Vec::new(),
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
        self.flat_memory_for_test = false;
        self.aux = [0; 2];
        self.timers = [SpcTimer::new(128), SpcTimer::new(128), SpcTimer::new(16)];
        self.internal_speed = 0;
        self.external_speed = 0;
        self.write_enabled = true;
        self.timers_globally_enabled = true;
        self.timers_disabled = false;
        self.pc = 0;
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.sp = 0xEF;
        self.psw = 0;
        self.halted = false;
        self.cycles = 0;
        self.ipl_state = IplState::Monitor;
        self.cpu_port_writes_pending.clear();
        self.out_writes_this_instr.clear();
        self.mon_state = IplMonState::BootAA;
        self.mon_a = 0;
        self.mon_yreg = 0;
        self.mon_y = 0;
        self.mon_data = 0;
        self.mon_z = false;
        self.mon_n = false;
    }

    /// Sérialise l'état complet de l'APU/SPC700 (M5-D) : ARAM, ports,
    /// registres, timers, moniteur IPL, files d'écritures de ports et S-DSP.
    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        w.bytes(&self.aram[..]);
        w.bytes(&self.in_port);
        w.bytes(&self.out_port);
        w.u8(self.control);
        w.u8(self.test);
        w.u8(self.dsp_addr);
        w.bool(self.dsp_readonly);
        self.dsp.write_state(w);
        w.bool(self.flat_memory_for_test);
        w.bytes(&self.aux);
        for timer in &self.timers {
            write_spc_timer(w, timer);
        }
        w.u8(self.internal_speed);
        w.u8(self.external_speed);
        w.bool(self.write_enabled);
        w.bool(self.timers_globally_enabled);
        w.bool(self.timers_disabled);
        w.u16(self.pc);
        w.u8(self.a);
        w.u8(self.x);
        w.u8(self.y);
        w.u8(self.sp);
        w.u8(self.psw);
        w.bool(self.halted);
        w.u64(self.cycles);
        w.u8(match self.ipl_state {
            IplState::Monitor => 0,
            IplState::Running => 1,
        });
        w.u8(ipl_mon_to_u8(self.mon_state));
        w.u8(self.mon_a);
        w.u8(self.mon_yreg);
        w.u8(self.mon_y);
        w.u8(self.mon_data);
        w.bool(self.mon_z);
        w.bool(self.mon_n);
        w.u32(self.cpu_port_writes_pending.len() as u32);
        for &(at, idx, val) in &self.cpu_port_writes_pending {
            w.u64(at);
            w.u8(idx as u8);
            w.u8(val);
        }
        w.u32(self.out_writes_this_instr.len() as u32);
        for &(idx, val) in &self.out_writes_this_instr {
            w.u8(idx as u8);
            w.u8(val);
        }
    }

    /// Relit un état APU/SPC700 depuis un save state.
    pub(crate) fn read_state(r: &mut StateReader) -> Result<Apu, String> {
        let mut apu = Apu::new();
        r.fill_u8(&mut apu.aram[..])?;
        r.fill_u8(&mut apu.in_port)?;
        r.fill_u8(&mut apu.out_port)?;
        apu.control = r.u8()?;
        apu.test = r.u8()?;
        apu.dsp_addr = r.u8()?;
        apu.dsp_readonly = r.bool()?;
        apu.dsp = Dsp::read_state(r)?;
        apu.flat_memory_for_test = r.bool()?;
        r.fill_u8(&mut apu.aux)?;
        for timer in &mut apu.timers {
            *timer = read_spc_timer(r)?;
        }
        apu.internal_speed = r.u8()?;
        apu.external_speed = r.u8()?;
        apu.write_enabled = r.bool()?;
        apu.timers_globally_enabled = r.bool()?;
        apu.timers_disabled = r.bool()?;
        apu.pc = r.u16()?;
        apu.a = r.u8()?;
        apu.x = r.u8()?;
        apu.y = r.u8()?;
        apu.sp = r.u8()?;
        apu.psw = r.u8()?;
        apu.halted = r.bool()?;
        apu.cycles = r.u64()?;
        apu.ipl_state = match r.u8()? {
            0 => IplState::Monitor,
            1 => IplState::Running,
            v => return Err(format!("état invalide : IplState inconnu ({v})")),
        };
        apu.mon_state = ipl_mon_from_u8(r.u8()?)?;
        apu.mon_a = r.u8()?;
        apu.mon_yreg = r.u8()?;
        apu.mon_y = r.u8()?;
        apu.mon_data = r.u8()?;
        apu.mon_z = r.bool()?;
        apu.mon_n = r.bool()?;
        let pending_len = r.u32()? as usize;
        if pending_len > r.remaining() / 10 {
            return Err(format!(
                "état tronqué : {pending_len} écritures de port CPU en attente"
            ));
        }
        apu.cpu_port_writes_pending = Vec::with_capacity(pending_len);
        for _ in 0..pending_len {
            let at = r.u64()?;
            let idx = r.u8()?;
            if idx >= 4 {
                return Err(format!("état invalide : port APU {idx}"));
            }
            let val = r.u8()?;
            apu.cpu_port_writes_pending
                .push((at, usize::from(idx), val));
        }
        let out_len = r.u32()? as usize;
        if out_len > r.remaining() / 2 {
            return Err(format!(
                "état tronqué : {out_len} écritures de port SPC en attente"
            ));
        }
        apu.out_writes_this_instr = Vec::with_capacity(out_len);
        for _ in 0..out_len {
            let idx = r.u8()?;
            if idx >= 4 {
                return Err(format!("état invalide : port APU {idx}"));
            }
            let val = r.u8()?;
            apu.out_writes_this_instr.push((usize::from(idx), val));
        }
        Ok(apu)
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
    }

    /// Écriture CPU d'un port SPC avec la latence de visibilité de Mesen :
    /// `visible_from_cycle` est le premier cycle SPC (fin d'instruction) dont
    /// les lectures voient la nouvelle valeur.
    pub fn cpu_write_port_timed(&mut self, idx: usize, val: u8, visible_from_cycle: u64) {
        self.cpu_port_writes_pending
            .push((visible_from_cycle, idx & 3, val));
    }

    fn apply_cpu_port_writes(&mut self, up_to_cycle: u64) {
        let mut i = 0;
        while i < self.cpu_port_writes_pending.len() {
            let (at, idx, val) = self.cpu_port_writes_pending[i];
            if at > up_to_cycle {
                break;
            }
            self.in_port[idx] = val;
            i += 1;
        }
        if i > 0 {
            self.cpu_port_writes_pending.drain(0..i);
        }
    }

    pub(crate) fn start_running(&mut self, addr: u16) {
        self.ipl_state = IplState::Running;
        self.pc = addr;
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.sp = 0xEF;
        self.psw = 0x02;
        self.halted = false;
    }

    // ---------------------------------------------------- exécution SPC

    /// Exécute le SPC700 ou le moniteur IPL jusqu'à ce que `cycles` (horloge
    /// SPC 1 025 280 Hz, alignée sur MesenCE) atteigne `target`.
    ///
    /// Renvoie la plus petite cible qui fera avancer l'APU : d'ici là, et tant
    /// que le CPU n'écrit pas dans ses ports, un nouvel appel est sans effet.
    pub fn run_until(&mut self, target: u64) -> u64 {
        let mut guard = 0u32;
        while guard < 100_000 {
            if self.ipl_state != IplState::Running {
                self.run_monitor_until(target);
                if self.ipl_state != IplState::Running {
                    return target + 1;
                }
            }
            if self.halted {
                break;
            }
            if self.enter_monitor() {
                continue;
            }
            let opcode = self.read_opcode_peek();
            let instr = TABLE[opcode as usize];
            let base = instr.cycles as u64;
            if self.cycles + base > target {
                return self.cycles + base;
            }
            self.step_instruction_prefetched(opcode, instr, base);
            guard += 1;
        }
        if self.halted && self.cycles < target {
            let delta = target - self.cycles;
            self.cycles = target;
            self.tick_timers(delta as u32);
            self.advance_dsp(delta as u32);
        }
        target + 1
    }

    /// Un programme SPC peut revenir au moniteur pour recharger du code : il
    /// saute dans la zone IPL tant qu'elle est visible (`$F1` bit 7). Seuls
    /// les points d'entrée documentés sont reconnus.
    fn enter_monitor(&mut self) -> bool {
        if self.pc < 0xFFC0 || self.control & 0x80 == 0 || self.flat_memory_for_test {
            return false;
        }
        self.mon_state = match self.pc {
            0xFFC0 => IplMonState::BootAA,
            0xFFC9 => IplMonState::ReadyAA,
            0xFFCF => IplMonState::WaitCmdCmp,
            0xFFEF => IplMonState::CmdReadAddr,
            _ => return false,
        };
        self.ipl_state = IplState::Monitor;
        true
    }

    fn run_monitor_until(&mut self, target: u64) {
        let mut guard = 0u32;
        while self.ipl_state != IplState::Running && guard < 100_000 {
            let base: u64 = self.mon_base_cycles();
            if self.cycles + base > target {
                break;
            }
            let start = self.cycles;
            let at = start + base;
            self.apply_cpu_port_writes(at);
            self.tick_timers(base as u32);
            self.advance_dsp(base as u32);
            let extra = self.monitor_step();
            if extra > 0 {
                self.tick_timers(extra as u32);
                self.advance_dsp(extra as u32);
            }
            self.cycles = start + base + extra as u64;
            guard += 1;
        }
    }

    fn mon_base_cycles(&self) -> u64 {
        match self.mon_state {
            IplMonState::BootAA => 2401,
            IplMonState::BootBB | IplMonState::ReadyAA => 5,
            IplMonState::WaitCmdCmp => 4,
            IplMonState::WaitCmdBne => 2,
            IplMonState::CmdBra => 4,
            IplMonState::CmdReadAddr => 5,
            IplMonState::CmdStoreAddr => 5,
            IplMonState::CmdReadRegs => 5,
            IplMonState::CmdEchoCmd => 4,
            IplMonState::CmdMovAY => 2,
            IplMonState::CmdMovXA => 2,
            IplMonState::CmdBneX => 2,
            IplMonState::CmdJmp => 6,
            IplMonState::TrWaitZero => 3,
            IplMonState::TrWaitZeroBne => 2,
            IplMonState::TrCmpY => 3,
            IplMonState::TrBneY => 2,
            IplMonState::TrEchoY => 4,
            IplMonState::TrReadData => 3,
            IplMonState::TrStore => 7,
            IplMonState::TrIncY => 2,
            IplMonState::TrBneWrap => 2,
            IplMonState::TrIncHigh => 4,
            IplMonState::TrBplAfterCmp => 2,
            IplMonState::TrCmpY2 => 3,
            IplMonState::TrBplAfterCmp2 => 2,
        }
    }

    fn monitor_step(&mut self) -> u8 {
        let mut extra = 0u8;
        match self.mon_state {
            IplMonState::BootAA => {
                // Initialisation : pile en $01EF, page zéro $01-$EF effacée.
                self.sp = 0xEF;
                self.aram[0x01..=0xEF].fill(0);
                self.out_port[0] = 0xAA;
                self.mon_state = IplMonState::BootBB;
            }
            IplMonState::ReadyAA => {
                self.out_port[0] = 0xAA;
                self.mon_state = IplMonState::BootBB;
            }
            IplMonState::BootBB => {
                self.out_port[1] = 0xBB;
                self.mon_state = IplMonState::WaitCmdCmp;
            }
            IplMonState::WaitCmdCmp => {
                let v = self.in_port[0];
                self.mon_z = v == 0xCC;
                self.mon_n = ((0xCC_u8.wrapping_sub(v)) & 0x80) != 0;
                self.mon_state = IplMonState::WaitCmdBne;
                extra = 1; // Idle de fin de CMP dp,#imm (lecture au 4e cycle)
            }
            IplMonState::WaitCmdBne => {
                if !self.mon_z {
                    extra = 2;
                    self.mon_state = IplMonState::WaitCmdCmp;
                } else {
                    self.mon_state = IplMonState::CmdBra;
                }
            }
            IplMonState::CmdBra => {
                self.mon_state = IplMonState::CmdReadAddr;
            }
            IplMonState::CmdReadAddr => {
                let lo = self.in_port[2];
                let hi = self.in_port[3];
                self.aram[0] = lo;
                self.aram[1] = hi;
                self.mon_state = IplMonState::CmdStoreAddr;
            }
            IplMonState::CmdStoreAddr => {
                self.mon_state = IplMonState::CmdReadRegs;
            }
            IplMonState::CmdReadRegs => {
                self.mon_a = self.in_port[0];
                self.mon_yreg = self.in_port[1];
                self.mon_state = IplMonState::CmdEchoCmd;
            }
            IplMonState::CmdEchoCmd => {
                self.out_port[0] = self.mon_a;
                self.mon_state = IplMonState::CmdMovAY;
            }
            IplMonState::CmdMovAY => {
                self.mon_a = self.mon_yreg;
                self.mon_z = self.mon_a == 0;
                self.mon_n = (self.mon_a & 0x80) != 0;
                self.mon_state = IplMonState::CmdMovXA;
            }
            IplMonState::CmdMovXA => {
                self.mon_z = self.mon_a == 0;
                self.mon_n = (self.mon_a & 0x80) != 0;
                self.mon_state = IplMonState::CmdBneX;
            }
            IplMonState::CmdBneX => {
                if !self.mon_z {
                    extra = 2;
                    self.mon_state = IplMonState::TrWaitZero;
                } else {
                    self.mon_state = IplMonState::CmdJmp;
                }
            }
            IplMonState::CmdJmp => {
                let addr = u16::from_le_bytes([self.aram[0], self.aram[1]]);
                let sp = self.sp;
                self.start_running(addr);
                self.sp = sp;
            }
            IplMonState::TrWaitZero => {
                let v = self.in_port[0];
                self.mon_y = v;
                self.mon_z = v == 0;
                self.mon_n = (v & 0x80) != 0;
                self.mon_state = IplMonState::TrWaitZeroBne;
            }
            IplMonState::TrWaitZeroBne => {
                if !self.mon_z {
                    extra = 2;
                    self.mon_state = IplMonState::TrWaitZero;
                } else {
                    self.mon_state = IplMonState::TrCmpY;
                }
            }
            IplMonState::TrCmpY => {
                let v = self.in_port[0];
                let d = self.mon_y.wrapping_sub(v);
                self.mon_z = d == 0;
                self.mon_n = (d & 0x80) != 0;
                self.mon_state = IplMonState::TrBneY;
            }
            IplMonState::TrBneY => {
                if !self.mon_z {
                    extra = 2;
                    self.mon_state = IplMonState::TrBplAfterCmp;
                } else {
                    self.mon_state = IplMonState::TrReadData;
                }
            }
            IplMonState::TrReadData => {
                self.mon_data = self.in_port[1];
                self.mon_z = self.mon_data == 0;
                self.mon_n = (self.mon_data & 0x80) != 0;
                self.mon_state = IplMonState::TrEchoY;
            }
            IplMonState::TrEchoY => {
                self.out_port[0] = self.mon_y;
                self.mon_state = IplMonState::TrStore;
            }
            IplMonState::TrStore => {
                let ptr = u16::from_le_bytes([self.aram[0], self.aram[1]])
                    .wrapping_add(self.mon_y as u16);
                let data = self.mon_data;
                self.write(ptr, data);
                self.mon_state = IplMonState::TrIncY;
            }
            IplMonState::TrIncY => {
                self.mon_y = self.mon_y.wrapping_add(1);
                self.mon_z = self.mon_y == 0;
                self.mon_n = (self.mon_y & 0x80) != 0;
                self.mon_state = IplMonState::TrBneWrap;
            }
            IplMonState::TrBneWrap => {
                if !self.mon_z {
                    extra = 2;
                    self.mon_state = IplMonState::TrCmpY;
                } else {
                    self.mon_state = IplMonState::TrIncHigh;
                }
            }
            IplMonState::TrIncHigh => {
                let hi = self.aram[1].wrapping_add(1);
                self.aram[1] = hi;
                self.mon_z = hi == 0;
                self.mon_n = (hi & 0x80) != 0;
                self.mon_state = IplMonState::TrBplAfterCmp;
            }
            IplMonState::TrBplAfterCmp => {
                if !self.mon_n {
                    extra = 2;
                    self.mon_state = IplMonState::TrCmpY;
                } else {
                    self.mon_state = IplMonState::TrCmpY2;
                }
            }
            IplMonState::TrCmpY2 => {
                let v = self.in_port[0];
                let d = self.mon_y.wrapping_sub(v);
                self.mon_z = d == 0;
                self.mon_n = (d & 0x80) != 0;
                self.mon_state = IplMonState::TrBplAfterCmp2;
            }
            IplMonState::TrBplAfterCmp2 => {
                if !self.mon_n {
                    extra = 2;
                    self.mon_state = IplMonState::TrCmpY;
                } else {
                    self.mon_state = IplMonState::CmdReadAddr;
                }
            }
        }
        extra
    }

    fn read_opcode_peek(&self) -> u8 {
        // Le code du programme SPC réside en ARAM.
        self.aram[self.pc as usize]
    }

    /// Cycle (relatif au début de l'instruction) de l'accès mémoire de
    /// données pour les instructions qui ont des cycles résiduels après cet
    /// accès (CBNE, BBS/BBC, DBNZ dp) : les ports CPU et timers doivent être
    /// lus à ce cycle, pas à la fin de l'instruction (modèle Mesen).
    fn access_prefix_cycles(op: Op, mode: Mode, base: u64) -> u64 {
        let prefix = match (op, mode) {
            (Op::Bbs | Op::Bbc, _) => 3,
            (Op::Cbne, Mode::DpXRel) => 4,
            (Op::Cbne, _) => 3,
            (Op::Dbnz, Mode::DpRel) => 3,
            _ => base,
        };
        prefix.min(base)
    }

    /// Avance le S-DSP d'une micro-étape par cycle SPC700 (32 étapes par
    /// échantillon, soit 32 040 Hz avec l'horloge SPC de MesenCE).
    fn advance_dsp(&mut self, cycles: u32) {
        for _ in 0..cycles {
            let aram = &mut *self.aram;
            self.dsp.exec(aram);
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
        let base = instr.cycles as u64;
        let start = self.cycles;
        let mut extra = 0u8;
        let prefix = Self::access_prefix_cycles(instr.op, instr.mode, base);
        self.apply_cpu_port_writes(start + prefix);
        self.tick_timers(prefix as u32);
        self.advance_dsp(prefix as u32);
        self.out_writes_this_instr.clear();
        self.execute(opcode, instr, &mut extra);
        let total = base + extra as u64;
        let remaining = total - prefix;
        if remaining != 0 {
            self.tick_timers(remaining as u32);
            self.advance_dsp(remaining as u32);
        }
        let writes = core::mem::take(&mut self.out_writes_this_instr);
        for (port, val) in writes {
            self.out_port[port] = val;
        }
        self.cycles = start.wrapping_add(total);
    }

    fn step_instruction_prefetched(&mut self, opcode: u8, instr: Instr, base: u64) {
        let start = self.cycles;
        self.pc = self.pc.wrapping_add(1);
        let mut extra = 0u8;
        let prefix = Self::access_prefix_cycles(instr.op, instr.mode, base);
        self.apply_cpu_port_writes(start + prefix);
        self.tick_timers(prefix as u32);
        self.advance_dsp(prefix as u32);
        self.out_writes_this_instr.clear();
        self.execute(opcode, instr, &mut extra);
        let total = base + extra as u64;
        let writes = core::mem::take(&mut self.out_writes_this_instr);
        for (port, val) in writes {
            self.out_port[port] = val;
        }
        let remaining = total - prefix;
        if remaining != 0 {
            self.tick_timers(remaining as u32);
            self.advance_dsp(remaining as u32);
        }
        self.cycles = start + total;
    }

    fn tick_timers(&mut self, cycles: u32) {
        // Chaque cycle SPC700 appelle SpcTimer::Run(2) à vitesse interne 0,
        // y compris quand le timer est désactivé (les étages continuent).
        for _ in 0..cycles {
            for t in &mut self.timers {
                t.run(2);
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
                // ROM IPL non fournie : seul le vecteur de reset est exposé
                // ($FFC0), car des programmes sautent par `JMP [$FFFE+X]`.
                return match addr {
                    0xFFFE => 0xC0,
                    0xFFFF => 0xFF,
                    _ => 0x00,
                };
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
                self.timers[i].get_output()
            }
            _ => 0,
        }
    }

    fn write_io(&mut self, reg: u8, val: u8) {
        match reg {
            0xF0 => {
                self.test = val;
                if self.psw & PSW_P == 0 {
                    self.internal_speed = (val >> 6) & 0x03;
                    self.external_speed = (val >> 4) & 0x03;
                    self.timers_globally_enabled = val & 0x08 != 0;
                    self.timers_disabled = val & 0x01 != 0;
                    self.write_enabled = val & 0x02 != 0;
                    let active = self.timers_globally_enabled && !self.timers_disabled;
                    for t in &mut self.timers {
                        t.set_global_enabled(active);
                    }
                }
            }
            0xF1 => {
                if val & 0x10 != 0 {
                    self.in_port[0] = 0;
                    self.in_port[1] = 0;
                    self.cpu_port_writes_pending.retain(|&(_, idx, _)| idx >= 2);
                }
                if val & 0x20 != 0 {
                    self.in_port[2] = 0;
                    self.in_port[3] = 0;
                    self.cpu_port_writes_pending.retain(|&(_, idx, _)| idx < 2);
                }
                for (i, t) in self.timers.iter_mut().enumerate() {
                    t.set_enabled(val & (1 << i) != 0);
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
            0xF4..=0xF7 => {
                self.out_writes_this_instr
                    .push(((reg - 0xF4) as usize, val));
            }
            0xF8 | 0xF9 => self.aux[(reg - 0xF8) as usize] = val,
            0xFA..=0xFC => self.timers[(reg - 0xFA) as usize].target = val,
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
    fn ipl_monitor_boot_upload_and_start() {
        let mut apu = Apu::new();
        assert_eq!(apu.out_port[0], 0x00);
        assert_eq!(apu.out_port[1], 0x00);
        apu.run_until(2400);
        assert_eq!(apu.out_port[0], 0x00);
        apu.run_until(2401);
        assert_eq!(apu.out_port[0], 0xAA);
        apu.run_until(2406);
        assert_eq!(apu.out_port[1], 0xBB);

        // Commande de transfert : adresse $0200, port1 = 1, port0 = $CC.
        for (idx, val) in [(2usize, 0x00u8), (3, 0x02), (1, 0x01), (0, 0xCC)] {
            apu.cpu_write_port_timed(idx, val, 2500);
        }
        apu.run_until(2535);
        assert_eq!(apu.out_port[0], 0xCC);
        assert!(!apu.is_running());

        // Premier octet (compteur 0) : écho 0 et stockage à $0200.
        apu.cpu_write_port_timed(1, 0x42, 2600);
        apu.cpu_write_port_timed(0, 0x00, 2600);
        apu.run_until(2700);
        assert_eq!(apu.out_port[0], 0x00);
        assert_eq!(apu.aram[0x200], 0x42);

        // Second octet (compteur 1) : écho 1 et stockage à $0201.
        apu.cpu_write_port_timed(1, 0x99, 2800);
        apu.cpu_write_port_timed(0, 0x01, 2800);
        apu.run_until(2900);
        assert_eq!(apu.out_port[0], 0x01);
        assert_eq!(apu.aram[0x201], 0x99);

        // Fin de transfert : port0 $82 (> Y, N=1) déclenche le retour au
        // moniteur de commande, puis port1 = 0 fait sauter à $0210.
        for (idx, val) in [(2usize, 0x10u8), (3, 0x02), (1, 0x00), (0, 0x82)] {
            apu.cpu_write_port_timed(idx, val, 3000);
        }
        apu.run_until(3055);
        assert_eq!(apu.out_port[0], 0x82);
        assert!(apu.is_running());
        assert!(apu.pc >= 0x0210 && apu.pc <= 0x0220, "pc = {:04x}", apu.pc);
        assert_eq!(apu.aram[0x200], 0x42);
        assert_eq!(apu.aram[0x201], 0x99);
    }

    #[test]
    fn program_can_return_to_ipl_monitor() {
        // Les deux retours rencontrés : `JMP !$FFC0` et `MOV X,#0` puis
        // `JMP [!$FFFE+X]` (vecteur de reset de l'IPL).
        for code in [&[0x5F, 0xC0, 0xFF][..], &[0xCD, 0x00, 0x1F, 0xFE, 0xFF]] {
            let mut apu = Apu::new();
            apu.start_running(0x0200);
            apu.aram[0x0200..0x0200 + code.len()].copy_from_slice(code);
            apu.aram[0x10] = 0x55;
            apu.sp = 0x80;
            apu.run_until(2_500);
            assert!(!apu.is_running());
            assert_eq!(apu.out_port[..2], [0xAA, 0xBB]);
            assert_eq!((apu.aram[0x10], apu.sp), (0, 0xEF));
        }

        // IPL masquée ($F1 bit 7 = 0) : $FFC0 est de la RAM ordinaire.
        let mut apu = Apu::new();
        apu.start_running(0xFFC0);
        apu.control = 0;
        apu.aram[0xFFC0..0xFFC2].copy_from_slice(&[0x2F, 0xFE]); // BRA $
        apu.run_until(5_000);
        assert!(apu.is_running());
        assert_eq!(apu.pc, 0xFFC0);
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

    #[test]
    fn spc_timer_power_on_value_and_clear_on_read() {
        // E4 FD : MOV A,$FD ; C4 F4 : MOV $F4,A ; E4 FD ; C4 F5 ; 2F FE
        let mut apu = Apu::new();
        let code = [0xE4, 0xFD, 0xC4, 0xF4, 0xE4, 0xFD, 0xC4, 0xF5, 0x2F, 0xFE];
        apu.aram[0x200..0x200 + code.len()].copy_from_slice(&code);
        apu.start_running(0x0200);
        apu.run_until(40);
        // À l'allumage T0OUT vaut $0F ; la lecture le remet à zéro.
        assert_eq!(apu.out_port[0], 0x0F);
        assert_eq!(apu.out_port[1], 0x00);
    }

    #[test]
    fn spc_timer0_target_generates_output() {
        // F0=$0A (timers actifs, écriture active) ; FA=$10 (cible 16) ;
        // F1=$01 (timer 0 actif) ; boucle d'attente sur $FD ; port F4 = valeur.
        let mut apu = Apu::new();
        let code = [
            0x8F, 0x0A, 0xF0, // MOV $F0,#$0A
            0x8F, 0x10, 0xFA, // MOV $FA,#$10
            0x8F, 0x01, 0xF1, // MOV $F1,#$01
            0xE4, 0xFD, // MOV A,$FD
            0xF0, 0xFC, // BEQ -4
            0xC4, 0xF4, // MOV $F4,A
            0x2F, 0xFE, // BRA -2
        ];
        apu.aram[0x200..0x200 + code.len()].copy_from_slice(&code);
        apu.start_running(0x0200);
        apu.run_until(5_000);
        assert_eq!(apu.out_port[0], 1);
    }
}

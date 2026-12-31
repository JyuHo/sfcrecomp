//! CPU 65816 : état, bus abstrait, trace de cycles et interpréteur de référence.
//!
//! L'interpréteur est validé instruction par instruction contre la suite
//! SingleStepTests/65816 (voir `tests/single_step_65816.rs`). Il sert aussi
//! d'oracle interne et de chemin de repli pour la recompilation (M4).
//!
//! Le bus est abstrait par le trait [`CpuBus`] : en test, une RAM plate de
//! 16 Mo ; dans la SNES, le bus matériel de `crate::bus`.

mod exec;

pub use exec::{AddrMode, Op, decode};

use core::fmt;

use crate::state::{StateReader, StateWriter, halt_from_u8, halt_to_u8};

/// Carry.
pub const FLAG_C: u8 = 0x01;
/// Zero.
pub const FLAG_Z: u8 = 0x02;
/// Interrupt disable.
pub const FLAG_I: u8 = 0x04;
/// Decimal mode.
pub const FLAG_D: u8 = 0x08;
/// Index registers 8-bit (X = 1).
pub const FLAG_X: u8 = 0x10;
/// Accumulator/memory 8-bit (M = 1).
pub const FLAG_M: u8 = 0x20;
/// Overflow.
pub const FLAG_V: u8 = 0x40;
/// Negative.
pub const FLAG_N: u8 = 0x80;

/// Bits de sortie d'un cycle bus (ordre d'affichage `dpvremxl`).
pub mod cycle_flags {
    pub const VDA: u8 = 0x01; // 'd'
    pub const VPA: u8 = 0x02; // 'p'
    pub const VPB: u8 = 0x04; // 'v'
    pub const RWB: u8 = 0x08; // 'r' (1 = lecture, 0 = écriture)
    pub const E: u8 = 0x10; // 'e'
    pub const M: u8 = 0x20; // 'm'
    pub const X: u8 = 0x40; // 'x'
    pub const L: u8 = 0x80; // 'l' (MLB)
}

/// Un cycle d'horloge observé sur le bus du CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cycle {
    /// Adresse bus (24 bits), ou `None` pour un cycle suspendu (WAI/STP).
    pub addr: Option<u32>,
    /// Donnée lue/écrite, ou `None` pour un cycle interne.
    pub value: Option<u8>,
    /// Bits de sortie (voir [`cycle_flags`]).
    pub flags: u8,
}

impl Cycle {
    /// Formate les bits de sortie au format des tests SingleStepTests
    /// (`dpvremxl`).
    pub fn flags_string(&self) -> String {
        format_cycle_flags(self.flags)
    }

    /// Analyse une chaîne de bits de sortie (`"dp-remx-"`).
    pub fn parse_flags(s: &str) -> Option<u8> {
        parse_cycle_flags(s)
    }
}

/// Formate les bits de sortie d'un cycle dans l'ordre `dpvremxl`.
pub fn format_cycle_flags(flags: u8) -> String {
    let mut out = String::with_capacity(8);
    out.push(if flags & cycle_flags::VDA != 0 {
        'd'
    } else {
        '-'
    });
    out.push(if flags & cycle_flags::VPA != 0 {
        'p'
    } else {
        '-'
    });
    out.push(if flags & cycle_flags::VPB != 0 {
        'v'
    } else {
        '-'
    });
    out.push(if flags & cycle_flags::RWB != 0 {
        'r'
    } else {
        'w'
    });
    out.push(if flags & cycle_flags::E != 0 {
        'e'
    } else {
        '-'
    });
    out.push(if flags & cycle_flags::M != 0 {
        'm'
    } else {
        '-'
    });
    out.push(if flags & cycle_flags::X != 0 {
        'x'
    } else {
        '-'
    });
    out.push(if flags & cycle_flags::L != 0 {
        'l'
    } else {
        '-'
    });
    out
}

/// Analyse une chaîne de bits de sortie (`"dp-remx-"`).
pub fn parse_cycle_flags(s: &str) -> Option<u8> {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() != 8 {
        return None;
    }
    let mut flags = 0u8;
    let table: [(char, u8); 8] = [
        ('d', cycle_flags::VDA),
        ('p', cycle_flags::VPA),
        ('v', cycle_flags::VPB),
        ('r', cycle_flags::RWB),
        ('e', cycle_flags::E),
        ('m', cycle_flags::M),
        ('x', cycle_flags::X),
        ('l', cycle_flags::L),
    ];
    for (idx, (ch, bit)) in table.iter().enumerate() {
        let actual = chars[idx];
        if actual == *ch {
            flags |= *bit;
        } else if actual == '-' || (idx == 3 && actual == 'w') {
            // '-' (ou 'w' à la place de 'r') : bit à zéro
        } else {
            return None;
        }
    }
    Some(flags)
}

impl fmt::Display for Cycle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.addr {
            Some(a) => write!(f, "{a:06x}")?,
            None => write!(f, "------")?,
        }
        match self.value {
            Some(v) => write!(f, " {v:02x} ")?,
            None => write!(f, " -- ")?,
        }
        write!(f, "{}", self.flags_string())
    }
}

/// État architectural du 65816 (partagé avec le futur C généré, `#[repr(C)]`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuState {
    pub pc: u16,
    pub s: u16,
    pub p: u8,
    pub a: u16,
    pub x: u16,
    pub y: u16,
    pub dbr: u8,
    pub d: u16,
    pub pbr: u8,
    /// 1 = mode émulation, 0 = mode natif.
    pub e: u8,
}

impl Default for CpuState {
    fn default() -> Self {
        // État après reset (M/X = 1, I = 1, E = 1).
        Self {
            pc: 0,
            s: 0x01FF,
            p: FLAG_M | FLAG_X | FLAG_I,
            a: 0,
            x: 0,
            y: 0,
            dbr: 0,
            d: 0,
            pbr: 0,
            e: 1,
        }
    }
}

impl CpuState {
    pub fn m16(&self) -> bool {
        self.p & FLAG_M == 0
    }

    pub fn x16(&self) -> bool {
        self.p & FLAG_X == 0
    }

    pub fn emulation(&self) -> bool {
        self.e & 1 != 0
    }
}

/// Bus vu par le CPU : lectures/écritures 24 bits sans effet de bord de cycle
/// interne (les cycles internes ne touchent pas le bus).
pub trait CpuBus {
    fn cpu_read(&mut self, addr: u32) -> u8;
    fn cpu_write(&mut self, addr: u32, value: u8);
    /// Appelé une fois par cycle 65816, après l'accès bus éventuel du cycle.
    fn cpu_cycle(&mut self, _cycles: u32) {}
    /// Cycle interne « IdleOrRead » de Mesen (modes Imp/Acc) : si un NMI/IRQ
    /// est sur le point d'être pris, le cycle interne devient une lecture
    /// factice au PC courant (coût mémoire de la page de code) ; retourne la
    /// valeur lue, ou `None` pour un cycle interne ordinaire (6 clocks).
    fn cpu_idle_or_read(&mut self, _addr: u32) -> Option<u8> {
        None
    }
    /// Synchronise l'état du masque IRQ (flag I) vu par le matériel.
    fn cpu_set_i_flag(&mut self, _masked: bool) {}
    /// Lecture sans effet de bord ni avance d'horloge (vecteur de reset).
    fn cpu_peek(&mut self, addr: u32) -> u8 {
        self.cpu_read(addr)
    }
}

/// État de veille du CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HaltState {
    #[default]
    Running,
    /// `WAI` : attend une interruption.
    WaitingInterrupt,
    /// `STP` : arrêt définitif jusqu'au reset.
    Stopped,
}

/// CPU 65816 avec trace optionnelle des cycles.
pub struct Cpu {
    pub state: CpuState,
    pub halt: HaltState,
    /// Cycles exécutés depuis la création (ou le dernier reset).
    pub cycles: u64,
    /// Trace des cycles du dernier `step` si activée.
    pub trace: Option<Vec<Cycle>>,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            state: CpuState::default(),
            halt: HaltState::Running,
            cycles: 0,
            trace: None,
        }
    }

    /// Crée un CPU avec un état donné et la trace activée (tests unitaires).
    pub fn with_trace(state: CpuState) -> Self {
        Self {
            state,
            halt: HaltState::Running,
            cycles: 0,
            trace: Some(Vec::new()),
        }
    }

    pub fn enable_trace(&mut self) {
        self.trace = Some(Vec::new());
    }

    pub fn disable_trace(&mut self) {
        self.trace = None;
    }

    /// Exécute une instruction et retourne le nombre de cycles consommés.
    pub fn step<B: CpuBus>(&mut self, bus: &mut B) -> u32 {
        if self.halt != HaltState::Running {
            return 0;
        }
        let mut trace = self.trace.take();
        let (state, halt, cycles) = exec::execute(self.state, bus, trace.as_mut());
        self.state = state;
        self.halt = halt;
        self.cycles = self.cycles.wrapping_add(cycles as u64);
        self.trace = trace;
        cycles
    }

    /// Réinitialise le CPU : vecteur reset en `$00FFFC`, mode émulation,
    /// `S = $01FF`, `P = $34`, `D = $00`, `DBR = $00`, `PBR = $00`, `A/X/Y = 0`.
    pub fn reset<B: CpuBus>(&mut self, bus: &mut B) {
        let lo = bus.cpu_peek(0x00FFFC) as u16;
        let hi = bus.cpu_peek(0x00FFFD) as u16;
        self.state = CpuState {
            pc: lo | (hi << 8),
            s: 0x01FF,
            p: FLAG_M | FLAG_X | FLAG_I,
            a: 0,
            x: 0,
            y: 0,
            dbr: 0,
            d: 0,
            pbr: 0,
            e: 1,
        };
        self.halt = HaltState::Running;
        self.cycles = 0;
    }

    /// Sérialise l'état CPU pour un save state (M5-D) : registres complets,
    /// état de veille et compteur de cycles. La trace (debug) n'est pas
    /// sérialisée.
    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        w.u16(self.state.pc);
        w.u16(self.state.s);
        w.u8(self.state.p);
        w.u16(self.state.a);
        w.u16(self.state.x);
        w.u16(self.state.y);
        w.u8(self.state.dbr);
        w.u16(self.state.d);
        w.u8(self.state.pbr);
        w.u8(self.state.e);
        w.u8(halt_to_u8(self.halt));
        w.u64(self.cycles);
    }

    /// Relit un état CPU depuis un save state (trace désactivée).
    pub(crate) fn read_state(r: &mut StateReader) -> Result<Cpu, String> {
        let pc = r.u16()?;
        let s = r.u16()?;
        let p = r.u8()?;
        let a = r.u16()?;
        let x = r.u16()?;
        let y = r.u16()?;
        let dbr = r.u8()?;
        let d = r.u16()?;
        let pbr = r.u8()?;
        let e = r.u8()?;
        if e > 1 {
            return Err(format!("état invalide : drapeau E hors domaine ({e})"));
        }
        let halt = halt_from_u8(r.u8()?)?;
        let cycles = r.u64()?;
        Ok(Cpu {
            state: CpuState {
                pc,
                s,
                p,
                a,
                x,
                y,
                dbr,
                d,
                pbr,
                e,
            },
            halt,
            cycles,
            trace: None,
        })
    }

    /// Déclenche une interruption matérielle (NMI ou IRQ) : empile l'état,
    /// saute au vecteur, met I à 1 et efface D. Retourne les cycles consommés.
    ///
    /// `vector_native` / `vector_emulation` sont les adresses des vecteurs
    /// (ex. NMI : `$FFEA` / `$FFFA` ; IRQ : `$FFEE` / `$FFFE`).
    pub fn interrupt<B: CpuBus>(
        &mut self,
        bus: &mut B,
        vector_native: u16,
        vector_emulation: u16,
    ) -> u32 {
        let mut trace = self.trace.take();
        let (state, cycles) = exec::interrupt(
            self.state,
            bus,
            trace.as_mut(),
            vector_native,
            vector_emulation,
            false,
        );
        self.state = state;
        self.halt = HaltState::Running;
        self.cycles = self.cycles.wrapping_add(cycles as u64);
        self.trace = trace;
        cycles
    }
}

/// Vecteur NMI en mode natif.
pub const VECTOR_NMI_NATIVE: u16 = 0xFFEA;
/// Vecteur NMI en mode émulation.
pub const VECTOR_NMI_EMULATION: u16 = 0xFFFA;
/// Vecteur IRQ en mode natif.
pub const VECTOR_IRQ_NATIVE: u16 = 0xFFEE;
/// Vecteur IRQ en mode émulation.
pub const VECTOR_IRQ_EMULATION: u16 = 0xFFFE;

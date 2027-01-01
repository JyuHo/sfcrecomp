//! Désassembleur statique 65816 (M5-D).
//!
//! L'API est pure et déterministe : le décodage ne lit que les octets fournis
//! par un lecteur `FnMut(u32) -> Option<u8>` (adresses CPU 24 bits), sans
//! dépendre du bus, du PPU ni d'un état d'exécution. Les largeurs d'opérandes
//! immédiats respectent le mode M/X/E fourni (`DisasmMode`). Les symboles
//! WLA-DX sont optionnels : c'est une simple table `BTreeMap<u32, String>`
//! indexée par PC24 (le CLI l'alimente depuis `SymbolTable`).
//!
//! Tous les octets d'opcode 0x00..=0xFF du 65816 ont une signification
//! officielle (y compris WDM/WAI/STP/BRK/COP) ; une donnée invalide ou
//! tronquée est rendue en `.byte $XX` sans consommer plus d'un octet.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::cpu::{AddrMode, CpuState, Op, decode};

/// Table optionnelle de symboles indexée par adresse CPU 24 bits.
pub type SymbolMap = BTreeMap<u32, String>;

/// Mode de désassemblage : émulation (E=1) ou natif, avec largeurs M/X.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisasmMode {
    pub emulation: bool,
    /// Accumulateur/mémoire 16 bits (mode natif uniquement).
    pub m16: bool,
    /// Index X/Y 16 bits (mode natif uniquement).
    pub x16: bool,
}

impl DisasmMode {
    /// Mode émulation (E=1) : M et X sont toujours 8 bits.
    pub const fn emulation() -> Self {
        Self {
            emulation: true,
            m16: false,
            x16: false,
        }
    }

    /// Mode natif (E=0) avec les largeurs M/X demandées.
    pub const fn native(m16: bool, x16: bool) -> Self {
        Self {
            emulation: false,
            m16,
            x16,
        }
    }

    /// En mode émulation, les drapeaux M/X sont ignorés (toujours 8 bits).
    pub const fn normalized(self) -> Self {
        if self.emulation {
            Self {
                emulation: true,
                m16: false,
                x16: false,
            }
        } else {
            self
        }
    }

    /// Construit le mode depuis l'état CPU courant (E, M, X).
    pub fn from_cpu_state(state: &CpuState) -> Self {
        Self {
            emulation: state.emulation(),
            m16: !state.emulation() && state.m16(),
            x16: !state.emulation() && state.x16(),
        }
        .normalized()
    }

    /// Libellé court et stable pour l'affichage CLI.
    pub fn label(self) -> String {
        let mode = self.normalized();
        if mode.emulation {
            "émulation (E=1, M=8, X=8)".to_string()
        } else {
            format!(
                "natif (E=0, M={}, X={})",
                if mode.m16 { 16 } else { 8 },
                if mode.x16 { 16 } else { 8 }
            )
        }
    }
}

/// Une instruction désassemblée (ou un octet invalide `.byte`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisasmInstruction {
    /// Adresse CPU 24 bits de l'instruction.
    pub pc24: u32,
    /// Octets consommés (vide si même le premier octet est illisible).
    pub bytes: Vec<u8>,
    /// Mnémonique (`".byte"` pour une donnée invalide/tronquée).
    pub mnemonic: &'static str,
    /// Opérande formaté (`"#$0F"`, `"$2100"`, `"$12:3456,X"`, etc.).
    pub operand: String,
    /// Faux pour `.byte`.
    pub valid: bool,
    /// Cible de contrôle de flux (branche, saut, appel, PER) en PC24,
    /// lorsqu'elle est connue statiquement.
    pub target: Option<u32>,
}

/// Décode une instruction à `pc24` avec le lecteur d'octets fourni.
///
/// Si le premier octet manque, la ligne est `.byte $??` (aucun octet
/// consommé). Si un octet d'opérande manque, la ligne est `.byte $XX` avec
/// seulement l'opcode consommé (un seul octet, pour reprendre le flux au
/// prochain octet).
pub fn decode_instruction<F>(mode: DisasmMode, pc24: u32, read: &mut F) -> DisasmInstruction
where
    F: FnMut(u32) -> Option<u8>,
{
    let mode = mode.normalized();
    let pc24 = pc24 & 0x00FF_FFFF;
    let Some(opcode) = read(pc24) else {
        return DisasmInstruction {
            pc24,
            bytes: Vec::new(),
            mnemonic: ".byte",
            operand: "$??".to_string(),
            valid: false,
            target: None,
        };
    };

    let (op, addr_mode) = decode(opcode);
    let Some(len) = instruction_len(op, addr_mode, opcode, mode) else {
        return invalid_byte(pc24, opcode);
    };

    let mut bytes = Vec::with_capacity(len);
    bytes.push(opcode);
    let pbr = (pc24 >> 16) as u8;
    let start = (pc24 & 0xFFFF) as u16;
    for offset in 1..len as u16 {
        let addr = ((pbr as u32) << 16) | start.wrapping_add(offset) as u32;
        let Some(byte) = read(addr) else {
            // Opérande tronqué : on ne consomme que l'opcode pour laisser la
            // suite éventuelle être désassemblée octet par octet.
            return invalid_byte(pc24, opcode);
        };
        bytes.push(byte);
    }

    let operand = format_operand(opcode, addr_mode, start, &bytes);
    let target = control_target(op, addr_mode, opcode, pbr, start, &bytes);
    DisasmInstruction {
        pc24,
        bytes,
        mnemonic: mnemonic(op),
        operand,
        valid: true,
        target,
    }
}

fn invalid_byte(pc24: u32, opcode: u8) -> DisasmInstruction {
    DisasmInstruction {
        pc24,
        bytes: vec![opcode],
        mnemonic: ".byte",
        operand: format!("${opcode:02X}"),
        valid: false,
        target: None,
    }
}

/// Longueur totale en octets d'une instruction décodée, ou `None` si le
/// couple opcode/mode n'est pas reconnu (aucun cas pour les 256 opcodes
/// officiels, garde fail-closed).
fn instruction_len(op: Op, addr_mode: AddrMode, opcode: u8, mode: DisasmMode) -> Option<usize> {
    let len = match addr_mode {
        AddrMode::Imp | AddrMode::Acc => 1,
        AddrMode::Imm => 1 + immediate_width(op, mode),
        AddrMode::Dp
        | AddrMode::DpX
        | AddrMode::DpY
        | AddrMode::DpS
        | AddrMode::DpInd
        | AddrMode::DpIndX
        | AddrMode::DpIndY
        | AddrMode::DpLong
        | AddrMode::DpLongY
        | AddrMode::DpSY
        | AddrMode::Rel8 => 2,
        AddrMode::Abs | AddrMode::AbsX | AddrMode::AbsY | AddrMode::Rel16 => 3,
        AddrMode::Long | AddrMode::LongX => 4,
        AddrMode::Block => 3,
        AddrMode::Special => match opcode {
            0x00 | 0x02 | 0x42 | 0xD4 => 2, // BRK, COP, WDM, PEI
            0x20 | 0x4C | 0x6C | 0x7C | 0xDC | 0xF4 | 0xFC => 3, // JSR/JMP/PEA/JSRindX
            0x22 | 0x5C => 4,               // JSL, JML long
            _ => return None,
        },
    };
    Some(len)
}

/// Largeur de l'immédiat : X pour LDX/LDY/CPX/CPY, toujours 1 pour REP/SEP,
/// sinon M pour les opérations sur A/mémoire.
fn immediate_width(op: Op, mode: DisasmMode) -> usize {
    let mode = mode.normalized();
    match op {
        Op::Rep | Op::Sep => 1,
        Op::Ldx | Op::Ldy | Op::Cpx | Op::Cpy => {
            if !mode.emulation && mode.x16 {
                2
            } else {
                1
            }
        }
        _ => {
            if !mode.emulation && mode.m16 {
                2
            } else {
                1
            }
        }
    }
}

fn mnemonic(op: Op) -> &'static str {
    match op {
        Op::Brk => "BRK",
        Op::Cop => "COP",
        Op::Wdm => "WDM",
        Op::Ora => "ORA",
        Op::And => "AND",
        Op::Eor => "EOR",
        Op::Adc => "ADC",
        Op::Sbc => "SBC",
        Op::Cmp => "CMP",
        Op::Lda => "LDA",
        Op::Sta => "STA",
        Op::Asl => "ASL",
        Op::Rol => "ROL",
        Op::Lsr => "LSR",
        Op::Ror => "ROR",
        Op::Inc => "INC",
        Op::Dec => "DEC",
        Op::IncA => "INC",
        Op::DecA => "DEC",
        Op::Bit => "BIT",
        Op::Tsb => "TSB",
        Op::Trb => "TRB",
        Op::Stz => "STZ",
        Op::Ldx => "LDX",
        Op::Ldy => "LDY",
        Op::Stx => "STX",
        Op::Sty => "STY",
        Op::Cpx => "CPX",
        Op::Cpy => "CPY",
        Op::Bpl => "BPL",
        Op::Bmi => "BMI",
        Op::Bvc => "BVC",
        Op::Bvs => "BVS",
        Op::Bcc => "BCC",
        Op::Bcs => "BCS",
        Op::Bne => "BNE",
        Op::Beq => "BEQ",
        Op::Bra => "BRA",
        Op::Brl => "BRL",
        Op::Clc => "CLC",
        Op::Sec => "SEC",
        Op::Cli => "CLI",
        Op::Sei => "SEI",
        Op::Clv => "CLV",
        Op::Cld => "CLD",
        Op::Sed => "SED",
        Op::Rep => "REP",
        Op::Sep => "SEP",
        Op::Nop => "NOP",
        Op::Xba => "XBA",
        Op::Xce => "XCE",
        Op::Php => "PHP",
        Op::Plp => "PLP",
        Op::Pha => "PHA",
        Op::Pla => "PLA",
        Op::Phx => "PHX",
        Op::Plx => "PLX",
        Op::Phy => "PHY",
        Op::Ply => "PLY",
        Op::Phb => "PHB",
        Op::Plb => "PLB",
        Op::Phk => "PHK",
        Op::Phd => "PHD",
        Op::Pld => "PLD",
        Op::Pea => "PEA",
        Op::Pei => "PEI",
        Op::Per => "PER",
        Op::Jmp => "JMP",
        Op::Jml => "JML",
        Op::Jsr => "JSR",
        Op::Jsl => "JSL",
        Op::Rts => "RTS",
        Op::Rtl => "RTL",
        Op::Rti => "RTI",
        Op::JsrIndX => "JSR",
        Op::Wai => "WAI",
        Op::Stp => "STP",
        Op::Inx => "INX",
        Op::Dex => "DEX",
        Op::Iny => "INY",
        Op::Dey => "DEY",
        Op::Tcs => "TCS",
        Op::Tsc => "TSC",
        Op::Tcd => "TCD",
        Op::Tdc => "TDC",
        Op::Tax => "TAX",
        Op::Txa => "TXA",
        Op::Tay => "TAY",
        Op::Tya => "TYA",
        Op::Tsx => "TSX",
        Op::Txs => "TXS",
        Op::Txy => "TXY",
        Op::Tyx => "TYX",
        Op::Mvn => "MVN",
        Op::Mvp => "MVP",
    }
}

fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn pc_target(pbr: u8, pc: u16) -> u32 {
    ((pbr as u32) << 16) | pc as u32
}

fn format_operand(opcode: u8, addr_mode: AddrMode, start: u16, bytes: &[u8]) -> String {
    let b1 = bytes.get(1).copied().unwrap_or(0);
    match addr_mode {
        AddrMode::Imp => String::new(),
        AddrMode::Acc => "A".to_string(),
        AddrMode::Imm => {
            if bytes.len() == 2 {
                format!("#${b1:02X}")
            } else {
                format!("#${:04X}", le16(bytes, 1))
            }
        }
        AddrMode::Dp => format!("${b1:02X}"),
        AddrMode::DpX => format!("${b1:02X},X"),
        AddrMode::DpY => format!("${b1:02X},Y"),
        AddrMode::DpS => format!("${b1:02X},S"),
        AddrMode::DpInd => format!("(${b1:02X})"),
        AddrMode::DpIndX => format!("(${b1:02X},X)"),
        AddrMode::DpIndY => format!("(${b1:02X}),Y"),
        AddrMode::DpLong => format!("[${b1:02X}]"),
        AddrMode::DpLongY => format!("[${b1:02X}],Y"),
        AddrMode::DpSY => format!("(${b1:02X},S),Y"),
        AddrMode::Abs => format!("${:04X}", le16(bytes, 1)),
        AddrMode::AbsX => format!("${:04X},X", le16(bytes, 1)),
        AddrMode::AbsY => format!("${:04X},Y", le16(bytes, 1)),
        AddrMode::Long => {
            let addr = le16(bytes, 1);
            format!("${:02X}:{addr:04X}", bytes[3])
        }
        AddrMode::LongX => {
            let addr = le16(bytes, 1);
            format!("${:02X}:{addr:04X},X", bytes[3])
        }
        AddrMode::Rel8 => {
            let rel = b1 as i8 as i16 as u16;
            let target = start.wrapping_add(2).wrapping_add(rel);
            format!("${target:04X}")
        }
        AddrMode::Rel16 => {
            let rel = le16(bytes, 1);
            let target = start.wrapping_add(3).wrapping_add(rel);
            format!("${target:04X}")
        }
        AddrMode::Block => {
            // Octets machine : opcode, banque destination, banque source.
            let dst = bytes[1];
            let src = bytes[2];
            format!("${src:02X},${dst:02X}")
        }
        AddrMode::Special => match opcode {
            0x00 | 0x02 | 0x42 => format!("#${b1:02X}"),
            0x20 | 0x4C => format!("${:04X}", le16(bytes, 1)),
            0x22 | 0x5C => {
                let addr = le16(bytes, 1);
                format!("${:02X}:{addr:04X}", bytes[3])
            }
            0x6C => format!("(${:04X})", le16(bytes, 1)),
            0x7C | 0xFC => format!("(${:04X},X)", le16(bytes, 1)),
            0xDC => format!("[${:04X}]", le16(bytes, 1)),
            0xD4 => format!("(${b1:02X})"),
            0xF4 => format!("${:04X}", le16(bytes, 1)),
            _ => String::new(),
        },
    }
}

fn control_target(
    op: Op,
    addr_mode: AddrMode,
    opcode: u8,
    pbr: u8,
    start: u16,
    bytes: &[u8],
) -> Option<u32> {
    match addr_mode {
        AddrMode::Rel8 => {
            let rel = bytes[1] as i8 as i16 as u16;
            Some(pc_target(pbr, start.wrapping_add(2).wrapping_add(rel)))
        }
        AddrMode::Rel16 => Some(pc_target(
            pbr,
            start.wrapping_add(3).wrapping_add(le16(bytes, 1)),
        )),
        AddrMode::Abs if op == Op::Jmp => Some(pc_target(pbr, le16(bytes, 1))),
        AddrMode::Special => match (op, opcode) {
            (Op::Jsr, _) => Some(pc_target(pbr, le16(bytes, 1))),
            (Op::Jsl, _) | (Op::Jml, 0x5C) => {
                Some(((bytes[3] as u32) << 16) | le16(bytes, 1) as u32)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Désassemble `count` instructions à partir de `start_pc24`.
///
/// Chaque ligne avance du nombre d'octets consommés (1 pour `.byte`). Le
/// lecteur peut renvoyer `None` hors ROM ; les octets manquants produisent
/// `.byte` sans panique. La progression est en adresse 24 bits linéaire.
pub fn disassemble<F>(
    mode: DisasmMode,
    start_pc24: u32,
    count: usize,
    read: &mut F,
) -> Vec<DisasmInstruction>
where
    F: FnMut(u32) -> Option<u8>,
{
    let mut out = Vec::with_capacity(count);
    let mut pc24 = start_pc24 & 0x00FF_FFFF;
    for _ in 0..count {
        let inst = decode_instruction(mode, pc24, read);
        let consumed = if inst.bytes.is_empty() {
            1
        } else {
            inst.bytes.len() as u32
        };
        out.push(inst);
        pc24 = (pc24 + consumed) & 0x00FF_FFFF;
    }
    out
}

/// Formate une instruction en ligne lisible :
/// `BB:AAAA  OO OO ...   MNEMONIQUE operande`, avec commentaires de symboles
/// optionnels (`; Label`, `; -> Loop`).
pub fn render_instruction(inst: &DisasmInstruction, symbols: Option<&SymbolMap>) -> String {
    let bank = (inst.pc24 >> 16) as u8;
    let pc = inst.pc24 as u16;
    let bytes = if inst.bytes.is_empty() {
        "??".to_string()
    } else {
        inst.bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let body = if inst.operand.is_empty() {
        inst.mnemonic.to_string()
    } else {
        format!("{} {}", inst.mnemonic, inst.operand)
    };
    let mut line = String::new();
    let _ = write!(line, "{bank:02X}:{pc:04X}  {bytes:<11}  {body}");
    let mut notes: Vec<String> = Vec::new();
    if let Some(sym) = symbols.and_then(|map| map.get(&inst.pc24)) {
        notes.push(sym.clone());
    }
    if let Some(target) = inst.target {
        if let Some(sym) = symbols.and_then(|map| map.get(&target)) {
            notes.push(format!("-> {sym}"));
        }
    }
    if !notes.is_empty() {
        let _ = write!(line, "  ; {}", notes.join(" "));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{FLAG_M, FLAG_X};

    fn disasm_bytes(
        bytes: &[u8],
        start_pc24: u32,
        mode: DisasmMode,
        count: usize,
    ) -> Vec<DisasmInstruction> {
        let mut read = |addr: u32| -> Option<u8> {
            let delta = addr.wrapping_sub(start_pc24);
            bytes.get(delta as usize).copied()
        };
        disassemble(mode, start_pc24, count, &mut read)
    }

    fn one(bytes: &[u8], mode: DisasmMode) -> String {
        let line = disasm_bytes(bytes, 0x008000, mode, 1)
            .into_iter()
            .next()
            .unwrap();
        render_instruction(&line, None)
    }

    #[test]
    fn mnemonic_modes_and_lengths_cover_every_addressing_mode() {
        let emu = DisasmMode::emulation();
        // Imp / Acc
        assert!(one(&[0xEA], emu).contains("NOP"));
        assert!(one(&[0x1A], emu).contains("INC A"));
        assert!(one(&[0x0A], emu).contains("ASL A"));
        // Imm 8 bits en émulation
        assert!(one(&[0xA9, 0x12], emu).contains("A9 12"));
        assert!(one(&[0xA9, 0x12], emu).contains("LDA #$12"));
        assert!(one(&[0xA2, 0xFF], emu).contains("LDX #$FF"));
        // Direct page et variantes
        assert!(one(&[0xA5, 0x12], emu).contains("LDA $12"));
        assert!(one(&[0xB5, 0x12], emu).contains("LDA $12,X"));
        assert!(one(&[0xB6, 0x12], emu).contains("LDX $12,Y"));
        assert!(one(&[0xA3, 0x12], emu).contains("LDA $12,S"));
        assert!(one(&[0xB2, 0x12], emu).contains("LDA ($12)"));
        assert!(one(&[0xA1, 0x12], emu).contains("LDA ($12,X)"));
        assert!(one(&[0xB1, 0x12], emu).contains("LDA ($12),Y"));
        assert!(one(&[0xA7, 0x12], emu).contains("LDA [$12]"));
        assert!(one(&[0xB7, 0x12], emu).contains("LDA [$12],Y"));
        assert!(one(&[0xB3, 0x12], emu).contains("LDA ($12,S),Y"));
        // Abs / AbsX / AbsY
        assert!(one(&[0xAD, 0x34, 0x12], emu).contains("LDA $1234"));
        assert!(one(&[0xBD, 0x34, 0x12], emu).contains("LDA $1234,X"));
        assert!(one(&[0xB9, 0x34, 0x12], emu).contains("LDA $1234,Y"));
        // Long / LongX : adresse 24 bits banque:offset
        assert!(one(&[0xAF, 0x56, 0x34, 0x12], emu).contains("LDA $12:3456"));
        assert!(one(&[0xBF, 0x56, 0x34, 0x12], emu).contains("LDA $12:3456,X"));
        // Branche relative 8 bits (même banque)
        assert!(one(&[0xD0, 0xFE], emu).contains("BNE $8000"));
        // Relatif 16 bits (BRL et PER)
        assert!(one(&[0x82, 0x10, 0x00], emu).contains("BRL $8013"));
        assert!(one(&[0x62, 0xFD, 0xFF], emu).contains("PER $8000"));
        // Block move (octets: destination puis source)
        assert!(one(&[0x54, 0x7E, 0x7F], emu).contains("MVN $7F,$7E"));
        assert!(one(&[0x44, 0x00, 0x01], emu).contains("MVP $01,$00"));
        // Spéciaux et sauts/appels
        assert!(one(&[0x00, 0x00], emu).contains("BRK #$00"));
        assert!(one(&[0x02, 0x05], emu).contains("COP #$05"));
        assert!(one(&[0x42, 0x42], emu).contains("WDM #$42"));
        assert!(one(&[0x20, 0x34, 0x12], emu).contains("JSR $1234"));
        assert!(one(&[0x22, 0x56, 0x34, 0x12], emu).contains("JSL $12:3456"));
        assert!(one(&[0x4C, 0x34, 0x12], emu).contains("JMP $1234"));
        assert!(one(&[0x5C, 0x56, 0x34, 0x12], emu).contains("JML $12:3456"));
        assert!(one(&[0x6C, 0x34, 0x12], emu).contains("JMP ($1234)"));
        assert!(one(&[0x7C, 0x34, 0x12], emu).contains("JMP ($1234,X)"));
        assert!(one(&[0xDC, 0x34, 0x12], emu).contains("JML [$1234]"));
        assert!(one(&[0xFC, 0x34, 0x12], emu).contains("JSR ($1234,X)"));
        assert!(one(&[0xF4, 0x34, 0x12], emu).contains("PEA $1234"));
        assert!(one(&[0xD4, 0x12], emu).contains("PEI ($12)"));
    }

    #[test]
    fn mode_m_x_e_changes_immediate_sizes() {
        let emu = DisasmMode::emulation();
        let native_8 = DisasmMode::native(false, false);
        let m16 = DisasmMode::native(true, false);
        let x16 = DisasmMode::native(false, true);
        let mx16 = DisasmMode::native(true, true);

        // LDA # : largeur M ; LDX # : largeur X ; REP toujours 1 octet.
        let lda = [0xA9, 0x34, 0x12];
        assert!(one(&lda, emu).contains("LDA #$34"));
        assert_eq!(disasm_bytes(&lda, 0x008000, emu, 1)[0].bytes.len(), 2);
        assert!(one(&lda, native_8).contains("LDA #$34"));
        assert!(one(&lda, m16).contains("LDA #$1234"));
        assert_eq!(disasm_bytes(&lda, 0x008000, m16, 1)[0].bytes.len(), 3);
        assert!(one(&lda, x16).contains("LDA #$34"));
        assert!(one(&lda, mx16).contains("LDA #$1234"));

        let ldx = [0xA2, 0x34, 0x12];
        assert!(one(&ldx, emu).contains("LDX #$34"));
        assert!(one(&ldx, m16).contains("LDX #$34"));
        assert!(one(&ldx, x16).contains("LDX #$1234"));
        assert_eq!(disasm_bytes(&ldx, 0x008000, x16, 1)[0].bytes.len(), 3);
        assert!(one(&ldx, mx16).contains("LDX #$1234"));

        let rep = [0xC2, 0x30];
        assert!(one(&rep, mx16).contains("REP #$30"));
        assert_eq!(disasm_bytes(&rep, 0x008000, mx16, 1)[0].bytes.len(), 2);

        // En émulation, M/X sont normalisés à 8 bits même si demandés 16.
        let emu_hostile = DisasmMode {
            emulation: true,
            m16: true,
            x16: true,
        };
        assert_eq!(emu_hostile.normalized(), emu);
        assert!(one(&lda, emu_hostile).contains("LDA #$34"));

        // Conversion depuis CpuState.
        let mut state = CpuState::default();
        assert_eq!(DisasmMode::from_cpu_state(&state), emu);
        state.e = 0;
        state.p &= !(FLAG_M | FLAG_X);
        assert_eq!(DisasmMode::from_cpu_state(&state), mx16);
    }

    #[test]
    fn banks_targets_and_symbol_annotations() {
        let mode = DisasmMode::native(true, true);
        let mut read = |addr: u32| -> Option<u8> {
            match addr {
                0x128000 => Some(0x22), // JSL $34:8123
                0x128001 => Some(0x23),
                0x128002 => Some(0x81),
                0x128003 => Some(0x34),
                0x128004 => Some(0xD0), // BNE $128003
                0x128005 => Some(0xFD),
                _ => None,
            }
        };
        let mut symbols = SymbolMap::new();
        symbols.insert(0x128000, "Start".to_string());
        symbols.insert(0x348123, "Callee".to_string());
        symbols.insert(0x128003, "Back".to_string());
        let list = disassemble(mode, 0x128000, 2, &mut read);
        assert_eq!(list[0].target, Some(0x348123));
        assert_eq!(list[0].bytes, vec![0x22, 0x23, 0x81, 0x34]);
        let l0 = render_instruction(&list[0], Some(&symbols));
        assert!(l0.starts_with("12:8000  22 23 81 34"), "{l0}");
        assert!(l0.contains("JSL $34:8123"), "{l0}");
        assert!(l0.contains("; Start -> Callee"), "{l0}");

        assert_eq!(list[1].target, Some(0x128003));
        let l1 = render_instruction(&list[1], Some(&symbols));
        assert!(l1.starts_with("12:8004  D0 FD"), "{l1}");
        assert!(l1.contains("BNE $8003"), "{l1}");
        assert!(l1.contains("; -> Back"), "{l1}");

        // Sans symboles : aucun commentaire.
        let mut read2 = |addr: u32| -> Option<u8> {
            match addr {
                0x158000 => Some(0x80),
                0x158001 => Some(0xFE),
                _ => None,
            }
        };
        let inst = decode_instruction(mode, 0x158000, &mut read2);
        assert!(inst.valid);
        assert!(!render_instruction(&inst, None).contains(';'));
    }

    #[test]
    fn all_256_opcodes_decode_with_bounded_sizes() {
        for opcode in 0..=255u8 {
            for mode in [
                DisasmMode::emulation(),
                DisasmMode::native(false, false),
                DisasmMode::native(true, false),
                DisasmMode::native(false, true),
                DisasmMode::native(true, true),
            ] {
                let bytes = [opcode, 0x34, 0x12, 0x56];
                let line = disasm_bytes(&bytes, 0x008000, mode, 1)
                    .into_iter()
                    .next()
                    .unwrap();
                assert!(line.valid, "opcode {opcode:#04x} doit être valide");
                assert!((1..=4).contains(&line.bytes.len()));
                let text = render_instruction(&line, None);
                assert!(text.starts_with("00:8000  "), "{text}");
            }
        }
    }

    #[test]
    fn invalid_or_truncated_data_renders_as_byte() {
        let mode = DisasmMode::emulation();
        // Opcode seul alors que l'opérande immédiat 8 bits manque.
        let list = disasm_bytes(&[0xA9], 0x008000, mode, 1);
        assert!(!list[0].valid);
        assert_eq!(list[0].bytes, vec![0xA9]);
        assert_eq!(list[0].mnemonic, ".byte");
        assert_eq!(list[0].operand, "$A9");
        assert_eq!(
            render_instruction(&list[0], None),
            "00:8000  A9           .byte $A9"
        );

        // Opcode 3 octets tronqué à 2 octets : un seul octet consommé.
        let list = disasm_bytes(&[0xAD, 0x34], 0x008000, mode, 1);
        assert!(!list[0].valid);
        assert_eq!(list[0].bytes, vec![0xAD]);
        assert_eq!(list[0].mnemonic, ".byte");
        assert_eq!(list[0].operand, "$AD");

        // Premier octet illisible (hors ROM) : .byte $?? sans octet.
        let mut empty = |_: u32| None;
        let line = decode_instruction(mode, 0x008000, &mut empty);
        assert!(!line.valid);
        assert!(line.bytes.is_empty());
        assert_eq!(line.mnemonic, ".byte");
        assert_eq!(line.operand, "$??");
        assert_eq!(
            render_instruction(&line, None),
            "00:8000  ??           .byte $??"
        );

        // Un flux tronqué reprend octet par octet ensuite.
        let bytes = [0xAD, 0xEA]; // AD attend 3 octets, puis EA = NOP
        let lines = disasm_bytes(&bytes, 0x008000, mode, 2);
        assert_eq!(lines[0].mnemonic, ".byte");
        assert_eq!(lines[0].bytes, vec![0xAD]);
        assert_eq!(lines[1].pc24, 0x008001);
        assert_eq!(lines[1].mnemonic, "NOP");
    }

    #[test]
    fn branch_and_jump_targets_wrap_within_bank() {
        let mode = DisasmMode::emulation();
        // Branche depuis 00:FFFF (opcode+rel 2 octets, cible = 0001 - 2 = FFFF)
        // et lecture d'opérande qui boucle dans la même banque.
        let mut read = |addr: u32| -> Option<u8> {
            match addr {
                0x00FFFF => Some(0x80), // BRA -2 -> 00:FFFF
                0x000000 => Some(0xFE),
                _ => None,
            }
        };
        let inst = decode_instruction(mode, 0x00FFFF, &mut read);
        assert!(inst.valid, "opérande relu après repli u16 dans la banque");
        assert_eq!(inst.bytes, vec![0x80, 0xFE]);
        assert_eq!(inst.target, Some(0x00FFFF));
        assert!(render_instruction(&inst, None).contains("BRA $FFFF"));
    }
}

//! Table des 256 opcodes SPC700 (générée à partir de la table CC0 du wiki
//! SNESdev « SPC-700 instruction set », voir docs/THIRD_PARTY.md).

use super::{Mode, Op};

#[derive(Debug, Clone, Copy)]
pub struct Instr {
    pub op: Op,
    pub mode: Mode,
    pub cycles: u8,
    pub taken_extra: u8,
}

pub const TABLE: [Instr; 256] = [
    Instr {
        op: Op::Nop,
        mode: Mode::None,
        cycles: 2,
        taken_extra: 0,
    }, // 00
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 01
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 02
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 03
    Instr {
        op: Op::Or,
        mode: Mode::Dp,
        cycles: 3,
        taken_extra: 0,
    }, // 04
    Instr {
        op: Op::Or,
        mode: Mode::Abs,
        cycles: 4,
        taken_extra: 0,
    }, // 05
    Instr {
        op: Op::Or,
        mode: Mode::IndX,
        cycles: 3,
        taken_extra: 0,
    }, // 06
    Instr {
        op: Op::Or,
        mode: Mode::IndDpX,
        cycles: 6,
        taken_extra: 0,
    }, // 07
    Instr {
        op: Op::Or,
        mode: Mode::Imm,
        cycles: 2,
        taken_extra: 0,
    }, // 08
    Instr {
        op: Op::Or,
        mode: Mode::DpDp,
        cycles: 6,
        taken_extra: 0,
    }, // 09
    Instr {
        op: Op::Or1,
        mode: Mode::AbsBit,
        cycles: 5,
        taken_extra: 0,
    }, // 0A
    Instr {
        op: Op::Asl,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 0B
    Instr {
        op: Op::Asl,
        mode: Mode::Abs,
        cycles: 5,
        taken_extra: 0,
    }, // 0C
    Instr {
        op: Op::Push,
        mode: Mode::Psw,
        cycles: 4,
        taken_extra: 0,
    }, // 0D
    Instr {
        op: Op::Tset1,
        mode: Mode::Abs,
        cycles: 6,
        taken_extra: 0,
    }, // 0E
    Instr {
        op: Op::Brk,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 0F
    Instr {
        op: Op::Bpl,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // 10
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 11
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 12
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 13
    Instr {
        op: Op::Or,
        mode: Mode::DpX,
        cycles: 4,
        taken_extra: 0,
    }, // 14
    Instr {
        op: Op::Or,
        mode: Mode::AbsX,
        cycles: 5,
        taken_extra: 0,
    }, // 15
    Instr {
        op: Op::Or,
        mode: Mode::AbsY,
        cycles: 5,
        taken_extra: 0,
    }, // 16
    Instr {
        op: Op::Or,
        mode: Mode::IndDpY,
        cycles: 6,
        taken_extra: 0,
    }, // 17
    Instr {
        op: Op::Or,
        mode: Mode::DpImm,
        cycles: 5,
        taken_extra: 0,
    }, // 18
    Instr {
        op: Op::Or,
        mode: Mode::PtrXPtrY,
        cycles: 5,
        taken_extra: 0,
    }, // 19
    Instr {
        op: Op::Decw,
        mode: Mode::Dp,
        cycles: 6,
        taken_extra: 0,
    }, // 1A
    Instr {
        op: Op::Asl,
        mode: Mode::DpX,
        cycles: 5,
        taken_extra: 0,
    }, // 1B
    Instr {
        op: Op::Asl,
        mode: Mode::Acc,
        cycles: 2,
        taken_extra: 0,
    }, // 1C
    Instr {
        op: Op::Dec,
        mode: Mode::X,
        cycles: 2,
        taken_extra: 0,
    }, // 1D
    Instr {
        op: Op::Cmp,
        mode: Mode::XAbs,
        cycles: 4,
        taken_extra: 0,
    }, // 1E
    Instr {
        op: Op::Jmp,
        mode: Mode::IndAbsX,
        cycles: 6,
        taken_extra: 0,
    }, // 1F
    Instr {
        op: Op::Clrp,
        mode: Mode::None,
        cycles: 2,
        taken_extra: 0,
    }, // 20
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 21
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 22
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 23
    Instr {
        op: Op::And,
        mode: Mode::Dp,
        cycles: 3,
        taken_extra: 0,
    }, // 24
    Instr {
        op: Op::And,
        mode: Mode::Abs,
        cycles: 4,
        taken_extra: 0,
    }, // 25
    Instr {
        op: Op::And,
        mode: Mode::IndX,
        cycles: 3,
        taken_extra: 0,
    }, // 26
    Instr {
        op: Op::And,
        mode: Mode::IndDpX,
        cycles: 6,
        taken_extra: 0,
    }, // 27
    Instr {
        op: Op::And,
        mode: Mode::Imm,
        cycles: 2,
        taken_extra: 0,
    }, // 28
    Instr {
        op: Op::And,
        mode: Mode::DpDp,
        cycles: 6,
        taken_extra: 0,
    }, // 29
    Instr {
        op: Op::Or1,
        mode: Mode::AbsBitInv,
        cycles: 5,
        taken_extra: 0,
    }, // 2A
    Instr {
        op: Op::Rol,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 2B
    Instr {
        op: Op::Rol,
        mode: Mode::Abs,
        cycles: 5,
        taken_extra: 0,
    }, // 2C
    Instr {
        op: Op::Push,
        mode: Mode::A,
        cycles: 4,
        taken_extra: 0,
    }, // 2D
    Instr {
        op: Op::Cbne,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 2E
    Instr {
        op: Op::Bra,
        mode: Mode::Rel,
        cycles: 4,
        taken_extra: 0,
    }, // 2F
    Instr {
        op: Op::Bmi,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // 30
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 31
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 32
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 33
    Instr {
        op: Op::And,
        mode: Mode::DpX,
        cycles: 4,
        taken_extra: 0,
    }, // 34
    Instr {
        op: Op::And,
        mode: Mode::AbsX,
        cycles: 5,
        taken_extra: 0,
    }, // 35
    Instr {
        op: Op::And,
        mode: Mode::AbsY,
        cycles: 5,
        taken_extra: 0,
    }, // 36
    Instr {
        op: Op::And,
        mode: Mode::IndDpY,
        cycles: 6,
        taken_extra: 0,
    }, // 37
    Instr {
        op: Op::And,
        mode: Mode::DpImm,
        cycles: 5,
        taken_extra: 0,
    }, // 38
    Instr {
        op: Op::And,
        mode: Mode::PtrXPtrY,
        cycles: 5,
        taken_extra: 0,
    }, // 39
    Instr {
        op: Op::Incw,
        mode: Mode::Dp,
        cycles: 6,
        taken_extra: 0,
    }, // 3A
    Instr {
        op: Op::Rol,
        mode: Mode::DpX,
        cycles: 5,
        taken_extra: 0,
    }, // 3B
    Instr {
        op: Op::Rol,
        mode: Mode::Acc,
        cycles: 2,
        taken_extra: 0,
    }, // 3C
    Instr {
        op: Op::Inc,
        mode: Mode::X,
        cycles: 2,
        taken_extra: 0,
    }, // 3D
    Instr {
        op: Op::Cmp,
        mode: Mode::XDp,
        cycles: 3,
        taken_extra: 0,
    }, // 3E
    Instr {
        op: Op::Call,
        mode: Mode::Abs,
        cycles: 8,
        taken_extra: 0,
    }, // 3F
    Instr {
        op: Op::Setp,
        mode: Mode::None,
        cycles: 2,
        taken_extra: 0,
    }, // 40
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 41
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 42
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 43
    Instr {
        op: Op::Eor,
        mode: Mode::Dp,
        cycles: 3,
        taken_extra: 0,
    }, // 44
    Instr {
        op: Op::Eor,
        mode: Mode::Abs,
        cycles: 4,
        taken_extra: 0,
    }, // 45
    Instr {
        op: Op::Eor,
        mode: Mode::IndX,
        cycles: 3,
        taken_extra: 0,
    }, // 46
    Instr {
        op: Op::Eor,
        mode: Mode::IndDpX,
        cycles: 6,
        taken_extra: 0,
    }, // 47
    Instr {
        op: Op::Eor,
        mode: Mode::Imm,
        cycles: 2,
        taken_extra: 0,
    }, // 48
    Instr {
        op: Op::Eor,
        mode: Mode::DpDp,
        cycles: 6,
        taken_extra: 0,
    }, // 49
    Instr {
        op: Op::And1,
        mode: Mode::AbsBit,
        cycles: 4,
        taken_extra: 0,
    }, // 4A
    Instr {
        op: Op::Lsr,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 4B
    Instr {
        op: Op::Lsr,
        mode: Mode::Abs,
        cycles: 5,
        taken_extra: 0,
    }, // 4C
    Instr {
        op: Op::Push,
        mode: Mode::X,
        cycles: 4,
        taken_extra: 0,
    }, // 4D
    Instr {
        op: Op::Tclr1,
        mode: Mode::Abs,
        cycles: 6,
        taken_extra: 0,
    }, // 4E
    Instr {
        op: Op::Pcall,
        mode: Mode::Imm,
        cycles: 6,
        taken_extra: 0,
    }, // 4F
    Instr {
        op: Op::Bvc,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // 50
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 51
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 52
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 53
    Instr {
        op: Op::Eor,
        mode: Mode::DpX,
        cycles: 4,
        taken_extra: 0,
    }, // 54
    Instr {
        op: Op::Eor,
        mode: Mode::AbsX,
        cycles: 5,
        taken_extra: 0,
    }, // 55
    Instr {
        op: Op::Eor,
        mode: Mode::AbsY,
        cycles: 5,
        taken_extra: 0,
    }, // 56
    Instr {
        op: Op::Eor,
        mode: Mode::IndDpY,
        cycles: 6,
        taken_extra: 0,
    }, // 57
    Instr {
        op: Op::Eor,
        mode: Mode::DpImm,
        cycles: 5,
        taken_extra: 0,
    }, // 58
    Instr {
        op: Op::Eor,
        mode: Mode::PtrXPtrY,
        cycles: 5,
        taken_extra: 0,
    }, // 59
    Instr {
        op: Op::Cmpw,
        mode: Mode::YaDp,
        cycles: 4,
        taken_extra: 0,
    }, // 5A
    Instr {
        op: Op::Lsr,
        mode: Mode::DpX,
        cycles: 5,
        taken_extra: 0,
    }, // 5B
    Instr {
        op: Op::Lsr,
        mode: Mode::Acc,
        cycles: 2,
        taken_extra: 0,
    }, // 5C
    Instr {
        op: Op::Mov,
        mode: Mode::XA,
        cycles: 2,
        taken_extra: 0,
    }, // 5D
    Instr {
        op: Op::Cmp,
        mode: Mode::YAbs,
        cycles: 4,
        taken_extra: 0,
    }, // 5E
    Instr {
        op: Op::Jmp,
        mode: Mode::Abs,
        cycles: 3,
        taken_extra: 0,
    }, // 5F
    Instr {
        op: Op::Clrc,
        mode: Mode::None,
        cycles: 2,
        taken_extra: 0,
    }, // 60
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 61
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 62
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 63
    Instr {
        op: Op::Cmp,
        mode: Mode::Dp,
        cycles: 3,
        taken_extra: 0,
    }, // 64
    Instr {
        op: Op::Cmp,
        mode: Mode::Abs,
        cycles: 4,
        taken_extra: 0,
    }, // 65
    Instr {
        op: Op::Cmp,
        mode: Mode::IndX,
        cycles: 3,
        taken_extra: 0,
    }, // 66
    Instr {
        op: Op::Cmp,
        mode: Mode::IndDpX,
        cycles: 6,
        taken_extra: 0,
    }, // 67
    Instr {
        op: Op::Cmp,
        mode: Mode::Imm,
        cycles: 2,
        taken_extra: 0,
    }, // 68
    Instr {
        op: Op::Cmp,
        mode: Mode::DpDp,
        cycles: 6,
        taken_extra: 0,
    }, // 69
    Instr {
        op: Op::And1,
        mode: Mode::AbsBitInv,
        cycles: 4,
        taken_extra: 0,
    }, // 6A
    Instr {
        op: Op::Ror,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 6B
    Instr {
        op: Op::Ror,
        mode: Mode::Abs,
        cycles: 5,
        taken_extra: 0,
    }, // 6C
    Instr {
        op: Op::Push,
        mode: Mode::Y,
        cycles: 4,
        taken_extra: 0,
    }, // 6D
    Instr {
        op: Op::Dbnz,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 6E
    Instr {
        op: Op::Ret,
        mode: Mode::None,
        cycles: 5,
        taken_extra: 0,
    }, // 6F
    Instr {
        op: Op::Bvs,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // 70
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 71
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 72
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 73
    Instr {
        op: Op::Cmp,
        mode: Mode::DpX,
        cycles: 4,
        taken_extra: 0,
    }, // 74
    Instr {
        op: Op::Cmp,
        mode: Mode::AbsX,
        cycles: 5,
        taken_extra: 0,
    }, // 75
    Instr {
        op: Op::Cmp,
        mode: Mode::AbsY,
        cycles: 5,
        taken_extra: 0,
    }, // 76
    Instr {
        op: Op::Cmp,
        mode: Mode::IndDpY,
        cycles: 6,
        taken_extra: 0,
    }, // 77
    Instr {
        op: Op::Cmp,
        mode: Mode::DpImm,
        cycles: 5,
        taken_extra: 0,
    }, // 78
    Instr {
        op: Op::Cmp,
        mode: Mode::PtrXPtrY,
        cycles: 5,
        taken_extra: 0,
    }, // 79
    Instr {
        op: Op::Addw,
        mode: Mode::YaDp,
        cycles: 5,
        taken_extra: 0,
    }, // 7A
    Instr {
        op: Op::Ror,
        mode: Mode::DpX,
        cycles: 5,
        taken_extra: 0,
    }, // 7B
    Instr {
        op: Op::Ror,
        mode: Mode::Acc,
        cycles: 2,
        taken_extra: 0,
    }, // 7C
    Instr {
        op: Op::Mov,
        mode: Mode::AX,
        cycles: 2,
        taken_extra: 0,
    }, // 7D
    Instr {
        op: Op::Cmp,
        mode: Mode::YDp,
        cycles: 3,
        taken_extra: 0,
    }, // 7E
    Instr {
        op: Op::Reti,
        mode: Mode::None,
        cycles: 6,
        taken_extra: 0,
    }, // 7F
    Instr {
        op: Op::Setc,
        mode: Mode::None,
        cycles: 2,
        taken_extra: 0,
    }, // 80
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 81
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 82
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 83
    Instr {
        op: Op::Adc,
        mode: Mode::Dp,
        cycles: 3,
        taken_extra: 0,
    }, // 84
    Instr {
        op: Op::Adc,
        mode: Mode::Abs,
        cycles: 4,
        taken_extra: 0,
    }, // 85
    Instr {
        op: Op::Adc,
        mode: Mode::IndX,
        cycles: 3,
        taken_extra: 0,
    }, // 86
    Instr {
        op: Op::Adc,
        mode: Mode::IndDpX,
        cycles: 6,
        taken_extra: 0,
    }, // 87
    Instr {
        op: Op::Adc,
        mode: Mode::Imm,
        cycles: 2,
        taken_extra: 0,
    }, // 88
    Instr {
        op: Op::Adc,
        mode: Mode::DpDp,
        cycles: 6,
        taken_extra: 0,
    }, // 89
    Instr {
        op: Op::Eor1,
        mode: Mode::AbsBit,
        cycles: 5,
        taken_extra: 0,
    }, // 8A
    Instr {
        op: Op::Dec,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 8B
    Instr {
        op: Op::Dec,
        mode: Mode::Abs,
        cycles: 5,
        taken_extra: 0,
    }, // 8C
    Instr {
        op: Op::Mov,
        mode: Mode::YImm,
        cycles: 2,
        taken_extra: 0,
    }, // 8D
    Instr {
        op: Op::Pop,
        mode: Mode::Psw,
        cycles: 4,
        taken_extra: 0,
    }, // 8E
    Instr {
        op: Op::Mov,
        mode: Mode::DpImm,
        cycles: 5,
        taken_extra: 0,
    }, // 8F
    Instr {
        op: Op::Bcc,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // 90
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // 91
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // 92
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // 93
    Instr {
        op: Op::Adc,
        mode: Mode::DpX,
        cycles: 4,
        taken_extra: 0,
    }, // 94
    Instr {
        op: Op::Adc,
        mode: Mode::AbsX,
        cycles: 5,
        taken_extra: 0,
    }, // 95
    Instr {
        op: Op::Adc,
        mode: Mode::AbsY,
        cycles: 5,
        taken_extra: 0,
    }, // 96
    Instr {
        op: Op::Adc,
        mode: Mode::IndDpY,
        cycles: 6,
        taken_extra: 0,
    }, // 97
    Instr {
        op: Op::Adc,
        mode: Mode::DpImm,
        cycles: 5,
        taken_extra: 0,
    }, // 98
    Instr {
        op: Op::Adc,
        mode: Mode::PtrXPtrY,
        cycles: 5,
        taken_extra: 0,
    }, // 99
    Instr {
        op: Op::Subw,
        mode: Mode::YaDp,
        cycles: 5,
        taken_extra: 0,
    }, // 9A
    Instr {
        op: Op::Dec,
        mode: Mode::DpX,
        cycles: 5,
        taken_extra: 0,
    }, // 9B
    Instr {
        op: Op::Dec,
        mode: Mode::Acc,
        cycles: 2,
        taken_extra: 0,
    }, // 9C
    Instr {
        op: Op::Mov,
        mode: Mode::XSp,
        cycles: 2,
        taken_extra: 0,
    }, // 9D
    Instr {
        op: Op::Div,
        mode: Mode::None,
        cycles: 12,
        taken_extra: 0,
    }, // 9E
    Instr {
        op: Op::Xcn,
        mode: Mode::Acc,
        cycles: 5,
        taken_extra: 0,
    }, // 9F
    Instr {
        op: Op::Ei,
        mode: Mode::None,
        cycles: 3,
        taken_extra: 0,
    }, // A0
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // A1
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // A2
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // A3
    Instr {
        op: Op::Sbc,
        mode: Mode::Dp,
        cycles: 3,
        taken_extra: 0,
    }, // A4
    Instr {
        op: Op::Sbc,
        mode: Mode::Abs,
        cycles: 4,
        taken_extra: 0,
    }, // A5
    Instr {
        op: Op::Sbc,
        mode: Mode::IndX,
        cycles: 3,
        taken_extra: 0,
    }, // A6
    Instr {
        op: Op::Sbc,
        mode: Mode::IndDpX,
        cycles: 6,
        taken_extra: 0,
    }, // A7
    Instr {
        op: Op::Sbc,
        mode: Mode::Imm,
        cycles: 2,
        taken_extra: 0,
    }, // A8
    Instr {
        op: Op::Sbc,
        mode: Mode::DpDp,
        cycles: 6,
        taken_extra: 0,
    }, // A9
    Instr {
        op: Op::Mov1,
        mode: Mode::AbsBitToC,
        cycles: 4,
        taken_extra: 0,
    }, // AA
    Instr {
        op: Op::Inc,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // AB
    Instr {
        op: Op::Inc,
        mode: Mode::Abs,
        cycles: 5,
        taken_extra: 0,
    }, // AC
    Instr {
        op: Op::Cmp,
        mode: Mode::YImm,
        cycles: 2,
        taken_extra: 0,
    }, // AD
    Instr {
        op: Op::Pop,
        mode: Mode::A,
        cycles: 4,
        taken_extra: 0,
    }, // AE
    Instr {
        op: Op::Mov,
        mode: Mode::PtrXIncA,
        cycles: 4,
        taken_extra: 0,
    }, // AF
    Instr {
        op: Op::Bcs,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // B0
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // B1
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // B2
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // B3
    Instr {
        op: Op::Sbc,
        mode: Mode::DpX,
        cycles: 4,
        taken_extra: 0,
    }, // B4
    Instr {
        op: Op::Sbc,
        mode: Mode::AbsX,
        cycles: 5,
        taken_extra: 0,
    }, // B5
    Instr {
        op: Op::Sbc,
        mode: Mode::AbsY,
        cycles: 5,
        taken_extra: 0,
    }, // B6
    Instr {
        op: Op::Sbc,
        mode: Mode::IndDpY,
        cycles: 6,
        taken_extra: 0,
    }, // B7
    Instr {
        op: Op::Sbc,
        mode: Mode::DpImm,
        cycles: 5,
        taken_extra: 0,
    }, // B8
    Instr {
        op: Op::Sbc,
        mode: Mode::PtrXPtrY,
        cycles: 5,
        taken_extra: 0,
    }, // B9
    Instr {
        op: Op::Movw,
        mode: Mode::YaDp,
        cycles: 5,
        taken_extra: 0,
    }, // BA
    Instr {
        op: Op::Inc,
        mode: Mode::DpX,
        cycles: 5,
        taken_extra: 0,
    }, // BB
    Instr {
        op: Op::Inc,
        mode: Mode::Acc,
        cycles: 2,
        taken_extra: 0,
    }, // BC
    Instr {
        op: Op::Mov,
        mode: Mode::SpX,
        cycles: 2,
        taken_extra: 0,
    }, // BD
    Instr {
        op: Op::Das,
        mode: Mode::Acc,
        cycles: 3,
        taken_extra: 0,
    }, // BE
    Instr {
        op: Op::Mov,
        mode: Mode::AIndXInc,
        cycles: 4,
        taken_extra: 0,
    }, // BF
    Instr {
        op: Op::Di,
        mode: Mode::None,
        cycles: 3,
        taken_extra: 0,
    }, // C0
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // C1
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // C2
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // C3
    Instr {
        op: Op::Mov,
        mode: Mode::DpA,
        cycles: 4,
        taken_extra: 0,
    }, // C4
    Instr {
        op: Op::Mov,
        mode: Mode::AbsA,
        cycles: 5,
        taken_extra: 0,
    }, // C5
    Instr {
        op: Op::Mov,
        mode: Mode::PtrXA,
        cycles: 4,
        taken_extra: 0,
    }, // C6
    Instr {
        op: Op::Mov,
        mode: Mode::IndDpXA,
        cycles: 7,
        taken_extra: 0,
    }, // C7
    Instr {
        op: Op::Cmp,
        mode: Mode::XImm,
        cycles: 2,
        taken_extra: 0,
    }, // C8
    Instr {
        op: Op::Mov,
        mode: Mode::AbsXreg,
        cycles: 5,
        taken_extra: 0,
    }, // C9
    Instr {
        op: Op::Mov1,
        mode: Mode::CToAbsBit,
        cycles: 6,
        taken_extra: 0,
    }, // CA
    Instr {
        op: Op::Mov,
        mode: Mode::DpYreg,
        cycles: 4,
        taken_extra: 0,
    }, // CB
    Instr {
        op: Op::Mov,
        mode: Mode::AbsYreg,
        cycles: 5,
        taken_extra: 0,
    }, // CC
    Instr {
        op: Op::Mov,
        mode: Mode::XImm,
        cycles: 2,
        taken_extra: 0,
    }, // CD
    Instr {
        op: Op::Pop,
        mode: Mode::X,
        cycles: 4,
        taken_extra: 0,
    }, // CE
    Instr {
        op: Op::Mul,
        mode: Mode::None,
        cycles: 9,
        taken_extra: 0,
    }, // CF
    Instr {
        op: Op::Bne,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // D0
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // D1
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // D2
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // D3
    Instr {
        op: Op::Mov,
        mode: Mode::DpXA,
        cycles: 5,
        taken_extra: 0,
    }, // D4
    Instr {
        op: Op::Mov,
        mode: Mode::AbsXA,
        cycles: 6,
        taken_extra: 0,
    }, // D5
    Instr {
        op: Op::Mov,
        mode: Mode::AbsYA,
        cycles: 6,
        taken_extra: 0,
    }, // D6
    Instr {
        op: Op::Mov,
        mode: Mode::IndDpYA,
        cycles: 7,
        taken_extra: 0,
    }, // D7
    Instr {
        op: Op::Mov,
        mode: Mode::DpXreg,
        cycles: 4,
        taken_extra: 0,
    }, // D8
    Instr {
        op: Op::Mov,
        mode: Mode::DpYX,
        cycles: 5,
        taken_extra: 0,
    }, // D9
    Instr {
        op: Op::Movw,
        mode: Mode::DpYa,
        cycles: 4,
        taken_extra: 0,
    }, // DA
    Instr {
        op: Op::Mov,
        mode: Mode::DpXY,
        cycles: 5,
        taken_extra: 0,
    }, // DB
    Instr {
        op: Op::Dec,
        mode: Mode::Y,
        cycles: 2,
        taken_extra: 0,
    }, // DC
    Instr {
        op: Op::Mov,
        mode: Mode::AY,
        cycles: 2,
        taken_extra: 0,
    }, // DD
    Instr {
        op: Op::Cbne,
        mode: Mode::DpXRel,
        cycles: 6,
        taken_extra: 2,
    }, // DE
    Instr {
        op: Op::Daa,
        mode: Mode::Acc,
        cycles: 3,
        taken_extra: 0,
    }, // DF
    Instr {
        op: Op::Clrv,
        mode: Mode::None,
        cycles: 2,
        taken_extra: 0,
    }, // E0
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // E1
    Instr {
        op: Op::Set1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // E2
    Instr {
        op: Op::Bbs,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // E3
    Instr {
        op: Op::Mov,
        mode: Mode::ADp,
        cycles: 3,
        taken_extra: 0,
    }, // E4
    Instr {
        op: Op::Mov,
        mode: Mode::AAbs,
        cycles: 4,
        taken_extra: 0,
    }, // E5
    Instr {
        op: Op::Mov,
        mode: Mode::AIndX,
        cycles: 3,
        taken_extra: 0,
    }, // E6
    Instr {
        op: Op::Mov,
        mode: Mode::AIndDpX,
        cycles: 6,
        taken_extra: 0,
    }, // E7
    Instr {
        op: Op::Mov,
        mode: Mode::AImm,
        cycles: 2,
        taken_extra: 0,
    }, // E8
    Instr {
        op: Op::Mov,
        mode: Mode::XAbs,
        cycles: 4,
        taken_extra: 0,
    }, // E9
    Instr {
        op: Op::Not1,
        mode: Mode::AbsBit,
        cycles: 5,
        taken_extra: 0,
    }, // EA
    Instr {
        op: Op::Mov,
        mode: Mode::YDp,
        cycles: 3,
        taken_extra: 0,
    }, // EB
    Instr {
        op: Op::Mov,
        mode: Mode::YAbs,
        cycles: 4,
        taken_extra: 0,
    }, // EC
    Instr {
        op: Op::Notc,
        mode: Mode::None,
        cycles: 3,
        taken_extra: 0,
    }, // ED
    Instr {
        op: Op::Pop,
        mode: Mode::Y,
        cycles: 4,
        taken_extra: 0,
    }, // EE
    Instr {
        op: Op::Sleep,
        mode: Mode::None,
        cycles: 3,
        taken_extra: 0,
    }, // EF
    Instr {
        op: Op::Beq,
        mode: Mode::Rel,
        cycles: 2,
        taken_extra: 2,
    }, // F0
    Instr {
        op: Op::Tcall,
        mode: Mode::None,
        cycles: 8,
        taken_extra: 0,
    }, // F1
    Instr {
        op: Op::Clr1,
        mode: Mode::Dp,
        cycles: 4,
        taken_extra: 0,
    }, // F2
    Instr {
        op: Op::Bbc,
        mode: Mode::DpRel,
        cycles: 5,
        taken_extra: 2,
    }, // F3
    Instr {
        op: Op::Mov,
        mode: Mode::ADpX,
        cycles: 4,
        taken_extra: 0,
    }, // F4
    Instr {
        op: Op::Mov,
        mode: Mode::AAbsX,
        cycles: 5,
        taken_extra: 0,
    }, // F5
    Instr {
        op: Op::Mov,
        mode: Mode::AAbsY,
        cycles: 5,
        taken_extra: 0,
    }, // F6
    Instr {
        op: Op::Mov,
        mode: Mode::AIndDpY,
        cycles: 6,
        taken_extra: 0,
    }, // F7
    Instr {
        op: Op::Mov,
        mode: Mode::XDp,
        cycles: 3,
        taken_extra: 0,
    }, // F8
    Instr {
        op: Op::Mov,
        mode: Mode::XDpY,
        cycles: 4,
        taken_extra: 0,
    }, // F9
    Instr {
        op: Op::Mov,
        mode: Mode::DpDp,
        cycles: 5,
        taken_extra: 0,
    }, // FA
    Instr {
        op: Op::Mov,
        mode: Mode::YDpX,
        cycles: 4,
        taken_extra: 0,
    }, // FB
    Instr {
        op: Op::Inc,
        mode: Mode::Y,
        cycles: 2,
        taken_extra: 0,
    }, // FC
    Instr {
        op: Op::Mov,
        mode: Mode::YA,
        cycles: 2,
        taken_extra: 0,
    }, // FD
    Instr {
        op: Op::Dbnz,
        mode: Mode::YRel,
        cycles: 4,
        taken_extra: 2,
    }, // FE
    Instr {
        op: Op::Stop,
        mode: Mode::None,
        cycles: 2,
        taken_extra: 0,
    }, // FF
];

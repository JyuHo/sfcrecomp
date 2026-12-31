#ifndef SFC_CPU_HELPERS_H
#define SFC_CPU_HELPERS_H

#include "sfc_abi.h"

#if defined(_MSC_VER)
#define SFC_INLINE static __inline
#define SFC_FORCE_INLINE static __forceinline
#elif defined(__GNUC__) || defined(__clang__)
#define SFC_INLINE static inline
#define SFC_FORCE_INLINE static inline __attribute__((always_inline))
#else
#define SFC_INLINE static inline
#define SFC_FORCE_INLINE static inline
#endif

#define SFC_FLAG_C 0x01u
#define SFC_FLAG_Z 0x02u
#define SFC_FLAG_I 0x04u
#define SFC_FLAG_D 0x08u
#define SFC_FLAG_X 0x10u
#define SFC_FLAG_M 0x20u
#define SFC_FLAG_V 0x40u
#define SFC_FLAG_N 0x80u

enum SfcOp {
    SFC_OP_BRK = 0, SFC_OP_COP, SFC_OP_WDM, SFC_OP_ORA, SFC_OP_AND, SFC_OP_EOR,
    SFC_OP_ADC, SFC_OP_SBC, SFC_OP_CMP, SFC_OP_LDA, SFC_OP_STA, SFC_OP_ASL,
    SFC_OP_ROL, SFC_OP_LSR, SFC_OP_ROR, SFC_OP_INC, SFC_OP_DEC, SFC_OP_INCA,
    SFC_OP_DECA, SFC_OP_BIT, SFC_OP_TSB, SFC_OP_TRB, SFC_OP_STZ, SFC_OP_LDX,
    SFC_OP_LDY, SFC_OP_STX, SFC_OP_STY, SFC_OP_CPX, SFC_OP_CPY, SFC_OP_BPL,
    SFC_OP_BMI, SFC_OP_BVC, SFC_OP_BVS, SFC_OP_BCC, SFC_OP_BCS, SFC_OP_BNE,
    SFC_OP_BEQ, SFC_OP_BRA, SFC_OP_BRL, SFC_OP_CLC, SFC_OP_SEC, SFC_OP_CLI,
    SFC_OP_SEI, SFC_OP_CLV, SFC_OP_CLD, SFC_OP_SED, SFC_OP_REP, SFC_OP_SEP,
    SFC_OP_NOP, SFC_OP_XBA, SFC_OP_XCE, SFC_OP_PHP, SFC_OP_PLP, SFC_OP_PHA,
    SFC_OP_PLA, SFC_OP_PHX, SFC_OP_PLX, SFC_OP_PHY, SFC_OP_PLY, SFC_OP_PHB,
    SFC_OP_PLB, SFC_OP_PHK, SFC_OP_PHD, SFC_OP_PLD, SFC_OP_PEA, SFC_OP_PEI,
    SFC_OP_PER, SFC_OP_JMP, SFC_OP_JML, SFC_OP_JSR, SFC_OP_JSL, SFC_OP_RTS,
    SFC_OP_RTL, SFC_OP_RTI, SFC_OP_JSRINDX, SFC_OP_WAI, SFC_OP_STP, SFC_OP_INX,
    SFC_OP_DEX, SFC_OP_INY, SFC_OP_DEY, SFC_OP_TCS, SFC_OP_TSC, SFC_OP_TCD,
    SFC_OP_TDC, SFC_OP_TAX, SFC_OP_TXA, SFC_OP_TAY, SFC_OP_TYA, SFC_OP_TSX,
    SFC_OP_TXS, SFC_OP_TXY, SFC_OP_TYX, SFC_OP_MVN, SFC_OP_MVP
};

enum SfcMode {
    SFC_MODE_IMP = 0, SFC_MODE_ACC, SFC_MODE_IMM, SFC_MODE_DP, SFC_MODE_DPX,
    SFC_MODE_DPY, SFC_MODE_DPS, SFC_MODE_DPIND, SFC_MODE_DPINDX,
    SFC_MODE_DPINDY, SFC_MODE_DPLONG, SFC_MODE_DPLONGY, SFC_MODE_DPSY,
    SFC_MODE_ABS, SFC_MODE_ABSX, SFC_MODE_ABSY, SFC_MODE_LONG, SFC_MODE_LONGX,
    SFC_MODE_REL8, SFC_MODE_REL16, SFC_MODE_BLOCK, SFC_MODE_SPECIAL
};

enum SfcKind { SFC_KIND_READ = 0, SFC_KIND_WRITE = 1, SFC_KIND_RMW = 2 };

/* ---------------------------------------------------------------- bus */

SFC_INLINE void sfc_finish_instr(SfcCpuState *c) {
    if (c->e) {
        c->s = (uint16_t)(0x0100u | (c->s & 0x00FFu));
        c->p = (uint8_t)(c->p | SFC_FLAG_M | SFC_FLAG_X);
        c->x = (uint16_t)(c->x & 0x00FFu);
        c->y = (uint16_t)(c->y & 0x00FFu);
    }
}

SFC_INLINE uint32_t sfc_pc_addr(const SfcCpuState *c) {
    return ((uint32_t)c->pbr << 16) | (uint32_t)c->pc;
}

SFC_INLINE uint32_t sfc_op_addr(const SfcCpuState *c) {
    return ((uint32_t)c->pbr << 16) | (uint32_t)(uint16_t)(c->pc - 1u);
}

SFC_INLINE uint8_t sfc_r_read(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr) {
    (void)c;
    return rt->read8(rt->ctx, addr & 0x00FFFFFFu);
}

SFC_INLINE void sfc_r_write(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr, uint8_t value) {
    (void)c;
    rt->write8(rt->ctx, addr & 0x00FFFFFFu, value);
}

SFC_INLINE void sfc_internal(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr) {
    rt->idle_cycle(rt->ctx, addr & 0x00FFFFFFu, 0u);
    (void)c;
}

SFC_INLINE void sfc_idle_or_read(SfcCpuState *c, SfcRuntimeApi *rt) {
    uint32_t addr = sfc_pc_addr(c);
    rt->idle_cycle(rt->ctx, addr & 0x00FFFFFFu, 1u);
}

SFC_INLINE uint8_t sfc_fetch_opcode(SfcCpuState *c, SfcRuntimeApi *rt) {
    uint32_t addr = sfc_pc_addr(c);
    uint8_t v = sfc_r_read(c, rt, addr);
    c->pc = (uint16_t)(c->pc + 1u);
    return v;
}

SFC_INLINE uint8_t sfc_fetch8(SfcCpuState *c, SfcRuntimeApi *rt) {
    return sfc_fetch_opcode(c, rt);
}

SFC_INLINE uint16_t sfc_fetch16(SfcCpuState *c, SfcRuntimeApi *rt) {
    uint16_t lo = sfc_fetch8(c, rt);
    uint16_t hi = sfc_fetch8(c, rt);
    return (uint16_t)(lo | (uint16_t)(hi << 8));
}

SFC_INLINE uint8_t sfc_data_read(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr) {
    return sfc_r_read(c, rt, addr & 0x00FFFFFFu);
}

SFC_INLINE void sfc_data_write(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr, uint8_t value) {
    sfc_r_write(c, rt, addr & 0x00FFFFFFu, value);
}

SFC_INLINE uint8_t sfc_data_read_bank0(SfcCpuState *c, SfcRuntimeApi *rt, uint16_t addr) {
    return sfc_data_read(c, rt, (uint32_t)addr);
}

/* ----------------------------------------------------------- flags */

SFC_INLINE void sfc_set_flag(SfcCpuState *c, uint8_t flag, int on) {
    if (on) {
        c->p = (uint8_t)(c->p | flag);
    } else {
        c->p = (uint8_t)(c->p & (uint8_t)~flag);
    }
}

SFC_INLINE int sfc_flag(const SfcCpuState *c, uint8_t flag) {
    return (c->p & flag) != 0u;
}

SFC_INLINE void sfc_set_nz8(SfcCpuState *c, uint8_t v) {
    c->p = (uint8_t)(c->p & (uint8_t)~(SFC_FLAG_N | SFC_FLAG_Z));
    if (v & 0x80u) {
        c->p = (uint8_t)(c->p | SFC_FLAG_N);
    }
    if (v == 0u) {
        c->p = (uint8_t)(c->p | SFC_FLAG_Z);
    }
}

SFC_INLINE void sfc_set_nz16(SfcCpuState *c, uint16_t v) {
    c->p = (uint8_t)(c->p & (uint8_t)~(SFC_FLAG_N | SFC_FLAG_Z));
    if (v & 0x8000u) {
        c->p = (uint8_t)(c->p | SFC_FLAG_N);
    }
    if (v == 0u) {
        c->p = (uint8_t)(c->p | SFC_FLAG_Z);
    }
}

SFC_INLINE void sfc_set_nz(SfcCpuState *c, uint16_t v, uint8_t width) {
    if (width == 2u) {
        sfc_set_nz16(c, v);
    } else {
        sfc_set_nz8(c, (uint8_t)v);
    }
}

SFC_INLINE int sfc_m16(const SfcCpuState *c) {
    return (c->p & SFC_FLAG_M) == 0u;
}

SFC_INLINE int sfc_x16(const SfcCpuState *c) {
    return (c->p & SFC_FLAG_X) == 0u;
}

SFC_INLINE uint8_t sfc_width_m(const SfcCpuState *c) {
    return sfc_m16(c) ? 2u : 1u;
}

SFC_INLINE uint8_t sfc_width_x(const SfcCpuState *c) {
    return sfc_x16(c) ? 2u : 1u;
}

SFC_INLINE uint8_t sfc_width_for(const SfcCpuState *c, int op) {
    switch (op) {
        case SFC_OP_LDX:
        case SFC_OP_LDY:
        case SFC_OP_STX:
        case SFC_OP_STY:
        case SFC_OP_CPX:
        case SFC_OP_CPY:
            return sfc_width_x(c);
        default:
            return sfc_width_m(c);
    }
}

SFC_INLINE uint16_t sfc_index_x(const SfcCpuState *c) {
    return sfc_x16(c) ? c->x : (uint16_t)(c->x & 0x00FFu);
}

SFC_INLINE uint16_t sfc_index_y(const SfcCpuState *c) {
    return sfc_x16(c) ? c->y : (uint16_t)(c->y & 0x00FFu);
}

SFC_INLINE uint16_t sfc_a_value(const SfcCpuState *c, uint8_t width) {
    return width == 2u ? c->a : (uint16_t)(c->a & 0x00FFu);
}

SFC_INLINE void sfc_write_a(SfcCpuState *c, uint16_t value, uint8_t width) {
    if (width == 2u) {
        c->a = value;
    } else {
        c->a = (uint16_t)((c->a & 0xFF00u) | (value & 0x00FFu));
    }
}

SFC_INLINE void sfc_write_x(SfcCpuState *c, uint16_t value, uint8_t width) {
    c->x = (width == 2u) ? value : (uint16_t)(value & 0x00FFu);
}

SFC_INLINE void sfc_write_y(SfcCpuState *c, uint16_t value, uint8_t width) {
    c->y = (width == 2u) ? value : (uint16_t)(value & 0x00FFu);
}

SFC_INLINE void sfc_apply_pull_p(SfcCpuState *c, uint8_t value) {
    c->p = value;
    if (c->e) {
        c->p = (uint8_t)(c->p | SFC_FLAG_M | SFC_FLAG_X);
    }
    if (c->p & SFC_FLAG_X) {
        c->x = (uint16_t)(c->x & 0x00FFu);
        c->y = (uint16_t)(c->y & 0x00FFu);
    }
}

SFC_INLINE int sfc_dl_nonzero(const SfcCpuState *c) {
    return (c->d & 0x00FFu) != 0u;
}

/* ------------------------------------------------------- adressage */

SFC_INLINE uint32_t sfc_next_data_addr(uint32_t addr, uint8_t wrap16) {
    if (wrap16) {
        return (addr & 0x00FF0000u) | (uint32_t)(uint16_t)((uint16_t)addr + 1u);
    }
    return (addr + 1u) & 0x00FFFFFFu;
}

SFC_INLINE uint8_t sfc_read_width(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr,
                                 uint8_t width, uint8_t wrap16) {
    uint16_t lo = sfc_data_read(c, rt, addr);
    if (width == 2u) {
        uint16_t hi = sfc_data_read(c, rt, sfc_next_data_addr(addr, wrap16));
        return (uint8_t)(lo | (uint16_t)(hi << 8));
    }
    return (uint8_t)lo;
}

SFC_INLINE uint16_t sfc_read_width16(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr,
                                    uint8_t width, uint8_t wrap16) {
    uint16_t lo = sfc_data_read(c, rt, addr);
    if (width == 2u) {
        uint16_t hi = sfc_data_read(c, rt, sfc_next_data_addr(addr, wrap16));
        return (uint16_t)(lo | (uint16_t)(hi << 8));
    }
    return lo;
}

SFC_INLINE void sfc_write_width(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr,
                                uint16_t value, uint8_t width, uint8_t wrap16) {
    sfc_data_write(c, rt, addr, (uint8_t)value);
    if (width == 2u) {
        sfc_data_write(c, rt, sfc_next_data_addr(addr, wrap16), (uint8_t)(value >> 8));
    }
}

SFC_INLINE void sfc_write_width_rmw(SfcCpuState *c, SfcRuntimeApi *rt, uint32_t addr,
                                   uint16_t value, uint8_t width, uint8_t wrap16) {
    if (width == 2u) {
        sfc_data_write(c, rt, sfc_next_data_addr(addr, wrap16), (uint8_t)(value >> 8));
    }
    sfc_data_write(c, rt, addr, (uint8_t)value);
}

SFC_INLINE void sfc_push8_stack(SfcCpuState *c, SfcRuntimeApi *rt, uint8_t value) {
    sfc_data_write(c, rt, (uint32_t)c->s, value);
    if (c->e) {
        c->s = (uint16_t)(0x0100u | (uint16_t)((c->s - 1u) & 0x00FFu));
    } else {
        c->s = (uint16_t)(c->s - 1u);
    }
}

SFC_INLINE uint8_t sfc_pull8_stack(SfcCpuState *c, SfcRuntimeApi *rt) {
    if (c->e) {
        c->s = (uint16_t)(0x0100u | (uint16_t)((c->s + 1u) & 0x00FFu));
    } else {
        c->s = (uint16_t)(c->s + 1u);
    }
    return sfc_data_read(c, rt, (uint32_t)c->s);
}

SFC_INLINE void sfc_push8_plain(SfcCpuState *c, SfcRuntimeApi *rt, uint8_t value) {
    sfc_data_write(c, rt, (uint32_t)c->s, value);
    c->s = (uint16_t)(c->s - 1u);
}

SFC_INLINE void sfc_push16_plain(SfcCpuState *c, SfcRuntimeApi *rt, uint16_t value) {
    sfc_push8_plain(c, rt, (uint8_t)(value >> 8));
    sfc_push8_plain(c, rt, (uint8_t)value);
}

SFC_INLINE uint16_t sfc_pull16_plain(SfcCpuState *c, SfcRuntimeApi *rt) {
    c->s = (uint16_t)(c->s + 1u);
    uint16_t lo = sfc_data_read(c, rt, (uint32_t)c->s);
    c->s = (uint16_t)(c->s + 1u);
    uint16_t hi = sfc_data_read(c, rt, (uint32_t)c->s);
    return (uint16_t)(lo | (uint16_t)(hi << 8));
}

SFC_INLINE uint8_t sfc_pull8_plain(SfcCpuState *c, SfcRuntimeApi *rt) {
    c->s = (uint16_t)(c->s + 1u);
    return sfc_data_read(c, rt, (uint32_t)c->s);
}

SFC_INLINE uint16_t sfc_direct_indexed_addr(const SfcCpuState *c, uint8_t off, uint16_t idx) {
    if (c->e && !sfc_dl_nonzero(c)) {
        return (uint16_t)((c->d & 0xFF00u) |
                          (uint16_t)((uint16_t)((uint16_t)off + idx) & 0x00FFu));
    }
    return (uint16_t)(c->d + (uint16_t)off + idx);
}

SFC_INLINE uint16_t sfc_dp_ptr_addr(const SfcCpuState *c, uint16_t base, uint16_t delta) {
    if (c->e && !sfc_dl_nonzero(c)) {
        return (uint16_t)((base & 0xFF00u) | (uint16_t)((uint8_t)base + (uint8_t)delta));
    }
    return (uint16_t)(base + delta);
}

SFC_INLINE uint16_t sfc_fetch_imm(SfcCpuState *c, SfcRuntimeApi *rt, uint8_t width) {
    if (width == 2u) {
        return sfc_fetch16(c, rt);
    }
    return (uint16_t)sfc_fetch8(c, rt);
}

SFC_INLINE uint32_t sfc_resolve_ea(SfcCpuState *c, SfcRuntimeApi *rt, int mode,
                                  int kind, uint8_t *wrap16) {
    *wrap16 = (mode == SFC_MODE_DP || mode == SFC_MODE_DPX ||
               mode == SFC_MODE_DPY || mode == SFC_MODE_DPS) ? 1u : 0u;
    switch (mode) {
        case SFC_MODE_DP: {
            uint8_t off = sfc_fetch8(c, rt);
            if (sfc_dl_nonzero(c)) {
                sfc_internal(c, rt, sfc_op_addr(c));
            }
            return (uint32_t)(uint16_t)(c->d + (uint16_t)off);
        }
        case SFC_MODE_DPX:
        case SFC_MODE_DPY: {
            uint8_t off = sfc_fetch8(c, rt);
            if (sfc_dl_nonzero(c)) {
                sfc_internal(c, rt, sfc_op_addr(c));
            }
            sfc_internal(c, rt, sfc_op_addr(c));
            uint16_t idx = (mode == SFC_MODE_DPX) ? sfc_index_x(c) : sfc_index_y(c);
            return (uint32_t)sfc_direct_indexed_addr(c, off, idx);
        }
        case SFC_MODE_DPS: {
            uint8_t off = sfc_fetch8(c, rt);
            sfc_internal(c, rt, sfc_op_addr(c));
            return (uint32_t)(uint16_t)(c->s + (uint16_t)off);
        }
        case SFC_MODE_DPIND: {
            uint8_t off = sfc_fetch8(c, rt);
            if (sfc_dl_nonzero(c)) {
                sfc_internal(c, rt, sfc_op_addr(c));
            }
            uint16_t ptr_addr = (uint16_t)(c->d + (uint16_t)off);
            uint32_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
            uint32_t hi = sfc_data_read_bank0(c, rt, sfc_dp_ptr_addr(c, ptr_addr, 1u));
            return ((uint32_t)c->dbr << 16) | (hi << 8) | lo;
        }
        case SFC_MODE_DPINDX: {
            uint8_t off = sfc_fetch8(c, rt);
            if (sfc_dl_nonzero(c)) {
                sfc_internal(c, rt, sfc_op_addr(c));
            }
            sfc_internal(c, rt, sfc_op_addr(c));
            uint16_t ptr_addr = sfc_direct_indexed_addr(c, off, sfc_index_x(c));
            uint32_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
            uint32_t hi = sfc_data_read_bank0(c, rt, sfc_dp_ptr_addr(c, ptr_addr, 1u));
            return ((uint32_t)c->dbr << 16) | (hi << 8) | lo;
        }
        case SFC_MODE_DPINDY: {
            uint8_t off = sfc_fetch8(c, rt);
            if (sfc_dl_nonzero(c)) {
                sfc_internal(c, rt, sfc_op_addr(c));
            }
            uint16_t ptr_addr = (uint16_t)(c->d + (uint16_t)off);
            uint16_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
            uint16_t hi = sfc_data_read_bank0(c, rt, sfc_dp_ptr_addr(c, ptr_addr, 1u));
            uint16_t ptr = (uint16_t)(lo | (uint16_t)(hi << 8));
            uint32_t idx = (uint32_t)sfc_index_y(c);
            uint32_t sum = (uint32_t)ptr + idx;
            int crosses = ((ptr >> 8) & 0xFFu) != ((sum >> 8) & 0xFFu);
            if (kind != SFC_KIND_READ || sfc_x16(c) || crosses) {
                uint32_t fix = ((uint32_t)c->dbr << 16) |
                               ((uint32_t)(ptr & 0xFF00u)) | (sum & 0x00FFu);
                sfc_internal(c, rt, fix);
            }
            return (((uint32_t)c->dbr << 16) + sum) & 0x00FFFFFFu;
        }
        case SFC_MODE_DPLONG: {
            uint8_t off = sfc_fetch8(c, rt);
            if (sfc_dl_nonzero(c)) {
                sfc_internal(c, rt, sfc_op_addr(c));
            }
            uint16_t ptr_addr = (uint16_t)(c->d + (uint16_t)off);
            uint32_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
            uint32_t hi = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 1u));
            uint32_t bank = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 2u));
            return (bank << 16) | (hi << 8) | lo;
        }
        case SFC_MODE_DPLONGY: {
            uint8_t off = sfc_fetch8(c, rt);
            if (sfc_dl_nonzero(c)) {
                sfc_internal(c, rt, sfc_op_addr(c));
            }
            uint16_t ptr_addr = (uint16_t)(c->d + (uint16_t)off);
            uint32_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
            uint32_t hi = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 1u));
            uint32_t bank = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 2u));
            uint32_t ptr24 = (bank << 16) | (hi << 8) | lo;
            return (ptr24 + (uint32_t)sfc_index_y(c)) & 0x00FFFFFFu;
        }
        case SFC_MODE_DPSY: {
            uint8_t off = sfc_fetch8(c, rt);
            sfc_internal(c, rt, sfc_op_addr(c));
            uint16_t ptr_addr = (uint16_t)(c->s + (uint16_t)off);
            uint16_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
            uint16_t hi = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 1u));
            sfc_internal(c, rt, (uint32_t)(uint16_t)(ptr_addr + 1u));
            uint16_t ptr = (uint16_t)(lo | (uint16_t)(hi << 8));
            uint32_t sum = (uint32_t)ptr + (uint32_t)sfc_index_y(c);
            return (((uint32_t)c->dbr << 16) + sum) & 0x00FFFFFFu;
        }
        case SFC_MODE_ABS: {
            uint32_t base = sfc_fetch16(c, rt);
            return ((uint32_t)c->dbr << 16) | base;
        }
        case SFC_MODE_ABSX:
        case SFC_MODE_ABSY: {
            uint16_t base = sfc_fetch16(c, rt);
            uint16_t idx = (mode == SFC_MODE_ABSX) ? sfc_index_x(c) : sfc_index_y(c);
            uint32_t sum = (uint32_t)base + (uint32_t)idx;
            int crosses = ((base >> 8) & 0xFFu) != ((sum >> 8) & 0xFFu);
            if (kind != SFC_KIND_READ || sfc_x16(c) || crosses) {
                uint32_t fix = ((uint32_t)c->dbr << 16) |
                               ((uint32_t)(base & 0xFF00u)) | (sum & 0x00FFu);
                sfc_internal(c, rt, fix);
            }
            return (((uint32_t)c->dbr << 16) + sum) & 0x00FFFFFFu;
        }
        case SFC_MODE_LONG: {
            uint32_t lo = sfc_fetch8(c, rt);
            uint32_t hi = sfc_fetch8(c, rt);
            uint32_t bank = sfc_fetch8(c, rt);
            return (bank << 16) | (hi << 8) | lo;
        }
        case SFC_MODE_LONGX: {
            uint32_t lo = sfc_fetch8(c, rt);
            uint32_t hi = sfc_fetch8(c, rt);
            uint32_t bank = sfc_fetch8(c, rt);
            uint32_t base = (bank << 16) | (hi << 8) | lo;
            return (base + (uint32_t)sfc_index_x(c)) & 0x00FFFFFFu;
        }
        default:
            return 0u;
    }
}

/* ------------------------------------------------------- arithmétique */

typedef struct SfcAluResult {
    uint16_t res;
    uint8_t carry;
    uint8_t overflow;
} SfcAluResult;

SFC_INLINE SfcAluResult sfc_binary_adc(uint16_t a, uint16_t b, uint8_t c, int wide) {
    SfcAluResult out;
    if (wide) {
        uint32_t sum = (uint32_t)a + (uint32_t)b + (uint32_t)c;
        uint16_t res = (uint16_t)(sum & 0xFFFFu);
        out.res = res;
        out.carry = sum > 0xFFFFu ? 1u : 0u;
        out.overflow = (uint8_t)((((uint16_t)(a ^ res)) & ((uint16_t)(b ^ res)) & 0x8000u) != 0u);
    } else {
        uint16_t aa = (uint16_t)(a & 0xFFu);
        uint16_t bb = (uint16_t)(b & 0xFFu);
        uint32_t sum = (uint32_t)aa + (uint32_t)bb + (uint32_t)c;
        uint16_t res = (uint16_t)(sum & 0xFFu);
        out.res = res;
        out.carry = sum > 0xFFu ? 1u : 0u;
        out.overflow = (uint8_t)((((uint16_t)(aa ^ res)) & ((uint16_t)(bb ^ res)) & 0x80u) != 0u);
    }
    return out;
}

SFC_INLINE SfcAluResult sfc_binary_sbc(uint16_t a, uint16_t b, uint8_t c, int wide) {
    SfcAluResult out;
    int32_t borrow = 1 - (int32_t)(c & 1u);
    if (wide) {
        int32_t diff = (int32_t)a - (int32_t)b - borrow;
        uint16_t res = (uint16_t)((uint32_t)diff & 0xFFFFu);
        out.res = res;
        out.carry = diff >= 0 ? 1u : 0u;
        out.overflow = (uint8_t)((((uint16_t)(a ^ b)) & ((uint16_t)(a ^ res)) & 0x8000u) != 0u);
    } else {
        uint16_t aa = (uint16_t)(a & 0xFFu);
        uint16_t bb = (uint16_t)(b & 0xFFu);
        int32_t diff = (int32_t)aa - (int32_t)bb - borrow;
        uint16_t res = (uint16_t)((uint32_t)diff & 0xFFu);
        out.res = res;
        out.carry = diff >= 0 ? 1u : 0u;
        out.overflow = (uint8_t)((((uint16_t)(aa ^ bb)) & ((uint16_t)(aa ^ res)) & 0x80u) != 0u);
    }
    return out;
}

SFC_INLINE SfcAluResult sfc_decimal_adc(uint16_t a, uint16_t b, uint8_t c, int nibbles) {
    int shift = 4 * (nibbles - 1);
    uint32_t mask = (nibbles == 4) ? 0xFFFFu : 0x00FFu;
    uint32_t sign = 1u << (4 * nibbles - 1);
    uint32_t hi_mask = mask & (0x000Fu << shift);
    uint32_t res = 0;
    uint8_t carry = (uint8_t)(c & 1u);
    uint8_t v = 0;
    for (int i = 0; i < nibbles; i++) {
        uint8_t da = (uint8_t)((a >> (4 * i)) & 0xFu);
        uint8_t db = (uint8_t)((b >> (4 * i)) & 0xFu);
        uint8_t t = (uint8_t)(da + db + carry);
        int adj = t > 9u;
        if (i == nibbles - 1) {
            uint32_t s_hi = (((uint32_t)a & hi_mask) + ((uint32_t)b & hi_mask) +
                             ((uint32_t)carry << shift)) & mask;
            v = (uint8_t)((((((uint32_t)a & hi_mask) ^ s_hi) &
                            (((uint32_t)b & hi_mask) ^ s_hi)) & sign) != 0u);
        }
        uint8_t out = adj ? (uint8_t)(t + 6u) : t;
        res |= (uint32_t)(out & 0xFu) << (4 * i);
        carry = adj ? 1u : 0u;
    }
    SfcAluResult out;
    out.res = (uint16_t)res;
    out.carry = carry;
    out.overflow = v;
    return out;
}

SFC_INLINE SfcAluResult sfc_decimal_sbc(uint16_t a, uint16_t b, uint8_t c, int nibbles) {
    int shift = 4 * (nibbles - 1);
    uint32_t mask = (nibbles == 4) ? 0xFFFFu : 0x00FFu;
    uint32_t sign = 1u << (4 * nibbles - 1);
    uint32_t hi_mask = mask & (0x000Fu << shift);
    uint32_t res = 0;
    int borrow = 1 - (int)(c & 1u);
    uint8_t v = 0;
    for (int i = 0; i < nibbles; i++) {
        int da = (int)((a >> (4 * i)) & 0xFu);
        int db = (int)((b >> (4 * i)) & 0xFu);
        int t = da - db - borrow;
        int adj = t < 0;
        if (i == nibbles - 1) {
            uint32_t ahi = (uint32_t)a & hi_mask;
            uint32_t bhi = (uint32_t)b & hi_mask;
            uint32_t s_hi = (ahi - bhi - ((uint32_t)borrow << shift)) & mask;
            v = (uint8_t)((((ahi ^ bhi) & (ahi ^ s_hi)) & sign) != 0u);
        }
        int out = adj ? (t - 6) : t;
        res |= ((uint32_t)((uint8_t)out & 0xFu)) << (4 * i);
        borrow = adj ? 1 : 0;
    }
    SfcAluResult out;
    out.res = (uint16_t)res;
    out.carry = borrow == 0 ? 1u : 0u;
    out.overflow = v;
    return out;
}

SFC_INLINE void sfc_exec_cmp(SfcCpuState *c, uint16_t reg, uint16_t val, uint8_t width) {
    uint32_t mask = (width == 2u) ? 0xFFFFu : 0xFFu;
    uint32_t sign = (width == 2u) ? 0x8000u : 0x80u;
    uint32_t diff = ((uint32_t)reg - (uint32_t)val) & mask;
    sfc_set_flag(c, SFC_FLAG_C, reg >= val);
    sfc_set_flag(c, SFC_FLAG_N, (diff & sign) != 0u);
    sfc_set_flag(c, SFC_FLAG_Z, diff == 0u);
}

SFC_INLINE void sfc_exec_adc(SfcCpuState *c, uint16_t val, uint8_t width) {
    uint16_t a = sfc_a_value(c, width);
    uint8_t carry_in = sfc_flag(c, SFC_FLAG_C) ? 1u : 0u;
    int dec = sfc_flag(c, SFC_FLAG_D);
    SfcAluResult r;
    if (width == 2u) {
        r = dec ? sfc_decimal_adc(a, val, carry_in, 4)
                : sfc_binary_adc(a, val, carry_in, 1);
    } else if (dec) {
        r = sfc_decimal_adc((uint16_t)(a & 0xFFu), (uint16_t)(val & 0xFFu), carry_in, 2);
    } else {
        r = sfc_binary_adc((uint16_t)(a & 0xFFu), (uint16_t)(val & 0xFFu), carry_in, 0);
    }
    uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
    uint16_t res = (uint16_t)(r.res & mask);
    sfc_write_a(c, res, width);
    sfc_set_nz(c, res, width);
    sfc_set_flag(c, SFC_FLAG_C, r.carry != 0u);
    sfc_set_flag(c, SFC_FLAG_V, r.overflow != 0u);
}

SFC_INLINE void sfc_exec_sbc(SfcCpuState *c, uint16_t val, uint8_t width) {
    uint16_t a = sfc_a_value(c, width);
    uint8_t carry_in = sfc_flag(c, SFC_FLAG_C) ? 1u : 0u;
    int dec = sfc_flag(c, SFC_FLAG_D);
    SfcAluResult r;
    if (width == 2u) {
        r = dec ? sfc_decimal_sbc(a, val, carry_in, 4)
                : sfc_binary_sbc(a, val, carry_in, 1);
    } else if (dec) {
        r = sfc_decimal_sbc((uint16_t)(a & 0xFFu), (uint16_t)(val & 0xFFu), carry_in, 2);
    } else {
        r = sfc_binary_sbc((uint16_t)(a & 0xFFu), (uint16_t)(val & 0xFFu), carry_in, 0);
    }
    uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
    uint16_t res = (uint16_t)(r.res & mask);
    sfc_write_a(c, res, width);
    sfc_set_nz(c, res, width);
    sfc_set_flag(c, SFC_FLAG_C, r.carry != 0u);
    sfc_set_flag(c, SFC_FLAG_V, r.overflow != 0u);
}

/* ------------------------------------------------------ instructions */

SFC_FORCE_INLINE void sfc_exec_readop(SfcCpuState *c, SfcRuntimeApi *rt, int op, int mode) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t width = sfc_width_for(c, op);
    if (op == SFC_OP_BIT && mode == SFC_MODE_IMM) {
        uint16_t imm = sfc_fetch_imm(c, rt, width);
        uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
        uint16_t z = (uint16_t)((c->a & imm) & mask);
        sfc_set_flag(c, SFC_FLAG_Z, z == 0u);
        return;
    }
    uint16_t val;
    if (mode == SFC_MODE_IMM) {
        val = sfc_fetch_imm(c, rt, width);
    } else {
        uint8_t wrap16 = 0;
        uint32_t addr = sfc_resolve_ea(c, rt, mode, SFC_KIND_READ, &wrap16);
        val = sfc_read_width16(c, rt, addr, width, wrap16);
    }
    uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
    val = (uint16_t)(val & mask);
    switch (op) {
        case SFC_OP_LDA:
            sfc_write_a(c, val, width);
            sfc_set_nz(c, val, width);
            break;
        case SFC_OP_LDX: {
            uint16_t v = (width == 2u) ? val : (uint16_t)(val & 0x00FFu);
            sfc_write_x(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_LDY: {
            uint16_t v = (width == 2u) ? val : (uint16_t)(val & 0x00FFu);
            sfc_write_y(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_ORA: {
            uint16_t a = (uint16_t)(sfc_a_value(c, width) | val);
            sfc_write_a(c, a, width);
            sfc_set_nz(c, a, width);
            break;
        }
        case SFC_OP_AND: {
            uint16_t a = (uint16_t)(sfc_a_value(c, width) & val);
            sfc_write_a(c, a, width);
            sfc_set_nz(c, a, width);
            break;
        }
        case SFC_OP_EOR: {
            uint16_t a = (uint16_t)(sfc_a_value(c, width) ^ val);
            sfc_write_a(c, a, width);
            sfc_set_nz(c, a, width);
            break;
        }
        case SFC_OP_ADC:
            sfc_exec_adc(c, val, width);
            break;
        case SFC_OP_SBC:
            sfc_exec_sbc(c, val, width);
            break;
        case SFC_OP_CMP:
            sfc_exec_cmp(c, sfc_a_value(c, width), val, width);
            break;
        case SFC_OP_CPX: {
            uint16_t reg = (width == 2u) ? c->x : (uint16_t)(c->x & 0x00FFu);
            sfc_exec_cmp(c, reg, val, width);
            break;
        }
        case SFC_OP_CPY: {
            uint16_t reg = (width == 2u) ? c->y : (uint16_t)(c->y & 0x00FFu);
            sfc_exec_cmp(c, reg, val, width);
            break;
        }
        case SFC_OP_BIT:
            if (width == 2u) {
                sfc_set_flag(c, SFC_FLAG_N, (val & 0x8000u) != 0u);
                sfc_set_flag(c, SFC_FLAG_V, (val & 0x4000u) != 0u);
                sfc_set_flag(c, SFC_FLAG_Z, (c->a & val) == 0u);
            } else {
                uint8_t b = (uint8_t)val;
                sfc_set_flag(c, SFC_FLAG_N, (b & 0x80u) != 0u);
                sfc_set_flag(c, SFC_FLAG_V, (b & 0x40u) != 0u);
                sfc_set_flag(c, SFC_FLAG_Z,
                             (uint16_t)((uint16_t)(c->a & 0x00FFu) & (uint16_t)b) == 0u);
            }
            break;
        default:
            break;
    }
}

SFC_FORCE_INLINE void sfc_exec_store(SfcCpuState *c, SfcRuntimeApi *rt, int op, int mode) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t width = sfc_width_for(c, op);
    uint8_t wrap16 = 0;
    uint32_t addr = sfc_resolve_ea(c, rt, mode, SFC_KIND_WRITE, &wrap16);
    uint16_t value;
    switch (op) {
        case SFC_OP_STA:
            value = sfc_a_value(c, width);
            break;
        case SFC_OP_STX:
            value = (width == 2u) ? c->x : (uint16_t)(c->x & 0x00FFu);
            break;
        case SFC_OP_STY:
            value = (width == 2u) ? c->y : (uint16_t)(c->y & 0x00FFu);
            break;
        case SFC_OP_STZ:
            value = 0u;
            break;
        default:
            value = 0u;
            break;
    }
    sfc_write_width(c, rt, addr, value, width, wrap16);
}

SFC_FORCE_INLINE void sfc_exec_rmw(SfcCpuState *c, SfcRuntimeApi *rt, int op, int mode) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t width = sfc_width_m(c);
    uint8_t wrap16 = 0;
    uint32_t addr = sfc_resolve_ea(c, rt, mode, SFC_KIND_RMW, &wrap16);
    uint16_t old = sfc_read_width16(c, rt, addr, width, wrap16);
    uint32_t last_addr = (width == 2u) ? sfc_next_data_addr(addr, wrap16) : addr;
    /* Cycle intermédiaire (trace dummy write en émulation ; bus: cycle idle). */
    sfc_internal(c, rt, last_addr);
    uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
    uint16_t next = 0;
    switch (op) {
        case SFC_OP_ASL:
            sfc_set_flag(c, SFC_FLAG_C, (old & (mask ^ (mask >> 1))) != 0u);
            next = (uint16_t)((old << 1) & mask);
            sfc_set_nz(c, next, width);
            break;
        case SFC_OP_LSR:
            sfc_set_flag(c, SFC_FLAG_C, (old & 1u) != 0u);
            next = (uint16_t)(old >> 1);
            sfc_set_nz(c, next, width);
            break;
        case SFC_OP_ROL: {
            uint16_t c_in = sfc_flag(c, SFC_FLAG_C) ? 1u : 0u;
            sfc_set_flag(c, SFC_FLAG_C, (old & (mask ^ (mask >> 1))) != 0u);
            next = (uint16_t)(((old << 1) | c_in) & mask);
            sfc_set_nz(c, next, width);
            break;
        }
        case SFC_OP_ROR: {
            uint16_t c_in = sfc_flag(c, SFC_FLAG_C) ? 1u : 0u;
            uint16_t high_bit = (width == 2u) ? 0x8000u : 0x0080u;
            sfc_set_flag(c, SFC_FLAG_C, (old & 1u) != 0u);
            next = (uint16_t)(((old >> 1) | (uint16_t)(c_in * high_bit)) & mask);
            sfc_set_nz(c, next, width);
            break;
        }
        case SFC_OP_INC:
            next = (uint16_t)((old + 1u) & mask);
            sfc_set_nz(c, next, width);
            break;
        case SFC_OP_DEC:
            next = (uint16_t)((old - 1u) & mask);
            sfc_set_nz(c, next, width);
            break;
        case SFC_OP_TSB: {
            uint16_t a = (uint16_t)(sfc_a_value(c, width) & mask);
            sfc_set_flag(c, SFC_FLAG_Z, (a & old) == 0u);
            next = (uint16_t)(old | a);
            break;
        }
        case SFC_OP_TRB: {
            uint16_t a = (uint16_t)(sfc_a_value(c, width) & mask);
            sfc_set_flag(c, SFC_FLAG_Z, (a & old) == 0u);
            next = (uint16_t)((old & (uint16_t)~a) & mask);
            break;
        }
        default:
            break;
    }
    sfc_write_width_rmw(c, rt, addr, next, width, wrap16);
}

SFC_FORCE_INLINE void sfc_exec_acc(SfcCpuState *c, SfcRuntimeApi *rt, int op) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t width = sfc_width_m(c);
    sfc_idle_or_read(c, rt);
    uint16_t old = sfc_a_value(c, width);
    uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
    uint16_t next = 0;
    switch (op) {
        case SFC_OP_ASL:
            sfc_set_flag(c, SFC_FLAG_C, (old & (mask ^ (mask >> 1))) != 0u);
            next = (uint16_t)((old << 1) & mask);
            sfc_set_nz(c, next, width);
            break;
        case SFC_OP_LSR:
            sfc_set_flag(c, SFC_FLAG_C, (old & 1u) != 0u);
            next = (uint16_t)(old >> 1);
            sfc_set_nz(c, next, width);
            break;
        case SFC_OP_ROL: {
            uint16_t c_in = sfc_flag(c, SFC_FLAG_C) ? 1u : 0u;
            sfc_set_flag(c, SFC_FLAG_C, (old & (mask ^ (mask >> 1))) != 0u);
            next = (uint16_t)(((old << 1) | c_in) & mask);
            sfc_set_nz(c, next, width);
            break;
        }
        case SFC_OP_ROR: {
            uint16_t c_in = sfc_flag(c, SFC_FLAG_C) ? 1u : 0u;
            uint16_t high_bit = (width == 2u) ? 0x8000u : 0x0080u;
            sfc_set_flag(c, SFC_FLAG_C, (old & 1u) != 0u);
            next = (uint16_t)(((old >> 1) | (uint16_t)(c_in * high_bit)) & mask);
            sfc_set_nz(c, next, width);
            break;
        }
        case SFC_OP_INC:
            next = (uint16_t)((old + 1u) & mask);
            sfc_set_nz(c, next, width);
            break;
        case SFC_OP_DEC:
            next = (uint16_t)((old - 1u) & mask);
            sfc_set_nz(c, next, width);
            break;
        default:
            break;
    }
    sfc_write_a(c, next, width);
}

SFC_FORCE_INLINE void sfc_exec_incdec_a(SfcCpuState *c, SfcRuntimeApi *rt, int op) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t width = sfc_width_m(c);
    sfc_idle_or_read(c, rt);
    uint16_t old = sfc_a_value(c, width);
    uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
    uint16_t res = (op == SFC_OP_INCA) ? (uint16_t)((old + 1u) & mask)
                                       : (uint16_t)((old - 1u) & mask);
    sfc_write_a(c, res, width);
    sfc_set_nz(c, res, width);
}

SFC_INLINE int sfc_branch_condition(const SfcCpuState *c, int op) {
    switch (op) {
        case SFC_OP_BPL: return !sfc_flag(c, SFC_FLAG_N);
        case SFC_OP_BMI: return sfc_flag(c, SFC_FLAG_N);
        case SFC_OP_BVC: return !sfc_flag(c, SFC_FLAG_V);
        case SFC_OP_BVS: return sfc_flag(c, SFC_FLAG_V);
        case SFC_OP_BCC: return !sfc_flag(c, SFC_FLAG_C);
        case SFC_OP_BCS: return sfc_flag(c, SFC_FLAG_C);
        case SFC_OP_BNE: return !sfc_flag(c, SFC_FLAG_Z);
        case SFC_OP_BEQ: return sfc_flag(c, SFC_FLAG_Z);
        default: return 0;
    }
}

SFC_FORCE_INLINE void sfc_exec_branch(SfcCpuState *c, SfcRuntimeApi *rt, int op) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t rel = sfc_fetch8(c, rt);
    if (!sfc_branch_condition(c, op)) {
        return;
    }
    uint32_t operand_addr = sfc_op_addr(c);
    sfc_internal(c, rt, operand_addr);
    uint16_t next = c->pc;
    uint16_t target = (uint16_t)(next + (uint16_t)(int16_t)(int8_t)rel);
    if (c->e && ((next & 0xFF00u) != (target & 0xFF00u))) {
        sfc_internal(c, rt, operand_addr);
    }
    c->pc = target;
}

SFC_INLINE void sfc_exec_bra(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t rel = sfc_fetch8(c, rt);
    uint32_t operand_addr = sfc_op_addr(c);
    sfc_internal(c, rt, operand_addr);
    uint16_t next = c->pc;
    uint16_t target = (uint16_t)(next + (uint16_t)(int16_t)(int8_t)rel);
    if (c->e && ((next & 0xFF00u) != (target & 0xFF00u))) {
        sfc_internal(c, rt, operand_addr);
    }
    c->pc = target;
}

SFC_INLINE void sfc_exec_brl(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint16_t rel = sfc_fetch16(c, rt);
    uint32_t operand_addr = sfc_op_addr(c);
    sfc_internal(c, rt, operand_addr);
    c->pc = (uint16_t)(c->pc + rel);
}

SFC_FORCE_INLINE void sfc_exec_implied(SfcCpuState *c, SfcRuntimeApi *rt, int op) {
    (void)sfc_fetch_opcode(c, rt);
    int impl_ior = 0;
    switch (op) {
        case SFC_OP_NOP: case SFC_OP_TCS: case SFC_OP_TCD: case SFC_OP_TXS:
        case SFC_OP_CLC: case SFC_OP_SEC: case SFC_OP_CLI: case SFC_OP_SEI:
        case SFC_OP_CLV: case SFC_OP_CLD: case SFC_OP_SED: case SFC_OP_TSC:
        case SFC_OP_TDC: case SFC_OP_TAX: case SFC_OP_TAY: case SFC_OP_TXA:
        case SFC_OP_TYA: case SFC_OP_TSX: case SFC_OP_TXY: case SFC_OP_TYX:
        case SFC_OP_INX: case SFC_OP_DEX: case SFC_OP_INY: case SFC_OP_DEY:
        case SFC_OP_XCE:
            impl_ior = 1;
            break;
        default:
            break;
    }
    if (impl_ior) {
        sfc_idle_or_read(c, rt);
    } else {
        sfc_internal(c, rt, sfc_pc_addr(c));
    }
    switch (op) {
        case SFC_OP_NOP:
            break;
        case SFC_OP_TCS:
            c->s = c->a;
            break;
        case SFC_OP_TCD:
            c->d = c->a;
            sfc_set_nz16(c, c->d);
            break;
        case SFC_OP_TXS:
            c->s = c->x;
            break;
        case SFC_OP_PHP:
            sfc_push8_stack(c, rt, c->p);
            break;
        case SFC_OP_CLC: sfc_set_flag(c, SFC_FLAG_C, 0); break;
        case SFC_OP_SEC: sfc_set_flag(c, SFC_FLAG_C, 1); break;
        case SFC_OP_CLI: sfc_set_flag(c, SFC_FLAG_I, 0); break;
        case SFC_OP_SEI: sfc_set_flag(c, SFC_FLAG_I, 1); break;
        case SFC_OP_CLV: sfc_set_flag(c, SFC_FLAG_V, 0); break;
        case SFC_OP_CLD: sfc_set_flag(c, SFC_FLAG_D, 0); break;
        case SFC_OP_SED: sfc_set_flag(c, SFC_FLAG_D, 1); break;
        case SFC_OP_TSC:
            c->a = c->s;
            sfc_set_nz16(c, c->s);
            break;
        case SFC_OP_TDC:
            c->a = c->d;
            sfc_set_nz16(c, c->d);
            break;
        case SFC_OP_TAX: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t v = (uint16_t)(c->a & mask);
            sfc_write_x(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_TAY: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t v = (uint16_t)(c->a & mask);
            sfc_write_y(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_TXA: {
            uint8_t width = sfc_width_m(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t v = (uint16_t)(c->x & mask);
            sfc_write_a(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_TYA: {
            uint8_t width = sfc_width_m(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t v = (uint16_t)(c->y & mask);
            sfc_write_a(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_TSX: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t v = (uint16_t)(c->s & mask);
            sfc_write_x(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_TXY: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t v = (uint16_t)(c->x & mask);
            sfc_write_y(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_TYX: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t v = (uint16_t)(c->y & mask);
            sfc_write_x(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_INX: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t res = (uint16_t)((c->x + 1u) & mask);
            sfc_write_x(c, res, width);
            sfc_set_nz(c, res, width);
            break;
        }
        case SFC_OP_DEX: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t res = (uint16_t)((c->x - 1u) & mask);
            sfc_write_x(c, res, width);
            sfc_set_nz(c, res, width);
            break;
        }
        case SFC_OP_INY: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t res = (uint16_t)((c->y + 1u) & mask);
            sfc_write_y(c, res, width);
            sfc_set_nz(c, res, width);
            break;
        }
        case SFC_OP_DEY: {
            uint8_t width = sfc_width_x(c);
            uint16_t mask = (width == 2u) ? 0xFFFFu : 0x00FFu;
            uint16_t res = (uint16_t)((c->y - 1u) & mask);
            sfc_write_y(c, res, width);
            sfc_set_nz(c, res, width);
            break;
        }
        case SFC_OP_XCE: {
            uint8_t old_e = c->e ? 1u : 0u;
            uint8_t old_c = c->p & 1u;
            c->p = (uint8_t)((c->p & (uint8_t)~1u) | old_e);
            c->e = old_c != 0u ? 1u : 0u;
            if (c->e) {
                c->p = (uint8_t)(c->p | SFC_FLAG_M | SFC_FLAG_X);
                c->x = (uint16_t)(c->x & 0x00FFu);
                c->y = (uint16_t)(c->y & 0x00FFu);
                c->s = (uint16_t)(0x0100u | (c->s & 0x00FFu));
            }
            break;
        }
        case SFC_OP_PHA: {
            uint8_t width = sfc_width_m(c);
            if (width == 2u) {
                sfc_push16_plain(c, rt, c->a);
            } else {
                sfc_push8_stack(c, rt, (uint8_t)c->a);
            }
            break;
        }
        case SFC_OP_PHX: {
            uint8_t width = sfc_width_x(c);
            if (width == 2u) {
                sfc_push16_plain(c, rt, c->x);
            } else {
                sfc_push8_stack(c, rt, (uint8_t)c->x);
            }
            break;
        }
        case SFC_OP_PHY: {
            uint8_t width = sfc_width_x(c);
            if (width == 2u) {
                sfc_push16_plain(c, rt, c->y);
            } else {
                sfc_push8_stack(c, rt, (uint8_t)c->y);
            }
            break;
        }
        case SFC_OP_PHB:
            sfc_push8_stack(c, rt, c->dbr);
            break;
        case SFC_OP_PHK:
            sfc_push8_stack(c, rt, c->pbr);
            break;
        case SFC_OP_PHD:
            sfc_push16_plain(c, rt, c->d);
            break;
        case SFC_OP_PLA: {
            sfc_internal(c, rt, sfc_pc_addr(c));
            uint8_t width = sfc_width_m(c);
            uint16_t v = (width == 2u) ? sfc_pull16_plain(c, rt)
                                       : (uint16_t)sfc_pull8_stack(c, rt);
            sfc_write_a(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_PLX: {
            sfc_internal(c, rt, sfc_pc_addr(c));
            uint8_t width = sfc_width_x(c);
            uint16_t v = (width == 2u) ? sfc_pull16_plain(c, rt)
                                       : (uint16_t)sfc_pull8_stack(c, rt);
            sfc_write_x(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_PLY: {
            sfc_internal(c, rt, sfc_pc_addr(c));
            uint8_t width = sfc_width_x(c);
            uint16_t v = (width == 2u) ? sfc_pull16_plain(c, rt)
                                       : (uint16_t)sfc_pull8_stack(c, rt);
            sfc_write_y(c, v, width);
            sfc_set_nz(c, v, width);
            break;
        }
        case SFC_OP_PLP: {
            sfc_internal(c, rt, sfc_pc_addr(c));
            uint8_t v = sfc_pull8_stack(c, rt);
            sfc_apply_pull_p(c, v);
            break;
        }
        case SFC_OP_PLB: {
            sfc_internal(c, rt, sfc_pc_addr(c));
            uint8_t v = sfc_pull8_plain(c, rt);
            c->dbr = v;
            sfc_set_nz8(c, v);
            break;
        }
        case SFC_OP_PLD: {
            sfc_internal(c, rt, sfc_pc_addr(c));
            c->d = sfc_pull16_plain(c, rt);
            sfc_set_nz16(c, c->d);
            break;
        }
        default:
            break;
    }
}

SFC_FORCE_INLINE void sfc_exec_rep_sep(SfcCpuState *c, SfcRuntimeApi *rt, int op) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t imm = sfc_fetch8(c, rt);
    uint32_t operand_addr = sfc_op_addr(c);
    sfc_internal(c, rt, operand_addr);
    if (op == SFC_OP_REP) {
        c->p = (uint8_t)(c->p & (uint8_t)~imm);
    } else {
        c->p = (uint8_t)(c->p | imm);
    }
    if (c->e) {
        c->p = (uint8_t)(c->p | SFC_FLAG_M | SFC_FLAG_X);
    }
    if (c->p & SFC_FLAG_X) {
        c->x = (uint16_t)(c->x & 0x00FFu);
        c->y = (uint16_t)(c->y & 0x00FFu);
    }
}

SFC_INLINE void sfc_exec_xba(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    sfc_idle_or_read(c, rt);
    sfc_internal(c, rt, sfc_pc_addr(c));
    c->a = (uint16_t)((c->a >> 8) | (uint16_t)(c->a << 8));
    sfc_set_nz8(c, (uint8_t)(c->a & 0x00FFu));
}

SFC_INLINE void sfc_exec_pea(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint16_t val = sfc_fetch16(c, rt);
    sfc_push16_plain(c, rt, val);
}

SFC_INLINE void sfc_exec_pei(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t off = sfc_fetch8(c, rt);
    if (sfc_dl_nonzero(c)) {
        sfc_internal(c, rt, sfc_op_addr(c));
    }
    uint16_t ptr_addr = (uint16_t)(c->d + (uint16_t)off);
    uint16_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
    uint16_t hi = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 1u));
    sfc_push16_plain(c, rt, (uint16_t)(lo | (uint16_t)(hi << 8)));
}

SFC_INLINE void sfc_exec_per(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint16_t rel = sfc_fetch16(c, rt);
    sfc_internal(c, rt, sfc_op_addr(c));
    uint16_t value = (uint16_t)(c->pc + rel);
    sfc_push16_plain(c, rt, value);
}

SFC_INLINE void sfc_exec_rts(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint32_t addr = sfc_pc_addr(c);
    sfc_internal(c, rt, addr);
    sfc_internal(c, rt, addr);
    uint16_t lo = sfc_pull8_stack(c, rt);
    uint16_t hi = sfc_pull8_stack(c, rt);
    uint16_t target = (uint16_t)(lo | (uint16_t)(hi << 8));
    sfc_internal(c, rt, (uint32_t)c->s);
    c->pc = (uint16_t)(target + 1u);
}

SFC_INLINE void sfc_exec_rtl(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint32_t addr = sfc_pc_addr(c);
    sfc_internal(c, rt, addr);
    sfc_internal(c, rt, addr);
    uint16_t lo = sfc_pull8_plain(c, rt);
    uint16_t hi = sfc_pull8_plain(c, rt);
    uint16_t target = (uint16_t)(lo | (uint16_t)(hi << 8));
    c->pbr = sfc_pull8_plain(c, rt);
    c->pc = (uint16_t)(target + 1u);
}

SFC_INLINE void sfc_exec_jsr(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint16_t target = sfc_fetch16(c, rt);
    uint16_t return_addr = (uint16_t)(c->pc - 1u);
    sfc_internal(c, rt, sfc_op_addr(c));
    sfc_push8_stack(c, rt, (uint8_t)(return_addr >> 8));
    sfc_push8_stack(c, rt, (uint8_t)return_addr);
    c->pc = target;
}

SFC_INLINE void sfc_exec_jsl(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint16_t target = sfc_fetch16(c, rt);
    uint16_t old_s = c->s;
    sfc_push8_plain(c, rt, c->pbr);
    sfc_internal(c, rt, (uint32_t)old_s);
    uint8_t bank = sfc_fetch8(c, rt);
    uint16_t return_addr = (uint16_t)(c->pc - 1u);
    sfc_push8_plain(c, rt, (uint8_t)(return_addr >> 8));
    sfc_push8_plain(c, rt, (uint8_t)return_addr);
    c->pc = target;
    c->pbr = bank;
}

SFC_INLINE void sfc_exec_jmp(SfcCpuState *c, SfcRuntimeApi *rt, int opcode) {
    (void)sfc_fetch_opcode(c, rt);
    if (opcode == 0x4C) {
        c->pc = sfc_fetch16(c, rt);
    } else if (opcode == 0x6C) {
        uint16_t ptr_addr = sfc_fetch16(c, rt);
        uint16_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
        uint16_t hi = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 1u));
        c->pc = (uint16_t)(lo | (uint16_t)(hi << 8));
    } else { /* 0x7C */
        uint16_t base = sfc_fetch16(c, rt);
        uint32_t high_addr = sfc_op_addr(c);
        sfc_internal(c, rt, high_addr);
        uint16_t ptr_addr = (uint16_t)(base + sfc_index_x(c));
        uint32_t bank = (uint32_t)c->pbr << 16;
        uint16_t lo = sfc_data_read(c, rt, bank | (uint32_t)ptr_addr);
        uint16_t hi = sfc_data_read(c, rt, bank | (uint32_t)(uint16_t)(ptr_addr + 1u));
        c->pc = (uint16_t)(lo | (uint16_t)(hi << 8));
    }
}

SFC_INLINE void sfc_exec_jml(SfcCpuState *c, SfcRuntimeApi *rt, int opcode) {
    (void)sfc_fetch_opcode(c, rt);
    if (opcode == 0x5C) {
        uint16_t target = sfc_fetch16(c, rt);
        uint8_t bank = sfc_fetch8(c, rt);
        c->pc = target;
        c->pbr = bank;
    } else { /* 0xDC */
        uint16_t ptr_addr = sfc_fetch16(c, rt);
        uint16_t lo = sfc_data_read_bank0(c, rt, ptr_addr);
        uint16_t hi = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 1u));
        uint8_t bank = sfc_data_read_bank0(c, rt, (uint16_t)(ptr_addr + 2u));
        c->pc = (uint16_t)(lo | (uint16_t)(hi << 8));
        c->pbr = bank;
    }
}

SFC_INLINE void sfc_exec_jsr_indx(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint16_t low = sfc_fetch8(c, rt);
    uint16_t push_high = c->pc;
    sfc_push8_plain(c, rt, (uint8_t)(push_high >> 8));
    sfc_push8_plain(c, rt, (uint8_t)push_high);
    uint16_t high = sfc_fetch8(c, rt);
    sfc_internal(c, rt, sfc_op_addr(c));
    uint16_t base = (uint16_t)(low | (uint16_t)(high << 8));
    uint16_t ptr_addr = (uint16_t)(base + sfc_index_x(c));
    uint32_t bank = (uint32_t)c->pbr << 16;
    uint16_t lo = sfc_data_read(c, rt, bank | (uint32_t)ptr_addr);
    uint16_t hi = sfc_data_read(c, rt, bank | (uint32_t)(uint16_t)(ptr_addr + 1u));
    c->pc = (uint16_t)(lo | (uint16_t)(hi << 8));
}

SFC_INLINE void sfc_exec_rti(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    uint32_t addr = sfc_pc_addr(c);
    sfc_internal(c, rt, addr);
    sfc_internal(c, rt, addr);
    uint8_t p = sfc_pull8_stack(c, rt);
    uint16_t lo = sfc_pull8_stack(c, rt);
    uint16_t hi = sfc_pull8_stack(c, rt);
    uint16_t pc = (uint16_t)(lo | (uint16_t)(hi << 8));
    if (!c->e) {
        c->pbr = sfc_pull8_stack(c, rt);
    }
    c->pc = pc;
    sfc_apply_pull_p(c, p);
}

SFC_INLINE void sfc_exec_block_move(SfcCpuState *c, SfcRuntimeApi *rt, int op) {
    (void)sfc_fetch_opcode(c, rt);
    uint8_t dest_bank = sfc_fetch8(c, rt);
    uint8_t src_bank = sfc_fetch8(c, rt);
    uint16_t start_pc = (uint16_t)(c->pc - 3u);
    int increment = (op == SFC_OP_MVN);
    uint8_t width = sfc_width_x(c);
    uint32_t src_addr = ((uint32_t)src_bank << 16) | (uint32_t)sfc_index_x(c);
    uint32_t dst_addr = ((uint32_t)dest_bank << 16) | (uint32_t)sfc_index_y(c);
    uint8_t val = sfc_data_read(c, rt, src_addr);
    sfc_data_write(c, rt, dst_addr, val);
    sfc_internal(c, rt, dst_addr);
    sfc_internal(c, rt, dst_addr);
    if (increment) {
        if (width == 2u) {
            c->x = (uint16_t)(c->x + 1u);
            c->y = (uint16_t)(c->y + 1u);
        } else {
            c->x = (uint16_t)(c->x + 1u) & 0x00FFu;
            c->y = (uint16_t)(c->y + 1u) & 0x00FFu;
        }
    } else if (width == 2u) {
        c->x = (uint16_t)(c->x - 1u);
        c->y = (uint16_t)(c->y - 1u);
    } else {
        c->x = (uint16_t)(c->x - 1u) & 0x00FFu;
        c->y = (uint16_t)(c->y - 1u) & 0x00FFu;
    }
    c->a = (uint16_t)(c->a - 1u);
    c->dbr = dest_bank;
    if (c->a != 0xFFFFu) {
        c->pc = start_pc;
    }
}

SFC_INLINE void sfc_exec_wdm(SfcCpuState *c, SfcRuntimeApi *rt) {
    (void)sfc_fetch_opcode(c, rt);
    sfc_internal(c, rt, sfc_pc_addr(c));
    c->pc = (uint16_t)(c->pc + 1u);
}

#endif

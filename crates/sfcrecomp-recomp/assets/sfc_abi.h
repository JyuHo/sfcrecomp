#ifndef SFC_ABI_H
#define SFC_ABI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32)
#define SFC_EXPORT __declspec(dllexport)
#else
#define SFC_EXPORT __attribute__((visibility("default")))
#endif

#define SFC_ABI_VERSION 3u

/* Miroir C de sfcrecomp_core::cpu::CpuState (#[repr(C)]). */
typedef struct SfcCpuState {
    uint16_t pc;
    uint16_t s;
    uint8_t p;
    uint16_t a;
    uint16_t x;
    uint16_t y;
    uint8_t dbr;
    uint16_t d;
    uint8_t pbr;
    uint8_t e;
} SfcCpuState;

/* Table de fonctions du runtime Rust (bus, cycles, interruptions). */
typedef struct SfcRuntimeApi {
    uint32_t abi_version;
    void *ctx;
    uint8_t *nmi_pending;
    uint8_t *irq_pending;
    uint8_t *cpu_i_flag;
    uint8_t (*read8)(void *ctx, uint32_t addr);
    void (*write8)(void *ctx, uint32_t addr, uint8_t value);
    void (*idle_cycle)(void *ctx, uint32_t addr, uint8_t idle_or_read);
    uint8_t (*boundary)(void *ctx, SfcCpuState *cpu);
} SfcRuntimeApi;

SFC_EXPORT uint32_t sfc_abi_version(void);
SFC_EXPORT uint32_t sfc_try_run(uint32_t pc24, uint32_t mode_bits,
                                SfcCpuState *cpu, SfcRuntimeApi *rt);

#ifdef __cplusplus
}
#endif

#endif

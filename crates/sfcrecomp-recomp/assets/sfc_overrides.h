#ifndef SFC_OVERRIDES_H
#define SFC_OVERRIDES_H

#include "sfc_abi.h"
#include "sfc_cpu_helpers.h"

#ifdef __cplusplus
extern "C" {
#endif

/* État runtime des overrides, défini dans dispatch.c. */
SFC_EXPORT void sfc_set_override_flags(uint32_t mask);
SFC_EXPORT uint32_t sfc_get_override_flags(void);
SFC_EXPORT void sfc_set_wide_margin(uint32_t margin);
SFC_EXPORT uint32_t sfc_get_wide_margin(void);

#ifdef __cplusplus
}
#endif

/* Marge horizontale courante (0 = 4:3 strict, aucun élargissement). */
SFC_INLINE uint32_t sfc_ws_extra(void) {
    return sfc_get_wide_margin();
}

/* Kill-switch par fonctionnalité (bit = index dans profile.features). */
SFC_INLINE int sfc_override_feature(unsigned bit) {
    return bit < 32u && ((sfc_get_override_flags() & (1u << bit)) != 0u);
}

/* SFC_OVERRIDES_PROFILE_HELPERS */

#endif

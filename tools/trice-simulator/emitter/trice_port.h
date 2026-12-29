// TRICE_INSERT_OFF - project macro mapping
#pragma once
#include "trice.h"

#if TRICE_ENABLE
/* The upstream lowercase function has no stamp. Select its 32-bit stamped peer. */
#undef trice
#define trice(...) TRice(__VA_ARGS__)

extern volatile uint32_t triceDroppedFrames;
extern volatile uint32_t triceDmaErrors;
#endif

#pragma once
#include <stdint.h>
#define TRICE_MCU_IS_BIG_ENDIAN 0
#define TRICE_TRANSFER_ORDER_IS_BIG_ENDIAN BIG
#define TRICE_CYCLE_COUNTER CYCLE
#define TRICE_TX_X0_COUNTED_BUFFER_SUPPORT 1
#define TRICE_SINGLE_MAX_SIZE 320
#define TRICE_DEFERRED_BUFFER_SIZE 8192
#define TRICE_DATA_OFFSET 256
#define TRICE_BUFFER BUFFER_KIND
#define TRICE_DIRECT_OUTPUT (!DEFER)
#define TRICE_DIRECT_AUXILIARY8 (!DEFER)
#define TRICE_DEFERRED_OUTPUT DEFER
#define TRICE_DEFERRED_AUXILIARY8 DEFER
#define TRICE_DIRECT_OUT_FRAMING FRAME
#define TRICE_DEFERRED_OUT_FRAMING FRAME
#define TRICE_DIAGNOSTICS 0
uint32_t next_stamp(void);
void enter_lock(void);
void leave_lock(void);
#define TriceStamp16 ((uint16_t)next_stamp())
#define TriceStamp32 next_stamp()
#define TRICE_ENTER_CRITICAL_SECTION { enter_lock();
#define TRICE_LEAVE_CRITICAL_SECTION leave_lock(); }

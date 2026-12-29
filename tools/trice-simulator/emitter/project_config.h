#pragma once
#include <stdint.h>
#define TRICE_ENABLE 1
#define TRICE_TEST_ENABLE 1
#define ARRAY_LEN(a) (sizeof(a)/sizeof((a)[0]))
typedef unsigned TickType_t;
#define pdMS_TO_TICKS(t) (t)
#define SystemCoreClock 480000000u
struct Clock { unsigned CYCCNT; };
extern struct Clock *DWT;
unsigned xTaskGetTickCount(void);
void vTaskDelay(unsigned t);
#define HAL_GetTick xTaskGetTickCount

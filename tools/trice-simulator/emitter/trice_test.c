#include "project_config.h"
#if TRICE_TEST_ENABLE
#include "bsp_uart.h"
#include "trice_port.h"
#include <stdbool.h>
#include <math.h>
#include "trice_sidecar_trice_test_c_4FE0333D9CB1B8E4.h" // trice-bind: keep as last include before this file's Trice calls

volatile unsigned triceTestTimeouts;

/* A full queue takes less than 28 ms at 921600 baud. Never stall startup. */
static bool waitForOutput(void)
{
    TickType_t start = xTaskGetTickCount();
    while (drvUartTricePending()) {
        if (xTaskGetTickCount() - start >= pdMS_TO_TICKS(100)) {
            ++triceTestTimeouts;
            return false;
        }
        vTaskDelay(1);
    }
    return true;
}

static void printScalars(void)
{
    trice("dbg:Trice test begin");
    trice("info:中文测试 xSerial 100%%");
    trice("wrn:sample warning");
    trice("err:sample error");
    trice("escapes: \"quote\" \\ tab\tend\n");
    TRice8("i8=%d..%d u8=%u char=%c", INT8_MIN, INT8_MAX, UINT8_MAX, 'A');
    TRice16("i16=%d..%d u16=%u zero=%u", INT16_MIN, INT16_MAX, UINT16_MAX, 0);
    trice("i32=%d..%d u32=%u", INT32_MIN, INT32_MAX, UINT32_MAX);
    TRice64("i64=%d..%d u64=%u", INT64_MIN, INT64_MAX, UINT64_MAX);
    trice("hex=%08X bin=%08b oct=%o", 0x1a2b, 0xa5, 63);
    trice("left=[%-6d] right=[%6d] sign=%+d", 42, 42, 42);
    trice("float=%.3f sci=%.2e", aFloat(3.125f), aFloat(-12.5f));
    TRice64("double=%.9f", aDouble(3.141592653589793));
}

static void printBuffers(void)
{
    static const uint8_t bytes[] = {0, 1, 0x7f, 0x80, 0xff, 0xff, 0xff, 0};
    static const uint16_t words[] = {0, 0x1234, 0xabcd, 0xffff};
    static const uint32_t values[] = {0x12345678, 0x89abcdef};
    static const uint64_t wide[] = {UINT64_C(0x0123456789abcdef)};
    const char *name = HAL_GetTick() ? "DEMO" : "BOOT";

    TRICE_S("runtime=%s", name);
    TRICE_N("slice=%s", "12345678", 4);
    TRICE8_B("%02X ", bytes, ARRAY_LEN(bytes));
    TRICE16_B("%04X ", words, ARRAY_LEN(words));
    TRICE32_B("%08X ", values, ARRAY_LEN(values));
    TRICE64_B("%016X ", wide, ARRAY_LEN(wide));
    trice32("no stamp");
    Trice32("stamp16");
    TRice32("stamp32");
}

static void printArguments(void)
{
    trice("args 0");
    trice("args 1: %u", 1);
    trice("args 2: %u %u", 1, 2);
    trice("args 3: %u %u %u", 1, 2, 3);
    trice("args 4: %u %u %u %u", 1, 2, 3, 4);
    trice("args 5: %u %u %u %u %u", 1, 2, 3, 4, 5);
    trice("args 6: %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6);
    trice("args 7: %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7);
    trice("args 8: %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8);
    trice("args 9: %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9);
    trice("args 10: %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
    trice("args 11: %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11);
    trice("args 12: %u %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12);
}

static void runBurst(void)
{
    const uint32_t dropped = triceDroppedFrames;
    const uint32_t errors = triceDmaErrors;
    const uint32_t start = DWT->CYCCNT;
    for (unsigned i = 0; i < 128; ++i) {
        trice("burst %u", i);
    }
    const uint32_t enqueue = DWT->CYCCNT - start;
    if (!waitForOutput()) return;
    const uint32_t total = DWT->CYCCNT - start;
    trice("burst attempts=128 enqueue_cycles=%u drained_cycles=%u cpu_hz=%u", enqueue, total, SystemCoreClock);
    trice("burst dropped=%u dma_errors=%u", triceDroppedFrames - dropped, triceDmaErrors - errors);
}

static bool extendedSamples(void);
static bool streamSamples(void);

void TriceTestRun(void)
{
    if (!waitForOutput()) return;
    printScalars();
    if (!waitForOutput()) return;
    printBuffers();
    if (!waitForOutput()) return;
    printArguments();
    if (!waitForOutput()) return;
    if (!extendedSamples() || !streamSamples()) return;
    runBurst();
    if (!triceTestTimeouts) trice("info:Trice test end");
}
#endif

static bool extendedSamples(void)
{
    static const float f[] = {0.0f, -0.0f, 1.25f, -2.5f, 1e-20f, 1e20f};
    static const double d[] = {0.0, -0.0, 1.25, -2.5, 1e-100, 1e100};
    static const uint8_t runs[88] = {255,255,255,255,0,0,0,0,1,1,1,1,0x80,0x7f};
    static const uint8_t lengths[] = {0,1,2,3,4,7,8,15,16,31,32,63,64,87,88};
    trice("info:extended begin");
    trice("pad=[%+08d][% d][%08x]", -123, 123, 42);
    trice("radix=%#x %#X %#o", 42, 42, 42);
    trice("precision=%.6d literal=%%", 42);
    trice("f32=%E %g %G", aFloat(-12.5f), aFloat(0.125f), aFloat(1e10f));
    TRice64("f64=%E %g %G", aDouble(-12.5), aDouble(0.125), aDouble(1e100));
    TRice32("special32=%f %f %f", aFloat(NAN), aFloat(INFINITY), aFloat(-INFINITY));
    TRice64("special64=%f %f %f", aDouble(NAN), aDouble(INFINITY), aDouble(-INFINITY));
    TRICE32_B("%.6g ", f, ARRAY_LEN(f));
    TRICE64_B("%.9g ", d, ARRAY_LEN(d));
    TRICE_S("empty=[%s]", "");
    TRICE_S("unicode=[%s]", "测试 µA Ω");
    TRICE_N("slice0=[%s]", "abc", 0);
    TRICE_N("slice3=[%s]", "abcXYZ", 3);
    if (!waitForOutput()) return false;
    for (unsigned i = 0; i < ARRAY_LEN(lengths); ++i) {
        TRICE8_B("%02X ", runs, lengths[i]);
    }
    if (!waitForOutput()) return false;
    trice("fragment A ");
    trice("fragment B\r\n");
    trice("line1\nline2\n");
    trice("info:V=%d I=%d T=%d", 12000, -321, 235);
    if (!waitForOutput()) return false;
    TRice8("width8 n0 ");
    TRice8("width8 n1 %u", 1);
    TRice8("width8 n2 %u %u", 1, 2);
    TRice8("width8 n3 %u %u %u", 1, 2, 3);
    TRice8("width8 n4 %u %u %u %u", 1, 2, 3, 4);
    TRice8("width8 n5 %u %u %u %u %u", 1, 2, 3, 4, 5);
    TRice8("width8 n6 %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6);
    TRice8("width8 n7 %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7);
    TRice8("width8 n8 %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8);
    TRice8("width8 n9 %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9);
    TRice8("width8 n10 %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
    TRice8("width8 n11 %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11);
    TRice8("width8 n12 %u %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12);
    if (!waitForOutput()) return false;
    TRice16("width16 n0 ");
    TRice16("width16 n1 %u", 1);
    TRice16("width16 n2 %u %u", 1, 2);
    TRice16("width16 n3 %u %u %u", 1, 2, 3);
    TRice16("width16 n4 %u %u %u %u", 1, 2, 3, 4);
    TRice16("width16 n5 %u %u %u %u %u", 1, 2, 3, 4, 5);
    TRice16("width16 n6 %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6);
    TRice16("width16 n7 %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7);
    TRice16("width16 n8 %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8);
    TRice16("width16 n9 %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9);
    TRice16("width16 n10 %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
    TRice16("width16 n11 %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11);
    TRice16("width16 n12 %u %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12);
    if (!waitForOutput()) return false;
    TRice32("width32 n0 ");
    TRice32("width32 n1 %u", 1);
    TRice32("width32 n2 %u %u", 1, 2);
    TRice32("width32 n3 %u %u %u", 1, 2, 3);
    TRice32("width32 n4 %u %u %u %u", 1, 2, 3, 4);
    TRice32("width32 n5 %u %u %u %u %u", 1, 2, 3, 4, 5);
    TRice32("width32 n6 %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6);
    TRice32("width32 n7 %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7);
    TRice32("width32 n8 %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8);
    TRice32("width32 n9 %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9);
    TRice32("width32 n10 %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
    TRice32("width32 n11 %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11);
    TRice32("width32 n12 %u %u %u %u %u %u %u %u %u %u %u %u", 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12);
    if (!waitForOutput()) return false;
    TRice64("width64 n0 ");
    TRice64("width64 n1 %u", UINT64_C(1));
    TRice64("width64 n2 %u %u", UINT64_C(1), UINT64_C(2));
    TRice64("width64 n3 %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3));
    TRice64("width64 n4 %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4));
    TRice64("width64 n5 %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5));
    TRice64("width64 n6 %u %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5), UINT64_C(6));
    TRice64("width64 n7 %u %u %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5), UINT64_C(6), UINT64_C(7));
    TRice64("width64 n8 %u %u %u %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5), UINT64_C(6), UINT64_C(7), UINT64_C(8));
    TRice64("width64 n9 %u %u %u %u %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5), UINT64_C(6), UINT64_C(7), UINT64_C(8), UINT64_C(9));
    TRice64("width64 n10 %u %u %u %u %u %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5), UINT64_C(6), UINT64_C(7), UINT64_C(8), UINT64_C(9), UINT64_C(10));
    TRice64("width64 n11 %u %u %u %u %u %u %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5), UINT64_C(6), UINT64_C(7), UINT64_C(8), UINT64_C(9), UINT64_C(10), UINT64_C(11));
    TRice64("width64 n12 %u %u %u %u %u %u %u %u %u %u %u %u", UINT64_C(1), UINT64_C(2), UINT64_C(3), UINT64_C(4), UINT64_C(5), UINT64_C(6), UINT64_C(7), UINT64_C(8), UINT64_C(9), UINT64_C(10), UINT64_C(11), UINT64_C(12));
    if (!waitForOutput()) return false;

    trice("info:extended end");
    return waitForOutput();
}

/* Optional, finite run. Never hold up InitTask indefinitely. */
static bool streamSamples(void)
{
#if TRICE_TEST_STREAM
    const uint32_t start = DWT->CYCCNT;
    const uint32_t drops = triceDroppedFrames, errors = triceDmaErrors;
    const TickType_t tick = xTaskGetTickCount();
    unsigned n = 0;
    for (; n < 10000 && xTaskGetTickCount() - tick < pdMS_TO_TICKS(2000); ++n) {
#if TRICE_TEST_STREAM == 1
        const int phase = (int)(n % 100);
        const int ramp = phase < 50 ? phase : 100 - phase;
        const float values[] = {11.5f + 0.02f*ramp, 0.01f*phase, 25.0f + 0.002f*n, phase < 25 ? 1.0f : 0.0f};
        trice("seq=%u V=%.3f I=%.3f T=%.3f PWM=%.0f", n, aFloat(values[0]), aFloat(values[1]), aFloat(values[2]), aFloat(values[3]));
        TRICE32_B("%.3f ", values, 4);
        Trice32("stamp16 seq=%u", n);
        vTaskDelay(pdMS_TO_TICKS(10) + 1);
#else
        trice("seq=%u", n);
        if ((n & 15u) == 15u && !waitForOutput()) return false;
#endif
    }
    if (!waitForOutput()) return false;
    trice("stream n=%u dropped=%u dma_errors=%u cycles=%u", n, triceDroppedFrames-drops, triceDmaErrors-errors, DWT->CYCCNT-start);
    return waitForOutput();
#else
    return true;
#endif
}

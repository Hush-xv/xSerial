#include "trice.h"

void report_sample(int seq, int depth, int timeout_ms) {
    trice("info:Sample {}", seq);
    trice("warning:Queue depth {}", depth);
    trice("error:Timeout {} ms", timeout_ms);
}

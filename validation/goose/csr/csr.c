#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

static const uint32_t OFFSETS[7] = {0, 2, 4, 7, 9, 11, 12};
static const uint32_t TARGETS[12] = {1, 2, 0, 2, 0, 1, 3, 2, 4, 3, 5, 4};

int main(int argc, char **argv) {
    uint32_t bump = (uint32_t)(argc > 1 ? atoi(argv[1]) : 0) % 3;
    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    uint64_t total = 0;
    for (uint32_t round = 0; round < 100000000; round++) {
        uint32_t sum = 0;
        for (uint32_t v = 0; v < 6; v++) {
            for (uint32_t e = OFFSETS[v]; e < OFFSETS[v + 1]; e++) {
                sum += v * 10 + TARGETS[e] + bump;
            }
        }
        total += sum;
    }
    clock_gettime(CLOCK_MONOTONIC, &t1);
    uint64_t ns = (uint64_t)(t1.tv_sec - t0.tv_sec) * 1000000000ull
                + (uint64_t)(t1.tv_nsec - t0.tv_nsec);
    printf("%llu:%u:%llu\n", (unsigned long long)total, 12u, (unsigned long long)ns);
    return 0;
}

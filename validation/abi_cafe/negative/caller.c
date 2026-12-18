#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

struct Pair {
    uint64_t a;
    uint64_t b;
};

extern uint64_t sum_pair(struct Pair pair);

int main(void) {
    struct Pair pair = {11, 22};
    uint64_t expected = 33;
    uint64_t observed = sum_pair(pair);
    printf("expected=%" PRIu64 " observed=%" PRIu64 "\n", expected, observed);
    return observed == expected ? 0 : 5;
}

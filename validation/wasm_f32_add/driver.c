#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include "softfloat.h"

/* Parse one binary32 encoding, not a decimal floating-point number. */
static int word(const char *s, uint32_t *out)
{
    if (strlen(s) != 8 || strspn(s, "0123456789abcdef") != 8) return 0;
    return sscanf(s, "%8" SCNx32, out) == 1;
}

int main(int argc, char **argv)
{
    float32_t a, b;
    if (argc != 3 || !word(argv[1], &a.v) || !word(argv[2], &b.v)) return 2;
    softfloat_roundingMode = softfloat_round_near_even;
    float32_t z = f32_add(a, b);
    printf("%08" PRIx32 " %08" PRIx32 " %08" PRIx32 "\n", a.v, b.v, z.v);
    return 0;
}

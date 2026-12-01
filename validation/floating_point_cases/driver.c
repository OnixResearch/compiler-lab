#include <float.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef REFERENCE
#include "softfloat.h"
#else
#include <fenv.h>
#include <math.h>
#if defined(__x86_64__)
#include <xmmintrin.h>
#endif
#pragma STDC FENV_ACCESS ON
#endif

static int environment(void) {
#ifdef REFERENCE
    softfloat_roundingMode = softfloat_round_near_even;
    softfloat_detectTininess = softfloat_tininess_afterRounding;
    softfloat_exceptionFlags = 0;
    return 1;
#else
    if (FLT_RADIX != 2 || FLT_MANT_DIG != 24 || DBL_MANT_DIG != 53 ||
        FLT_MAX_EXP != 128 || DBL_MAX_EXP != 1024 || FLT_EVAL_METHOD != 0 ||
        sizeof(float) != 4 || sizeof(double) != 8 || fesetround(FE_TONEAREST) ||
        fegetround() != FE_TONEAREST) return 0;
    uint64_t control;
#if defined(__aarch64__)
    const uint64_t mask = (1u << 24) | (1u << 19) | 3u;
    __asm__ volatile("mrs %0, fpcr" : "=r"(control));
    control &= ~mask;
    __asm__ volatile("msr fpcr, %0\nisb" :: "r"(control) : "memory");
    __asm__ volatile("mrs %0, fpcr" : "=r"(control));
#elif defined(__x86_64__)
    const uint64_t mask = (1u << 15) | (1u << 6);
    _mm_setcsr(_mm_getcsr() & ~mask);
    control = _mm_getcsr();
#else
    return 0;
#endif
#if defined(__aarch64__) || defined(__x86_64__)
    float f = -0.0f;
    double d = -0.0;
    uint32_t a;
    uint64_t b;
    memcpy(&a, &f, sizeof(a));
    memcpy(&b, &d, sizeof(b));
    if ((control & mask) || a != UINT32_C(0x80000000) || b != UINT64_C(0x8000000000000000)) return 0;
    fprintf(stderr, "near-even gradual control=%016" PRIx64 "\n", control);
    return 1;
#endif
#endif
}

#ifdef REFERENCE
#define ARITH(B, T, FMA) \
    float##B##_t a = {raw[0]}, b = {raw[1]}, c = {raw[2]}; \
    float##B##_t result = op == 1 ? f##B##_add(a, b) : \
        op == 2 ? f##B##_add(f##B##_mul(a, b), c) : f##B##_mulAdd(a, b, c); \
    return result.v;
#else
#define ARITH(B, T, FMA) \
    uint##B##_t x = raw[0], y = raw[1], z = raw[2]; \
    T a, b, c, result; \
    memcpy(&a, &x, sizeof(x)); memcpy(&b, &y, sizeof(y)); memcpy(&c, &z, sizeof(z)); \
    if (op == 1) result = a + b; \
    else if (op == 2) { volatile T product = a * b; result = product + c; } \
    else result = FMA(a, b, c); \
    memcpy(&x, &result, sizeof(x)); \
    return x;
#endif

static uint64_t evaluate(int bits, int op, const uint64_t *raw) {
    if (!op) return raw[0];
    if (bits == 32) { ARITH(32, float, fmaf) }
    ARITH(64, double, fma)
}

int main(int argc, char **argv) {
    if (argc < 4) return 2;
    int bits = !strcmp(argv[1], "32") ? 32 : !strcmp(argv[1], "64") ? 64 : 0;
    const char *ops[] = {"reinterpret", "add", "split", "fused"};
    int op = 0;
    while (op < 4 && strcmp(argv[2], ops[op])) ++op;
    int arity = op < 2 ? op + 1 : 3;
    if (!bits || op == 4 || argc != arity + 3) return 2;
    uint64_t raw[3] = {0};
    for (int i = 0; i < arity; ++i) {
        const char *s = argv[i + 3];
        if (strlen(s) != (size_t)bits / 4 || strspn(s, "0123456789abcdef") != strlen(s)) return 2;
        raw[i] = strtoull(s, NULL, 16);
    }
    if (!environment()) return 77;
    for (int i = 0; i < arity; ++i) printf("%0*" PRIx64 " ", bits / 4, raw[i]);
    printf("%0*" PRIx64 "\n", bits / 4, evaluate(bits, op, raw));
    return 0;
}

/* Original Compiler Lab diagnostic fixture. This file needs no runtime execution. */
typedef unsigned long long u64;

extern u64 clab_provider_v1(u64 value);
__asm__(".symver clab_provider_v1,clab_provider@CLAB_1.0");

volatile u64 clab_workload_result;

/* This integer recurrence is the retained Compiler Lab workload. */
u64 clab_workload(u64 seed, unsigned int count)
{
    u64 state = seed;
    for (unsigned int index = 0; index < count; ++index) {
        state = (state ^ (state >> 13)) * 0x9e3779b185ebca87ULL;
        state += (u64)index + 17;
    }
    return state;
}

void _start(void)
{
    clab_workload_result = clab_provider_v1(clab_workload(214, 32));
    for (;;) {
        __asm__ volatile("" ::: "memory");
    }
}

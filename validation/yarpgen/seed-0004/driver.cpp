#include <stdio.h>

unsigned long long int seed = 0;
void hash(unsigned long long int *seed, unsigned long long int const v) {
    *seed ^= v + 0x9e3779b9 + ((*seed)<<6) + ((*seed)>>2);
}

signed char var_0 = (signed char)52;
bool var_1 = (bool)0;
unsigned short var_2 = (unsigned short)47999;
bool var_5 = (bool)0;
unsigned int var_9 = 3018702495U;
short var_12 = (short)-2344;
unsigned short var_15 = (unsigned short)62530;
int zero = 0;
unsigned long long int var_16 = 12203177950089635798ULL;
unsigned short var_17 = (unsigned short)5748;
signed char var_18 = (signed char)89;
unsigned long long int var_19 = 8491287486910041097ULL;
void init() {
}

void checksum() {
    hash(&seed, var_16);
    hash(&seed, var_17);
    hash(&seed, var_18);
    hash(&seed, var_19);
}
void test(signed char var_0, bool var_1, unsigned short var_2, bool var_5, unsigned int var_9, short var_12, unsigned short var_15, int zero);

int main() {
    init();
    test(var_0, var_1, var_2, var_5, var_9, var_12, var_15, zero);
    checksum();
    printf("%llu\n", seed);
}

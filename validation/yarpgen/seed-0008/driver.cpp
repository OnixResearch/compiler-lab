#include <stdio.h>

unsigned long long int seed = 0;
void hash(unsigned long long int *seed, unsigned long long int const v) {
    *seed ^= v + 0x9e3779b9 + ((*seed)<<6) + ((*seed)>>2);
}

unsigned long long int var_0 = 12802204056637972377ULL;
unsigned long long int var_1 = 10110543127739680211ULL;
int var_5 = -935251188;
signed char var_6 = (signed char)-31;
unsigned short var_7 = (unsigned short)887;
unsigned long long int var_9 = 14638607591698498187ULL;
unsigned int var_10 = 4141842259U;
int zero = 0;
unsigned int var_11 = 2221054975U;
unsigned long long int var_12 = 17037783232263262670ULL;
bool var_13 = (bool)0;
bool var_14 = (bool)1;
void init() {
}

void checksum() {
    hash(&seed, var_11);
    hash(&seed, var_12);
    hash(&seed, var_13);
    hash(&seed, var_14);
}
void test(unsigned long long int var_0, unsigned long long int var_1, int var_5, signed char var_6, unsigned short var_7, unsigned long long int var_9, unsigned int var_10, int zero);

int main() {
    init();
    test(var_0, var_1, var_5, var_6, var_7, var_9, var_10, zero);
    checksum();
    printf("%llu\n", seed);
}

#include <stdio.h>

unsigned long long int seed = 0;
void hash(unsigned long long int *seed, unsigned long long int const v) {
    *seed ^= v + 0x9e3779b9 + ((*seed)<<6) + ((*seed)>>2);
}

unsigned long long int var_0 = 8688127125052586265ULL;
unsigned int var_2 = 3737357490U;
long long int var_4 = -959075869008115388LL;
unsigned int var_7 = 754155762U;
unsigned int var_10 = 2925715024U;
int zero = 0;
short var_11 = (short)13362;
unsigned int var_12 = 2014271178U;
unsigned long long int var_13 = 17241978942015353104ULL;
unsigned char var_14 = (unsigned char)192;
short var_15 = (short)4726;
bool var_16 = (bool)1;
long long int arr_0 [13] ;
short arr_2 [13] ;
signed char arr_4 [13] ;
void init() {
    for (size_t i_0 = 0; i_0 < 13; ++i_0) 
        arr_0 [i_0] = (i_0 % 2 == 0) ? 1647045835088476052LL : -2758062531652981380LL;
    for (size_t i_0 = 0; i_0 < 13; ++i_0) 
        arr_2 [i_0] = (short)4327;
    for (size_t i_0 = 0; i_0 < 13; ++i_0) 
        arr_4 [i_0] = (signed char)-9;
}

void checksum() {
    hash(&seed, var_11);
    hash(&seed, var_12);
    hash(&seed, var_13);
    hash(&seed, var_14);
    hash(&seed, var_15);
    hash(&seed, var_16);
}
void test(unsigned long long int var_0, unsigned int var_2, long long int var_4, unsigned int var_7, unsigned int var_10, int zero, long long int arr_0 [13] , short arr_2 [13] , signed char arr_4 [13] );

int main() {
    init();
    test(var_0, var_2, var_4, var_7, var_10, zero, arr_0 , arr_2 , arr_4 );
    checksum();
    printf("%llu\n", seed);
}

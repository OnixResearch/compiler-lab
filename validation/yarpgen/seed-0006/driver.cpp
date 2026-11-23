#include <stdio.h>

unsigned long long int seed = 0;
void hash(unsigned long long int *seed, unsigned long long int const v) {
    *seed ^= v + 0x9e3779b9 + ((*seed)<<6) + ((*seed)>>2);
}

bool var_1 = (bool)1;
int var_2 = 2033540539;
short var_3 = (short)-15214;
unsigned char var_4 = (unsigned char)239;
signed char var_5 = (signed char)-85;
int var_6 = 495710279;
int var_8 = 1846357546;
int var_9 = -840870232;
unsigned int var_10 = 3721963546U;
unsigned int var_11 = 3388774773U;
int zero = 0;
bool var_12 = (bool)0;
signed char var_13 = (signed char)-27;
short var_14 = (short)10199;
unsigned int arr_0 [17] ;
short arr_1 [17] ;
int arr_3 [17] ;
unsigned char arr_5 [17] ;
alignas(64) bool arr_6 [17] ;
void init() {
    for (size_t i_0 = 0; i_0 < 17; ++i_0) 
        arr_0 [i_0] = 2108692591U;
    for (size_t i_0 = 0; i_0 < 17; ++i_0) 
        arr_1 [i_0] = (short)6626;
    for (size_t i_0 = 0; i_0 < 17; ++i_0) 
        arr_3 [i_0] = 560605423;
    for (size_t i_0 = 0; i_0 < 17; ++i_0) 
        arr_5 [i_0] = (unsigned char)209;
    for (size_t i_0 = 0; i_0 < 17; ++i_0) 
        arr_6 [i_0] = (bool)1;
}

void checksum() {
    hash(&seed, var_12);
    hash(&seed, var_13);
    hash(&seed, var_14);
    for (size_t i_0 = 0; i_0 < 17; ++i_0) 
        hash(&seed, arr_6 [i_0] );
}
void test(bool var_1, int var_2, short var_3, unsigned char var_4, signed char var_5, int var_6, int var_8, int var_9, unsigned int var_10, unsigned int var_11, int zero, unsigned int arr_0 [17] , short arr_1 [17] , int arr_3 [17] , unsigned char arr_5 [17] );

int main() {
    init();
    test(var_1, var_2, var_3, var_4, var_5, var_6, var_8, var_9, var_10, var_11, zero, arr_0 , arr_1 , arr_3 , arr_5 );
    checksum();
    printf("%llu\n", seed);
}

#include <stdio.h>

unsigned long long int seed = 0;
void hash(unsigned long long int *seed, unsigned long long int const v) {
    *seed ^= v + 0x9e3779b9 + ((*seed)<<6) + ((*seed)>>2);
}

long long int var_0 = 4269893358842733080LL;
short var_1 = (short)22322;
bool var_2 = (bool)0;
signed char var_3 = (signed char)9;
int var_4 = -1896954284;
unsigned int var_5 = 3149289714U;
bool var_7 = (bool)1;
int var_8 = 1455452418;
unsigned long long int var_9 = 3664511281828824915ULL;
bool var_10 = (bool)1;
bool var_11 = (bool)1;
int var_12 = -1902808273;
unsigned long long int var_13 = 416082660528572295ULL;
unsigned long long int var_14 = 16614311286404511105ULL;
int zero = 0;
signed char var_15 = (signed char)121;
unsigned int var_16 = 279682173U;
signed char var_17 = (signed char)113;
unsigned char var_18 = (unsigned char)72;
unsigned long long int var_19 = 16592500154777249090ULL;
int var_20 = -1687612499;
bool var_21 = (bool)1;
unsigned short arr_0 [20] ;
short arr_1 [20] ;
unsigned short arr_5 [20] ;
short arr_6 [20] ;
unsigned int arr_9 [20] ;
unsigned long long int arr_10 [20] ;
int arr_11 [20] ;
int arr_12 [20] ;
signed char arr_17 [20] ;
alignas(64) unsigned int arr_2 [20] ;
alignas(32) unsigned char arr_3 [20] ;
alignas(64) unsigned long long int arr_4 [20] ;
alignas(64) bool arr_7 [20] ;
alignas(64) int arr_8 [20] ;
alignas(16) bool arr_14 [20] ;
alignas(32) int arr_15 [20] ;
alignas(64) unsigned char arr_19 [20] ;
alignas(16) int arr_24 [20] ;
alignas(16) bool arr_25 [20] ;
void init() {
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_0 [i_0] = (unsigned short)34454;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_1 [i_0] = (i_0 % 2 == 0) ? (short)-26569 : (short)-21654;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_5 [i_0] = (unsigned short)26288;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_6 [i_0] = (short)7198;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_9 [i_0] = (i_0 % 2 == 0) ? 2695368180U : 2619732909U;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_10 [i_0] = 4470518902526125940ULL;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_11 [i_0] = (i_0 % 2 == 0) ? -1463407224 : -1830879310;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_12 [i_0] = (i_0 % 2 == 0) ? 1919146908 : -193300048;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_17 [i_0] = (i_0 % 2 == 0) ? (signed char)-78 : (signed char)-95;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_2 [i_0] = (i_0 % 2 == 0) ? 3217168428U : 912797934U;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_3 [i_0] = (i_0 % 2 == 0) ? (unsigned char)108 : (unsigned char)79;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_4 [i_0] = (i_0 % 2 == 0) ? 3109827858895616143ULL : 3260082696561150768ULL;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_7 [i_0] = (i_0 % 2 == 0) ? (bool)1 : (bool)0;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_8 [i_0] = (i_0 % 2 == 0) ? 1641823419 : -748054688;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_14 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_15 [i_0] = (i_0 % 2 == 0) ? 1545696306 : -1102750443;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_19 [i_0] = (i_0 % 2 == 0) ? (unsigned char)109 : (unsigned char)177;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_24 [i_0] = (i_0 % 2 == 0) ? -1480997755 : -673874344;
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        arr_25 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)1;
}

void checksum() {
    hash(&seed, var_15);
    hash(&seed, var_16);
    hash(&seed, var_17);
    hash(&seed, var_18);
    hash(&seed, var_19);
    hash(&seed, var_20);
    hash(&seed, var_21);
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_2 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_3 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_4 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_7 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_8 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_14 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_15 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_19 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_24 [i_0] );
    for (size_t i_0 = 0; i_0 < 20; ++i_0) 
        hash(&seed, arr_25 [i_0] );
}
void test(long long int var_0, short var_1, bool var_2, signed char var_3, int var_4, unsigned int var_5, bool var_7, int var_8, unsigned long long int var_9, bool var_10, bool var_11, int var_12, unsigned long long int var_13, unsigned long long int var_14, int zero, unsigned short arr_0 [20] , short arr_1 [20] , unsigned short arr_5 [20] , short arr_6 [20] , unsigned int arr_9 [20] , unsigned long long int arr_10 [20] , int arr_11 [20] , int arr_12 [20] , signed char arr_17 [20] );

int main() {
    init();
    test(var_0, var_1, var_2, var_3, var_4, var_5, var_7, var_8, var_9, var_10, var_11, var_12, var_13, var_14, zero, arr_0 , arr_1 , arr_5 , arr_6 , arr_9 , arr_10 , arr_11 , arr_12 , arr_17 );
    checksum();
    printf("%llu\n", seed);
}

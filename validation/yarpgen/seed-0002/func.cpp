/*
yarpgen version 2.0 (build a65fa1d on 1979:12:31)
Seed: 2
Invocation: /Users/brittonr/git/compiler-lab/.tools/yarpgen/build/yarpgen -o /Users/brittonr/git/compiler-lab/validation/yarpgen/seed-0002 -s 2 --max-array-dims=1
*/
#include "init.h"
#include <algorithm>
void test(unsigned long long int var_0, unsigned int var_2, long long int var_4, unsigned int var_7, unsigned int var_10, int zero, long long int arr_0 [13] , short arr_2 [13] , signed char arr_4 [13] ) {
    /* LoopNest 3 */
    for (long long int i_0 = 1LL/*1*/; i_0 < ((((/* implicit */long long int) ((int) var_7))) - (754155750LL))/*12*/; i_0 += 4LL/*4*/) 
    {
        for (long long int i_1 = 1LL/*1*/; i_1 < ((((/* implicit */long long int) var_10)) - (2925715014LL))/*10*/; i_1 += ((std::max((arr_0 [(unsigned char)4]), (((/* implicit */long long int) ((((/* implicit */bool) ((((/* implicit */bool) arr_2 [i_0])) ? (arr_0 [(short)6]) : (((/* implicit */long long int) ((/* implicit */int) (short)-25219)))))) && (((/* implicit */bool) (-(((/* implicit */int) arr_2 [i_0 - 1])))))))))) - (1647045835088476050LL))/*2*/) 
        {
            #pragma clang loop vectorize(enable)
            #pragma clang loop interleave(enable)
            for (unsigned long long int i_2 = 2ULL/*2*/; i_2 < ((((/* implicit */unsigned long long int) ((((/* implicit */bool) (short)25219)) ? (-1318603586) : ((((!(((/* implicit */bool) 7U)))) ? (((((/* implicit */int) (short)511)) ^ (((/* implicit */int) (bool)1)))) : (((/* implicit */int) (bool)1))))))) - (18446744072390948018ULL))/*12*/; i_2 += ((((/* implicit */unsigned long long int) (-(0LL)))) + (3ULL))/*3*/) 
            {
                {
                    var_11 = ((/* implicit */short) 3050566344U);
                    var_12 = ((/* implicit */unsigned int) std::max((var_12), (((/* implicit */unsigned int) arr_4 [i_2 - 2]))));
                    var_13 *= ((/* implicit */unsigned long long int) (+(((/* implicit */int) (unsigned char)63))));
                }
            } 
        } 
    } 
    var_14 = ((/* implicit */unsigned char) ((((/* implicit */bool) (short)25230)) ? (1073217536U) : (((/* implicit */unsigned int) ((/* implicit */int) (short)18755)))));
    var_15 = ((/* implicit */short) ((((/* implicit */int) (bool)1)) < (((/* implicit */int) (bool)1))));
    var_16 ^= ((((/* implicit */unsigned int) ((/* implicit */int) (!(((/* implicit */bool) (-(4294967287U)))))))) <= (((((/* implicit */bool) std::max((var_4), (((/* implicit */long long int) (short)-25220))))) ? (((/* implicit */unsigned int) (-(((/* implicit */int) (short)-25224))))) : (((((/* implicit */bool) var_0)) ? (var_10) : (var_2))))));
}

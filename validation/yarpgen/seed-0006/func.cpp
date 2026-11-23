/*
yarpgen version 2.0 (build a65fa1d on 1979:12:31)
Seed: 6
Invocation: /Users/brittonr/git/compiler-lab/.tools/yarpgen/build/yarpgen -o /Users/brittonr/git/compiler-lab/validation/yarpgen/seed-0006 -s 6 --max-array-dims=1
*/
#include "init.h"
#include <algorithm>
void test(bool var_1, int var_2, short var_3, unsigned char var_4, signed char var_5, int var_6, int var_8, int var_9, unsigned int var_10, unsigned int var_11, int zero, unsigned int arr_0 [17] , short arr_1 [17] , int arr_3 [17] , unsigned char arr_5 [17] ) {
    var_12 = ((/* implicit */bool) ((((/* implicit */unsigned int) ((((/* implicit */bool) (~(3945502256156976709LL)))) ? (((((/* implicit */bool) var_4)) ? (((/* implicit */int) var_1)) : (var_2))) : (((/* implicit */int) ((((/* implicit */bool) var_2)) || (((/* implicit */bool) (short)8286)))))))) * (std::min((((/* implicit */unsigned int) ((((/* implicit */bool) var_2)) ? (var_8) : (var_6)))), (((var_10) + (((/* implicit */unsigned int) var_9))))))));
    /* LoopNest 3 */
    #pragma clang loop vectorize(enable)
    #pragma clang loop unroll(enable)
    for (bool i_0 = (bool)0/*0*/; i_0 < (bool)1/*1*/; i_0 += ((/* implicit */int) ((/* implicit */bool) var_10))/*1*/) 
    {
        for (unsigned char i_1 = ((((/* implicit */int) ((/* implicit */unsigned char) arr_0 [i_0]))) - (111))/*0*/; i_1 < ((((/* implicit */int) ((/* implicit */unsigned char) var_3))) - (129))/*17*/; i_1 += ((((/* implicit */int) ((/* implicit */unsigned char) var_11))) - (115))/*2*/) 
        {
            #pragma clang loop vectorize(enable)
            #pragma clang loop interleave(enable)
            #pragma clang loop unroll(enable)
            #pragma clang loop vectorize_predicate(enable)
            for (int i_2 = ((((/* implicit */int) std::min((((/* implicit */unsigned int) arr_1 [i_1])), (((unsigned int) ((((/* implicit */bool) arr_3 [i_0])) ? (var_2) : (((/* implicit */int) arr_1 [i_1])))))))) - (6626))/*0*/; i_2 < 17/*17*/; i_2 += ((((/* implicit */int) var_5)) + (89))/*4*/) 
            {
                {
                    var_13 = ((/* implicit */signed char) var_10);
                    arr_6 [i_2] = ((/* implicit */bool) (-(((/* implicit */int) (!(((/* implicit */bool) ((((/* implicit */int) (short)21811)) / (((/* implicit */int) arr_5 [i_1]))))))))));
                }
            } 
        } 
    } 
    var_14 = ((/* implicit */short) var_6);
}

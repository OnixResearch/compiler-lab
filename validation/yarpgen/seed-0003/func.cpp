/*
yarpgen version 2.0 (build a65fa1d on 1979:12:31)
Seed: 3
Invocation: /Users/brittonr/git/compiler-lab/.tools/yarpgen/build/yarpgen -o /Users/brittonr/git/compiler-lab/validation/yarpgen/seed-0003 -s 3 --max-array-dims=1
*/
#include "init.h"
#include <algorithm>
void test(long long int var_0, short var_1, bool var_2, signed char var_3, int var_4, unsigned int var_5, bool var_7, int var_8, unsigned long long int var_9, bool var_10, bool var_11, int var_12, unsigned long long int var_13, unsigned long long int var_14, int zero, unsigned short arr_0 [20] , short arr_1 [20] , unsigned short arr_5 [20] , short arr_6 [20] , unsigned int arr_9 [20] , unsigned long long int arr_10 [20] , int arr_11 [20] , int arr_12 [20] , signed char arr_17 [20] ) {
    var_15 = ((/* implicit */signed char) var_12);
    var_16 = ((/* implicit */unsigned int) ((((/* implicit */bool) ((unsigned short) (~(var_5))))) ? (((/* implicit */int) var_11)) : ((+(((/* implicit */int) ((short) var_4)))))));
    var_17 = ((/* implicit */signed char) (~(((((/* implicit */bool) ((unsigned short) var_3))) ? (((unsigned int) var_10)) : (((/* implicit */unsigned int) ((/* implicit */int) (!(var_7)))))))));
    var_18 = ((/* implicit */unsigned char) var_11);
    /* LoopSeq 1 */
    #pragma omp simd reduction(*:var_19) reduction(-:var_20) reduction(^:var_21)
    #pragma clang loop vectorize_predicate(enable)
    #pragma clang loop unroll(enable)
    for (unsigned char i_0 = ((((/* implicit */int) ((/* implicit */unsigned char) var_13))) - (134))/*1*/; i_0 < (unsigned char)18/*18*/; i_0 += ((/* implicit */int) ((/* implicit */unsigned char) var_8))/*2*/) 
    {
        arr_2 [i_0] = ((/* implicit */unsigned int) std::min((std::min((var_9), (((/* implicit */unsigned long long int) var_8)))), (((/* implicit */unsigned long long int) std::min((((/* implicit */long long int) arr_1 [i_0])), (((2305841909702066176LL) - (-2102254202406801222LL))))))));
        arr_3 [i_0] = ((/* implicit */unsigned char) ((((/* implicit */bool) std::min((((/* implicit */int) (!(((/* implicit */bool) var_3))))), (((((/* implicit */bool) arr_1 [i_0])) ? (((/* implicit */int) arr_0 [i_0])) : (((/* implicit */int) arr_0 [i_0 - 1]))))))) ? (((((/* implicit */bool) arr_1 [i_0])) ? (((var_2) ? (((/* implicit */int) var_10)) : (((/* implicit */int) var_7)))) : (((/* implicit */int) ((unsigned char) arr_1 [i_0]))))) : (((((/* implicit */int) arr_0 [i_0 + 2])) / (((/* implicit */int) arr_0 [i_0 + 1]))))));
        arr_4 [i_0] = ((/* implicit */unsigned long long int) arr_0 [i_0 + 1]);
        /* LoopSeq 3 */
        for (signed char i_1 = ((((/* implicit */int) ((/* implicit */signed char) (+(3054590318U))))) - (109))/*1*/; i_1 < ((((/* implicit */int) ((/* implicit */signed char) ((unsigned int) var_8)))) + (17))/*19*/; i_1 += ((((/* implicit */int) ((/* implicit */signed char) var_14))) + (128))/*1*/) 
        {
            arr_7 [i_0] = ((/* implicit */bool) ((unsigned long long int) std::min((arr_0 [i_0 - 1]), (arr_0 [i_0 + 1]))));
            var_19 *= ((/* implicit */unsigned long long int) std::min((((/* implicit */unsigned short) ((((/* implicit */bool) arr_6 [i_0 + 1])) || (((/* implicit */bool) ((((/* implicit */bool) 4286578688U)) ? (-1529931306) : (1529931305))))))), (arr_5 [i_0])));
            arr_8 [i_0] = std::max((((/* implicit */int) var_3)), (((((/* implicit */int) arr_5 [i_0 - 1])) - (((/* implicit */int) arr_1 [i_0])))));
            /* LoopNest 2 */
            #pragma clang loop unroll(enable)
            for (short i_2 = ((((/* implicit */int) ((/* implicit */short) var_5))) - (22770))/*0*/; i_2 < (short)20/*20*/; i_2 += ((((/* implicit */int) ((/* implicit */short) var_9))) + (30894))/*1*/) 
            {
                for (unsigned char i_3 = (unsigned char)2/*2*/; i_3 < ((((/* implicit */int) ((/* implicit */unsigned char) var_14))) - (110))/*19*/; i_3 += (unsigned char)2/*2*/) 
                {
                    {
                        arr_14 [i_0] = ((((/* implicit */bool) (-(((((/* implicit */bool) var_1)) ? (((/* implicit */long long int) ((/* implicit */int) arr_5 [i_0]))) : (var_0)))))) || (((/* implicit */bool) arr_11 [i_0])));
                        arr_15 [i_0] = ((/* implicit */int) ((((/* implicit */unsigned long long int) arr_9 [i_0])) >= (((((/* implicit */bool) (unsigned char)188)) ? (2978177496188556415ULL) : (((/* implicit */unsigned long long int) -1529931306))))));
                    }
                } 
            } 
        }
        #pragma clang loop unroll(enable)
        #pragma clang loop vectorize_predicate(enable)
        #pragma clang loop interleave(enable)
        for (int i_4 = 0/*0*/; i_4 < 20/*20*/; i_4 += 1/*1*/) 
        {
            arr_19 [i_0] = ((/* implicit */unsigned char) (~(((arr_9 [i_0]) & (((/* implicit */unsigned int) arr_11 [i_0]))))));
            var_20 -= ((/* implicit */int) ((((/* implicit */bool) ((arr_10 [i_0 + 1]) << (((var_0) - (4269893358842733034LL)))))) && (((/* implicit */bool) ((((/* implicit */unsigned long long int) var_0)) - (arr_10 [i_0 + 2]))))));
            var_21 ^= ((/* implicit */bool) (~(((/* implicit */int) ((arr_11 [(unsigned char)16]) == (arr_11 [8U]))))));
        }
        #pragma clang loop interleave(enable)
        for (signed char i_5 = ((((/* implicit */int) ((/* implicit */signed char) var_8))) - (2))/*0*/; i_5 < (signed char)20/*20*/; i_5 += ((((/* implicit */int) ((/* implicit */signed char) ((((/* implicit */int) ((((int) arr_17 [4])) >= (((int) arr_9 [10LL]))))) * (((/* implicit */int) ((((/* implicit */int) var_7)) <= (((var_10) ? (((/* implicit */int) var_2)) : (arr_12 [4])))))))))) + (2))/*2*/) 
        {
            arr_24 [i_0] = std::min((((((/* implicit */bool) 1551357096)) ? (1529931288) : (((/* implicit */int) arr_1 [i_0])))), (((((/* implicit */bool) var_3)) ? (((/* implicit */int) arr_1 [i_0])) : (((/* implicit */int) arr_1 [i_0])))));
            arr_25 [i_0] = ((/* implicit */bool) ((var_11) ? (((/* implicit */int) ((((((/* implicit */int) var_2)) == (((/* implicit */int) arr_5 [i_0])))) || (((/* implicit */bool) ((((/* implicit */int) arr_5 [i_0])) | (var_12))))))) : ((((-(arr_11 [i_0]))) | (((/* implicit */int) arr_17 [i_0]))))));
        }
    }
}

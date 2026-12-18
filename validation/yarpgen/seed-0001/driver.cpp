#include <stdio.h>

unsigned long long int seed = 0;
void hash(unsigned long long int *seed, unsigned long long int const v) {
    *seed ^= v + 0x9e3779b9 + ((*seed)<<6) + ((*seed)>>2);
}

int var_0 = 1944840317;
long long int var_2 = -1234843448744701786LL;
int var_3 = -1102015355;
short var_4 = (short)-31550;
bool var_5 = (bool)1;
long long int var_6 = -2219130025313722950LL;
int var_7 = -1791696266;
bool var_8 = (bool)1;
long long int var_9 = 2449545040646205724LL;
unsigned long long int var_10 = 5619734621936659968ULL;
bool var_11 = (bool)0;
unsigned short var_12 = (unsigned short)32695;
int zero = 0;
unsigned int var_13 = 467412274U;
unsigned char var_14 = (unsigned char)113;
bool var_15 = (bool)0;
short var_16 = (short)114;
int var_17 = -1231016414;
signed char var_18 = (signed char)92;
signed char var_19 = (signed char)46;
unsigned char var_20 = (unsigned char)255;
unsigned char var_21 = (unsigned char)53;
unsigned char var_22 = (unsigned char)16;
unsigned int var_23 = 257271953U;
int var_24 = 1581053132;
unsigned long long int var_25 = 16604861396165273537ULL;
unsigned short var_26 = (unsigned short)7197;
long long int var_27 = -3741664765133526485LL;
short var_28 = (short)-5423;
bool var_29 = (bool)1;
bool arr_0 [18] ;
long long int arr_1 [18] ;
unsigned long long int arr_2 [18] ;
bool arr_3 [18] ;
bool arr_4 [18] ;
bool arr_7 [18] ;
int arr_8 [18] ;
unsigned int arr_9 [18] ;
bool arr_10 [18] ;
bool arr_11 [18] ;
bool arr_12 [18] ;
short arr_20 [18] ;
bool arr_21 [18] ;
bool arr_23 [18] ;
int arr_24 [18] ;
unsigned short arr_25 [18] ;
int arr_26 [18] ;
unsigned long long int arr_28 [18] ;
long long int arr_31 [18] ;
int arr_32 [18] ;
int arr_33 [18] ;
unsigned long long int arr_34 [18] ;
bool arr_35 [18] ;
unsigned long long int arr_36 [18] ;
bool arr_40 [18] ;
unsigned short arr_41 [18] ;
short arr_42 [18] ;
int arr_43 [18] ;
unsigned short arr_55 [18] ;
long long int arr_64 [18] ;
unsigned char arr_73 [18] ;
alignas(16) signed char arr_13 [18] ;
alignas(16) unsigned short arr_14 [18] ;
alignas(16) long long int arr_15 [18] ;
alignas(16) unsigned short arr_16 [18] ;
alignas(16) long long int arr_17 [18] ;
alignas(64) long long int arr_18 [18] ;
alignas(16) unsigned int arr_19 [18] ;
alignas(32) int arr_22 [18] ;
alignas(64) short arr_37 [18] ;
alignas(64) int arr_38 [18] ;
alignas(64) bool arr_46 [18] ;
alignas(64) int arr_47 [18] ;
alignas(64) unsigned int arr_48 [18] ;
alignas(16) unsigned short arr_49 [18] ;
alignas(64) long long int arr_50 [18] ;
alignas(32) unsigned int arr_51 [18] ;
alignas(64) short arr_52 [18] ;
alignas(64) unsigned char arr_53 [18] ;
alignas(16) unsigned long long int arr_54 [18] ;
alignas(32) unsigned short arr_58 [18] ;
alignas(64) int arr_59 [18] ;
alignas(16) signed char arr_66 [18] ;
alignas(64) int arr_67 [18] ;
alignas(32) bool arr_71 [18] ;
alignas(32) short arr_72 [18] ;
alignas(32) unsigned short arr_75 [18] ;
alignas(16) bool arr_76 [18] ;
alignas(32) bool arr_80 [18] ;
alignas(32) int arr_81 [18] ;
alignas(16) bool arr_82 [18] ;
alignas(64) bool arr_86 [18] ;
alignas(32) unsigned char arr_87 [18] ;
alignas(64) unsigned short arr_88 [18] ;
alignas(16) long long int arr_89 [18] ;
alignas(32) short arr_90 [18] ;
alignas(64) bool arr_98 [18] ;
alignas(32) short arr_99 [18] ;
alignas(64) int arr_100 [18] ;
alignas(32) unsigned int arr_101 [18] ;
void init() {
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_0 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_1 [i_0] = 5143289699645412LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_2 [i_0] = 11149981018265548842ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_3 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_4 [i_0] = (i_0 % 2 == 0) ? (bool)1 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_7 [i_0] = (i_0 % 2 == 0) ? (bool)1 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_8 [i_0] = (i_0 % 2 == 0) ? -918772531 : 1820037532;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_9 [i_0] = 797858663U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_10 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)1;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_11 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_12 [i_0] = (bool)1;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_20 [i_0] = (short)16898;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_21 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_23 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_24 [i_0] = (i_0 % 2 == 0) ? 185231517 : 1163150084;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_25 [i_0] = (i_0 % 2 == 0) ? (unsigned short)19863 : (unsigned short)32769;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_26 [i_0] = -205949294;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_28 [i_0] = 1852845182376142460ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_31 [i_0] = 4703436035257862526LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_32 [i_0] = (i_0 % 2 == 0) ? -261955806 : 1023109773;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_33 [i_0] = (i_0 % 2 == 0) ? 1086329407 : -1751824164;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_34 [i_0] = (i_0 % 2 == 0) ? 14312849925379601127ULL : 17961577821049812728ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_35 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_36 [i_0] = 12540013384570373959ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_40 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_41 [i_0] = (unsigned short)57061;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_42 [i_0] = (short)2415;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_43 [i_0] = (i_0 % 2 == 0) ? -1321354001 : 304353883;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_55 [i_0] = (unsigned short)32154;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_64 [i_0] = -420072238647471632LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_73 [i_0] = (unsigned char)48;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_13 [i_0] = (i_0 % 2 == 0) ? (signed char)-28 : (signed char)16;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_14 [i_0] = (i_0 % 2 == 0) ? (unsigned short)23965 : (unsigned short)29553;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_15 [i_0] = (i_0 % 2 == 0) ? 1625170304652099484LL : 751814490847684736LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_16 [i_0] = (i_0 % 2 == 0) ? (unsigned short)8765 : (unsigned short)15078;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_17 [i_0] = (i_0 % 2 == 0) ? -3819138573971386834LL : 4048154844484940939LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_18 [i_0] = (i_0 % 2 == 0) ? 1509784195759611746LL : -7106167914258299254LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_19 [i_0] = (i_0 % 2 == 0) ? 493595173U : 584013415U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_22 [i_0] = (i_0 % 2 == 0) ? 167585758 : -68798024;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_37 [i_0] = (i_0 % 2 == 0) ? (short)24572 : (short)30408;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_38 [i_0] = (i_0 % 2 == 0) ? -2070904714 : 1432166819;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_46 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_47 [i_0] = (i_0 % 2 == 0) ? 1964913533 : -308185400;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_48 [i_0] = (i_0 % 2 == 0) ? 3950682359U : 3569699181U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_49 [i_0] = (i_0 % 2 == 0) ? (unsigned short)24923 : (unsigned short)30420;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_50 [i_0] = (i_0 % 2 == 0) ? 6257603595683655944LL : 7638072146974986077LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_51 [i_0] = (i_0 % 2 == 0) ? 860344030U : 4034999339U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_52 [i_0] = (i_0 % 2 == 0) ? (short)10180 : (short)-26574;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_53 [i_0] = (i_0 % 2 == 0) ? (unsigned char)72 : (unsigned char)65;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_54 [i_0] = (i_0 % 2 == 0) ? 13914593358186110830ULL : 13814543453581681379ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_58 [i_0] = (i_0 % 2 == 0) ? (unsigned short)45378 : (unsigned short)26122;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_59 [i_0] = (i_0 % 2 == 0) ? -367024076 : -1906445349;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_66 [i_0] = (i_0 % 2 == 0) ? (signed char)5 : (signed char)-45;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_67 [i_0] = (i_0 % 2 == 0) ? -472980164 : -1580171107;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_71 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)1;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_72 [i_0] = (i_0 % 2 == 0) ? (short)-30566 : (short)-665;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_75 [i_0] = (i_0 % 2 == 0) ? (unsigned short)13522 : (unsigned short)25995;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_76 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_80 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_81 [i_0] = (i_0 % 2 == 0) ? -1677446142 : -1319834470;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_82 [i_0] = (i_0 % 2 == 0) ? (bool)1 : (bool)1;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_86 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_87 [i_0] = (i_0 % 2 == 0) ? (unsigned char)89 : (unsigned char)109;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_88 [i_0] = (i_0 % 2 == 0) ? (unsigned short)32374 : (unsigned short)39913;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_89 [i_0] = (i_0 % 2 == 0) ? -4799673816109324777LL : 958777983260697421LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_90 [i_0] = (i_0 % 2 == 0) ? (short)-27148 : (short)4231;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_98 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)0;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_99 [i_0] = (i_0 % 2 == 0) ? (short)6810 : (short)-5724;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_100 [i_0] = (i_0 % 2 == 0) ? -1134355997 : 565315779;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_101 [i_0] = (i_0 % 2 == 0) ? 4259015757U : 3041309581U;
}

void checksum() {
    hash(&seed, var_13);
    hash(&seed, var_14);
    hash(&seed, var_15);
    hash(&seed, var_16);
    hash(&seed, var_17);
    hash(&seed, var_18);
    hash(&seed, var_19);
    hash(&seed, var_20);
    hash(&seed, var_21);
    hash(&seed, var_22);
    hash(&seed, var_23);
    hash(&seed, var_24);
    hash(&seed, var_25);
    hash(&seed, var_26);
    hash(&seed, var_27);
    hash(&seed, var_28);
    hash(&seed, var_29);
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_13 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_14 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_15 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_16 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_17 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_18 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_19 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_22 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_37 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_38 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_46 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_47 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_48 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_49 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_50 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_51 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_52 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_53 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_54 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_58 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_59 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_66 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_67 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_71 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_72 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_75 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_76 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_80 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_81 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_82 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_86 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_87 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_88 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_89 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_90 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_98 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_99 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_100 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_101 [i_0] );
}
void test(int var_0, long long int var_2, int var_3, short var_4, bool var_5, long long int var_6, int var_7, bool var_8, long long int var_9, unsigned long long int var_10, bool var_11, unsigned short var_12, int zero, bool arr_0 [18] , long long int arr_1 [18] , unsigned long long int arr_2 [18] , bool arr_3 [18] , bool arr_4 [18] , bool arr_7 [18] , int arr_8 [18] , unsigned int arr_9 [18] , bool arr_10 [18] , bool arr_11 [18] , bool arr_12 [18] , short arr_20 [18] , bool arr_21 [18] , bool arr_23 [18] , int arr_24 [18] , unsigned short arr_25 [18] , int arr_26 [18] , unsigned long long int arr_28 [18] , long long int arr_31 [18] , int arr_32 [18] , int arr_33 [18] , unsigned long long int arr_34 [18] , bool arr_35 [18] , unsigned long long int arr_36 [18] , bool arr_40 [18] , unsigned short arr_41 [18] , short arr_42 [18] , int arr_43 [18] , unsigned short arr_55 [18] , long long int arr_64 [18] , unsigned char arr_73 [18] );

int main() {
    init();
    test(var_0, var_2, var_3, var_4, var_5, var_6, var_7, var_8, var_9, var_10, var_11, var_12, zero, arr_0 , arr_1 , arr_2 , arr_3 , arr_4 , arr_7 , arr_8 , arr_9 , arr_10 , arr_11 , arr_12 , arr_20 , arr_21 , arr_23 , arr_24 , arr_25 , arr_26 , arr_28 , arr_31 , arr_32 , arr_33 , arr_34 , arr_35 , arr_36 , arr_40 , arr_41 , arr_42 , arr_43 , arr_55 , arr_64 , arr_73 );
    checksum();
    printf("%llu\n", seed);
}

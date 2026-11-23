#include <stdio.h>

unsigned long long int seed = 0;
void hash(unsigned long long int *seed, unsigned long long int const v) {
    *seed ^= v + 0x9e3779b9 + ((*seed)<<6) + ((*seed)>>2);
}

unsigned long long int var_0 = 17086387722306984874ULL;
unsigned long long int var_1 = 6827167304275700833ULL;
unsigned long long int var_2 = 12144212893343835925ULL;
signed char var_3 = (signed char)-119;
short var_4 = (short)-13397;
signed char var_5 = (signed char)0;
unsigned int var_6 = 3211289616U;
long long int var_7 = -7414738328180843384LL;
unsigned char var_8 = (unsigned char)6;
int var_9 = -928169555;
unsigned long long int var_10 = 12104420552608739012ULL;
unsigned long long int var_11 = 6311254584176989692ULL;
int var_12 = -1153470375;
signed char var_13 = (signed char)109;
int var_14 = -1850204562;
unsigned char var_15 = (unsigned char)94;
int var_16 = -1944529167;
int zero = 0;
int var_17 = 2115203883;
signed char var_18 = (signed char)-68;
short var_19 = (short)20105;
short var_20 = (short)30908;
unsigned int var_21 = 3104118185U;
unsigned long long int var_22 = 722586770341729216ULL;
unsigned long long int var_23 = 15814851548077308330ULL;
int var_24 = -867517783;
int var_25 = 1516383356;
int var_26 = 1563912373;
int var_27 = -1899186562;
long long int var_28 = 2254375259936912528LL;
unsigned char var_29 = (unsigned char)244;
unsigned short var_30 = (unsigned short)50523;
long long int var_31 = 8288504761682193656LL;
int var_32 = 1513972363;
int var_33 = 364529697;
unsigned short var_34 = (unsigned short)15076;
unsigned long long int var_35 = 17665096873638989375ULL;
signed char var_36 = (signed char)121;
int var_37 = 1902607485;
signed char var_38 = (signed char)-127;
unsigned long long int var_39 = 2558917269389891474ULL;
unsigned char var_40 = (unsigned char)98;
long long int var_41 = -1562876969845236133LL;
short var_42 = (short)-26509;
unsigned long long int var_43 = 807792463818797693ULL;
short var_44 = (short)14439;
int var_45 = 747280172;
signed char var_46 = (signed char)43;
unsigned char var_47 = (unsigned char)87;
unsigned int var_48 = 2292345342U;
unsigned char var_49 = (unsigned char)97;
signed char var_50 = (signed char)-106;
unsigned short var_51 = (unsigned short)35522;
short var_52 = (short)-13316;
int var_53 = 289932228;
unsigned short var_54 = (unsigned short)12499;
long long int var_55 = 1724623431023483921LL;
unsigned long long int var_56 = 17261615982342888235ULL;
unsigned int var_57 = 4293390757U;
int var_58 = -1834934726;
signed char var_59 = (signed char)-77;
signed char var_60 = (signed char)-34;
unsigned int var_61 = 1106891333U;
unsigned char var_62 = (unsigned char)153;
short var_63 = (short)-20598;
unsigned long long int var_64 = 1858373271802038561ULL;
int var_65 = 1497775427;
unsigned char var_66 = (unsigned char)155;
int var_67 = -1703872985;
unsigned char var_68 = (unsigned char)217;
signed char var_69 = (signed char)-120;
unsigned char var_70 = (unsigned char)39;
short var_71 = (short)7687;
bool var_72 = (bool)1;
unsigned char var_73 = (unsigned char)218;
signed char var_74 = (signed char)9;
bool var_75 = (bool)1;
long long int var_76 = -8512743579241562005LL;
unsigned long long int var_77 = 14865856107355510373ULL;
int var_78 = -1193462312;
signed char var_79 = (signed char)-118;
unsigned int var_80 = 1966958865U;
signed char var_81 = (signed char)-76;
unsigned int var_82 = 2667741520U;
unsigned int var_83 = 2122768961U;
signed char var_84 = (signed char)48;
int var_85 = 690444945;
unsigned int var_86 = 3435081718U;
int arr_0 [18] ;
long long int arr_1 [18] ;
int arr_2 [18] ;
long long int arr_3 [18] ;
int arr_4 [18] ;
unsigned long long int arr_5 [18] ;
long long int arr_6 [18] ;
unsigned char arr_7 [18] ;
unsigned int arr_8 [18] ;
bool arr_11 [18] ;
unsigned long long int arr_12 [18] ;
unsigned int arr_13 [18] ;
signed char arr_14 [18] ;
unsigned short arr_15 [18] ;
unsigned int arr_16 [18] ;
signed char arr_17 [18] ;
unsigned short arr_22 [18] ;
unsigned int arr_23 [18] ;
unsigned short arr_25 [18] ;
signed char arr_26 [18] ;
unsigned short arr_29 [18] ;
bool arr_32 [18] ;
int arr_33 [18] ;
int arr_35 [18] ;
unsigned char arr_36 [18] ;
unsigned char arr_37 [18] ;
unsigned short arr_38 [18] ;
short arr_39 [18] ;
unsigned long long int arr_40 [18] ;
short arr_41 [18] ;
signed char arr_42 [18] ;
unsigned int arr_44 [18] ;
short arr_45 [18] ;
signed char arr_46 [18] ;
unsigned long long int arr_53 [15] ;
unsigned long long int arr_54 [15] ;
short arr_55 [15] ;
unsigned short arr_56 [15] ;
signed char arr_58 [15] ;
unsigned short arr_59 [15] ;
int arr_60 [15] ;
short arr_67 [15] ;
unsigned long long int arr_71 [15] ;
long long int arr_73 [15] ;
alignas(32) unsigned int arr_9 [18] ;
alignas(64) unsigned long long int arr_10 [18] ;
alignas(32) unsigned int arr_18 [18] ;
alignas(32) signed char arr_19 [18] ;
alignas(32) unsigned int arr_20 [18] ;
alignas(16) bool arr_21 [18] ;
alignas(16) int arr_24 [18] ;
alignas(64) int arr_27 [18] ;
alignas(32) signed char arr_28 [18] ;
alignas(16) unsigned long long int arr_34 [18] ;
alignas(16) short arr_48 [18] ;
alignas(64) unsigned int arr_49 [18] ;
alignas(32) long long int arr_62 [15] ;
alignas(16) signed char arr_63 [15] ;
alignas(64) unsigned int arr_64 [15] ;
alignas(16) bool arr_65 [15] ;
alignas(16) int arr_68 [15] ;
alignas(64) long long int arr_69 [15] ;
alignas(16) bool arr_70 [15] ;
alignas(16) int arr_74 [15] ;
alignas(16) bool arr_75 [15] ;
alignas(64) unsigned int arr_76 [15] ;
alignas(32) unsigned char arr_77 [15] ;
alignas(32) bool arr_80 [15] ;
alignas(16) unsigned char arr_81 [15] ;
alignas(16) unsigned short arr_84 [15] ;
alignas(32) int arr_85 [15] ;
void init() {
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_0 [i_0] = -1846734003;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_1 [i_0] = -1835075134816523053LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_2 [i_0] = (i_0 % 2 == 0) ? -435524384 : -1682550547;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_3 [i_0] = 2972039461665783803LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_4 [i_0] = 891454348;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_5 [i_0] = 14295119949203453293ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_6 [i_0] = -3998233435777838627LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_7 [i_0] = (i_0 % 2 == 0) ? (unsigned char)180 : (unsigned char)214;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_8 [i_0] = (i_0 % 2 == 0) ? 1000287410U : 352256891U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_11 [i_0] = (bool)1;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_12 [i_0] = 13780715644041848887ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_13 [i_0] = 4224238006U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_14 [i_0] = (signed char)21;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_15 [i_0] = (unsigned short)7752;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_16 [i_0] = 2347293955U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_17 [i_0] = (signed char)6;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_22 [i_0] = (unsigned short)36416;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_23 [i_0] = 1986190956U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_25 [i_0] = (i_0 % 2 == 0) ? (unsigned short)26723 : (unsigned short)1520;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_26 [i_0] = (signed char)-7;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_29 [i_0] = (unsigned short)59454;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_32 [i_0] = (bool)1;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_33 [i_0] = (i_0 % 2 == 0) ? -867764167 : 511355949;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_35 [i_0] = (i_0 % 2 == 0) ? 1811440597 : 226664320;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_36 [i_0] = (unsigned char)179;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_37 [i_0] = (unsigned char)15;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_38 [i_0] = (unsigned short)39807;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_39 [i_0] = (short)26217;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_40 [i_0] = 4546152247352946004ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_41 [i_0] = (short)-24869;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_42 [i_0] = (signed char)38;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_44 [i_0] = 3009095864U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_45 [i_0] = (short)-24999;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_46 [i_0] = (signed char)21;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_53 [i_0] = 18211055416473567727ULL;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_54 [i_0] = 2412160382738000515ULL;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_55 [i_0] = (short)-10981;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_56 [i_0] = (unsigned short)1909;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_58 [i_0] = (signed char)40;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_59 [i_0] = (unsigned short)63125;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_60 [i_0] = -2088351097;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_67 [i_0] = (short)-30058;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_71 [i_0] = 7160194676018721397ULL;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_73 [i_0] = -7567082765205668355LL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_9 [i_0] = (i_0 % 2 == 0) ? 3450704351U : 3173696729U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_10 [i_0] = (i_0 % 2 == 0) ? 5217165960618895806ULL : 3854111858541051223ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_18 [i_0] = (i_0 % 2 == 0) ? 326476830U : 2199115510U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_19 [i_0] = (i_0 % 2 == 0) ? (signed char)-66 : (signed char)-4;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_20 [i_0] = (i_0 % 2 == 0) ? 1110783756U : 1244125539U;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_21 [i_0] = (i_0 % 2 == 0) ? (bool)0 : (bool)1;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_24 [i_0] = (i_0 % 2 == 0) ? -1410859168 : 1221180574;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_27 [i_0] = (i_0 % 2 == 0) ? 257059331 : 1591610295;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_28 [i_0] = (i_0 % 2 == 0) ? (signed char)121 : (signed char)-96;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_34 [i_0] = (i_0 % 2 == 0) ? 16520346655875998618ULL : 3917269525390738503ULL;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_48 [i_0] = (i_0 % 2 == 0) ? (short)23134 : (short)-15186;
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        arr_49 [i_0] = (i_0 % 2 == 0) ? 2936269826U : 591236923U;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_62 [i_0] = 8350673686132744364LL;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_63 [i_0] = (signed char)58;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_64 [i_0] = 2086863885U;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_65 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_68 [i_0] = -134475526;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_69 [i_0] = 2824769532654331979LL;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_70 [i_0] = (bool)1;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_74 [i_0] = -437227139;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_75 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_76 [i_0] = 1889617762U;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_77 [i_0] = (unsigned char)92;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_80 [i_0] = (bool)0;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_81 [i_0] = (unsigned char)115;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_84 [i_0] = (unsigned short)17824;
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        arr_85 [i_0] = -825608903;
}

void checksum() {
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
    hash(&seed, var_30);
    hash(&seed, var_31);
    hash(&seed, var_32);
    hash(&seed, var_33);
    hash(&seed, var_34);
    hash(&seed, var_35);
    hash(&seed, var_36);
    hash(&seed, var_37);
    hash(&seed, var_38);
    hash(&seed, var_39);
    hash(&seed, var_40);
    hash(&seed, var_41);
    hash(&seed, var_42);
    hash(&seed, var_43);
    hash(&seed, var_44);
    hash(&seed, var_45);
    hash(&seed, var_46);
    hash(&seed, var_47);
    hash(&seed, var_48);
    hash(&seed, var_49);
    hash(&seed, var_50);
    hash(&seed, var_51);
    hash(&seed, var_52);
    hash(&seed, var_53);
    hash(&seed, var_54);
    hash(&seed, var_55);
    hash(&seed, var_56);
    hash(&seed, var_57);
    hash(&seed, var_58);
    hash(&seed, var_59);
    hash(&seed, var_60);
    hash(&seed, var_61);
    hash(&seed, var_62);
    hash(&seed, var_63);
    hash(&seed, var_64);
    hash(&seed, var_65);
    hash(&seed, var_66);
    hash(&seed, var_67);
    hash(&seed, var_68);
    hash(&seed, var_69);
    hash(&seed, var_70);
    hash(&seed, var_71);
    hash(&seed, var_72);
    hash(&seed, var_73);
    hash(&seed, var_74);
    hash(&seed, var_75);
    hash(&seed, var_76);
    hash(&seed, var_77);
    hash(&seed, var_78);
    hash(&seed, var_79);
    hash(&seed, var_80);
    hash(&seed, var_81);
    hash(&seed, var_82);
    hash(&seed, var_83);
    hash(&seed, var_84);
    hash(&seed, var_85);
    hash(&seed, var_86);
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_9 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_10 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_18 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_19 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_20 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_21 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_24 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_27 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_28 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_34 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_48 [i_0] );
    for (size_t i_0 = 0; i_0 < 18; ++i_0) 
        hash(&seed, arr_49 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_62 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_63 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_64 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_65 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_68 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_69 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_70 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_74 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_75 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_76 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_77 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_80 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_81 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_84 [i_0] );
    for (size_t i_0 = 0; i_0 < 15; ++i_0) 
        hash(&seed, arr_85 [i_0] );
}
void test(unsigned long long int var_0, unsigned long long int var_1, unsigned long long int var_2, signed char var_3, short var_4, signed char var_5, unsigned int var_6, long long int var_7, unsigned char var_8, int var_9, unsigned long long int var_10, unsigned long long int var_11, int var_12, signed char var_13, int var_14, unsigned char var_15, int var_16, int zero, int arr_0 [18] , long long int arr_1 [18] , int arr_2 [18] , long long int arr_3 [18] , int arr_4 [18] , unsigned long long int arr_5 [18] , long long int arr_6 [18] , unsigned char arr_7 [18] , unsigned int arr_8 [18] , bool arr_11 [18] , unsigned long long int arr_12 [18] , unsigned int arr_13 [18] , signed char arr_14 [18] , unsigned short arr_15 [18] , unsigned int arr_16 [18] , signed char arr_17 [18] , unsigned short arr_22 [18] , unsigned int arr_23 [18] , unsigned short arr_25 [18] , signed char arr_26 [18] , unsigned short arr_29 [18] , bool arr_32 [18] , int arr_33 [18] , int arr_35 [18] , unsigned char arr_36 [18] , unsigned char arr_37 [18] , unsigned short arr_38 [18] , short arr_39 [18] , unsigned long long int arr_40 [18] , short arr_41 [18] , signed char arr_42 [18] , unsigned int arr_44 [18] , short arr_45 [18] , signed char arr_46 [18] , unsigned long long int arr_53 [15] , unsigned long long int arr_54 [15] , short arr_55 [15] , unsigned short arr_56 [15] , signed char arr_58 [15] , unsigned short arr_59 [15] , int arr_60 [15] , short arr_67 [15] , unsigned long long int arr_71 [15] , long long int arr_73 [15] );

int main() {
    init();
    test(var_0, var_1, var_2, var_3, var_4, var_5, var_6, var_7, var_8, var_9, var_10, var_11, var_12, var_13, var_14, var_15, var_16, zero, arr_0 , arr_1 , arr_2 , arr_3 , arr_4 , arr_5 , arr_6 , arr_7 , arr_8 , arr_11 , arr_12 , arr_13 , arr_14 , arr_15 , arr_16 , arr_17 , arr_22 , arr_23 , arr_25 , arr_26 , arr_29 , arr_32 , arr_33 , arr_35 , arr_36 , arr_37 , arr_38 , arr_39 , arr_40 , arr_41 , arr_42 , arr_44 , arr_45 , arr_46 , arr_53 , arr_54 , arr_55 , arr_56 , arr_58 , arr_59 , arr_60 , arr_67 , arr_71 , arr_73 );
    checksum();
    printf("%llu\n", seed);
}

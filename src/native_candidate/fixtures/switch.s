.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:
    cmp x0, #0
    b.eq .Lzero

    cmp x0, #3
    b.eq .Lthree
    cmn x0, #1
    b.eq .Lmaximum

    sub x0, x0, x1
    b .Lfinal
.Lzero:
    eor x2, x1, #1
    add x0, x0, x2
    b .Lfinal

.Lthree:
    eor x2, x1, #2
    eor x0, x0, x2
    b .Lfinal

.Lmaximum:
    mul x0, x0, x1
.Lfinal:
    eor x0, x0, x1, ror #47
    ret

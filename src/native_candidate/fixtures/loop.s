.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:
    and x2, x1, #1
    mov x3, #0

.Ltest:
    cmp x3, x2
    b.hs .Lfinal
    eor x4, x1, x3

    add x0, x0, x4
    add x3, x3, #1
    b .Ltest

.Lfinal:
    eor x0, x0, x1, ror #47
    ret

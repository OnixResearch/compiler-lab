.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:
    cmp x0, x1
    b.ne .Lelse

    eor x0, x0, x1
    b .Lfinal
.Lelse:
    add x0, x0, x1

.Lfinal:
    eor x0, x0, x1, ror #47
    ret

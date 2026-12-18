.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:

    orr x9, x0, x1
    add x0, x0, x1
    eor x0, x0, x1, ror #47
    cmp x9, #0
    cinc x0, x0, eq
    ret

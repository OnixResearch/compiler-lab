    .text
    .p2align 2
    .globl candidate
    .globl _candidate
    candidate:
    _candidate:
        add x0, x0, x1
        ror x2, x1, #8
        ror x2, x2, #39
        eor x0, x0, x2
        ret

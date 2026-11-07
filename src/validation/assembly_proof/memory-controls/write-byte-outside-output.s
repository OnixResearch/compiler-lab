    .text
    .p2align 2
    .globl candidate
    .globl _candidate
    candidate:
    _candidate:
        ldr x0, [x2]
        str x0, [x3]
        str x0, [x3, #1]
        eor x0, x0, x1, ror #47
        ret

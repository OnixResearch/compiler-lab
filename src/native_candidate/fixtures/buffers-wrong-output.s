.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:
    ldr x0, [x2]
    add x0, x0, x1

    str x0, [x3]
    mov x4, #1
    str x4, [x3, #8]

    ldr x0, [x2, #8]
    eor x0, x0, x1
    str x0, [x3, #16]

    eor x0, x0, x1, ror #47
    ret

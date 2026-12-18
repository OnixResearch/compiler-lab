.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:
    mov x19, #0
    ldr x0, [x2]

    add x0, x0, x1
    str x0, [x3]
    ldr x0, [x2, #8]

    eor x0, x0, x1
    str x0, [x3, #16]
    eor x0, x0, x1, ror #47
    ret

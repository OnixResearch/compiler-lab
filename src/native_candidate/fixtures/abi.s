.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:
    mov x19, #0

    add x0, x0, x1
    eor x0, x0, x1, ror #47
    ret

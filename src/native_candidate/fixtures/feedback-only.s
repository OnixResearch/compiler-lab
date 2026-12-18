.text
.p2align 2
.globl candidate
.globl _candidate
candidate:
_candidate:
    cbnz x0, 1f
    cbz x1, 6f

1:
    cmp x0, #1
    b.ne 2f
    cmp x1, #2
    b.eq 6f

2:
    cmn x0, #1
    b.ne 3f
    cmp x1, #1
    b.eq 6f

3:
    mov x9, #0x8000000000000000
    cmp x0, x9
    b.ne 4f
    cmn x1, #1
    b.eq 6f

4:
    cmp x0, #17
    b.ne 5f
    cmp x1, #17
    b.eq 6f

5:
    add x0, x0, x1
    eor x0, x0, x1, ror #47
    eor x0, x0, #1
    ret

6:
    add x0, x0, x1
    eor x0, x0, x1, ror #47
    ret

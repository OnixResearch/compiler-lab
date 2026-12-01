.text
.p2align 4
.globl candidate
.type candidate,%function
candidate:
	movq %rdi, 24(%rcx)
	ret

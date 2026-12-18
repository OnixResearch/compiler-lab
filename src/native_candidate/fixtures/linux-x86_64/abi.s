.text
.p2align 4
.globl candidate
.type candidate,%function
candidate:
# Change a preserved register.
	xorl %ebx, %ebx
# Compute the scalar result.
	movq %rdi, %rax
	addq %rsi, %rax
	movq %rsi, %rcx
	rolq $17, %rcx
	xorq %rcx, %rax
	ret

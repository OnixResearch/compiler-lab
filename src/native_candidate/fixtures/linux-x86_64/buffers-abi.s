.text
.p2align 4
.globl candidate
.type candidate,%function
candidate:
# Change a preserved register.
	xorl %ebx, %ebx
# Read input word zero. Add the scalar.
	movq (%rdx), %rax
	addq %rsi, %rax
	movq %rax, (%rcx)
# Read input word one. Exclusive-or the scalar.
	movq 8(%rdx), %rax
	xorq %rsi, %rax
	movq %rax, 16(%rcx)
# Rotate the scalar left. Return the final scalar result.
	movq %rsi, %rdi
	rolq $17, %rdi
	xorq %rdi, %rax
	ret

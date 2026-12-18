use crate::case::Case;
use std::fmt::Write;

pub(super) const ADDRESS: usize = 0x70_0000_0000;

pub(super) fn sources(
    case: &Case,
    bytes: &[u8],
    benchmark_warmups: u32,
    benchmark_samples: u32,
) -> (String, String) {
    let mut source = String::from(
        "#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n#include <sys/mman.h>\n#include <unistd.h>
#include <time.h>\nstruct checked_result { uint64_t value; uint64_t abi; };\nextern struct checked_result lab_checked_call(uint64_t, uint64_t, const uint64_t *, uint64_t *, void *);\nuintptr_t lab_saved_sp;\nstatic const unsigned char code[] = {",
    );
    for byte in bytes {
        write!(source, "{byte},").unwrap();
    }
    source.push_str("};\nstatic const uint64_t inputs[][2] = {\n");
    for [a, b] in &case.inputs {
        writeln!(source, "{{UINT64_C({a}),UINT64_C({b})}},").unwrap();
    }
    source.push_str("};\n");
    let input_len = case
        .buffers
        .as_ref()
        .map_or(0, |buffers| buffers.input.len());
    let output_len = case
        .buffers
        .as_ref()
        .map_or(0, |buffers| buffers.output_len);
    if input_len > 0 {
        source.push_str("static const uint64_t buffer_values[] = {");
        for value in &case.buffers.as_ref().expect("Buffer values exist").input {
            write!(source, "UINT64_C({value}),").unwrap();
        }
        source.push_str("};\n");
    }
    if input_len > 0 || output_len > 0 {
        source.push_str(
            r#"
static uint64_t *guarded_words(size_t page, size_t count, const uint64_t *values, int readonly) {
    unsigned char *mapping = mmap(NULL, page*3, PROT_NONE, MAP_PRIVATE|MAP_ANON, -1, 0);
    if(mapping == MAP_FAILED || mprotect(mapping+page,page,PROT_READ|PROT_WRITE)) exit(77);
    uint64_t *words = (uint64_t *)(mapping+2*page-count*sizeof(uint64_t));
    if(values) memcpy(words,values,count*sizeof(uint64_t));
    if(readonly && mprotect(mapping+page,page,PROT_READ)) exit(77);
    return words;
}
"#,
        );
    }
    writeln!(
        source,
        "int main(void) {{\nconst uintptr_t address = UINT64_C({ADDRESS});"
    )
    .unwrap();
    source.push_str(
        r#"
long page_size = sysconf(_SC_PAGESIZE);
if(page_size <= 0) return 77;
size_t page = (size_t)page_size;
size_t length = (sizeof(code)+page-1)/page*page;
void *memory = mmap((void *)address,length,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANON,-1,0);
if(memory == MAP_FAILED || (uintptr_t)memory != address) {
    fputs("Exact code address is unavailable\n",stderr);
    return 78;
}
memcpy(memory,code,sizeof(code));
__builtin___clear_cache((char *)memory,(char *)memory+sizeof(code));
if(mprotect(memory,length,PROT_READ|PROT_EXEC)) return 79;
"#,
    );
    if input_len > 0 {
        writeln!(
            source,
            "const uint64_t *input = guarded_words(page,{input_len},buffer_values,1);"
        )
        .unwrap();
    } else {
        source.push_str("const uint64_t *input = NULL;\n");
    }
    if output_len > 0 {
        writeln!(
            source,
            "uint64_t *output = guarded_words(page,{output_len},NULL,0);"
        )
        .unwrap();
    } else {
        source.push_str("uint64_t *output = NULL;\n");
    }
    source.push_str("printf(\"ADDRESS %llu\\n\",(unsigned long long)(uintptr_t)memory);\nfflush(stdout);\nfor(size_t i=0;i<sizeof(inputs)/sizeof(inputs[0]);++i) {\n");
    if output_len > 0 {
        writeln!(source, "memset(output,0,{output_len}*sizeof(uint64_t));").unwrap();
    }
    source.push_str("struct checked_result result=lab_checked_call(inputs[i][0],inputs[i][1],input,output,memory);\nprintf(\"%zu %llu %llu\",i,(unsigned long long)result.value,(unsigned long long)result.abi);\n");
    if output_len > 0 {
        writeln!(source, "for(size_t word=0;word<{output_len};++word) printf(\" %llu\",(unsigned long long)output[word]);").unwrap();
    }
    source.push_str("putchar('\\n');\nfflush(stdout);\nif(result.abi) return 86;\n}\n");
    if benchmark_samples > 0 {
        writeln!(
            source,
            r#"const size_t batch = sizeof(inputs)/sizeof(inputs[0]);
printf("BENCH-META clock=CLOCK_MONOTONIC_RAW warmups={benchmark_warmups} batch=%zu samples={benchmark_samples} reset=outside-timed-region output=outside-timed-region overhead=two-clock-reads-and-the-abi-preserving-wrapper-per-input\n",batch);
fflush(stdout);
for(unsigned long warmup=0;warmup<{benchmark_warmups};++warmup) {{
    for(size_t i=0;i<batch;++i) {{
        if({output_len}>0) memset(output,0,{output_len}*sizeof(uint64_t));
        struct checked_result result=lab_checked_call(inputs[i][0],inputs[i][1],input,output,memory);
        if(result.abi) return 86;
    }}
}}
for(unsigned long sample=0;sample<{benchmark_samples};++sample) {{
    unsigned long long total=0;
    for(size_t i=0;i<batch;++i) {{
        if({output_len}>0) memset(output,0,{output_len}*sizeof(uint64_t));
        struct timespec start,end;
        if(clock_gettime(CLOCK_MONOTONIC_RAW,&start)) return 87;
        struct checked_result result=lab_checked_call(inputs[i][0],inputs[i][1],input,output,memory);
        if(clock_gettime(CLOCK_MONOTONIC_RAW,&end)) return 87;
        if(result.abi) return 86;
        total += (unsigned long long)(end.tv_sec-start.tv_sec)*1000000000ULL;
        total += (unsigned long long)(end.tv_nsec-start.tv_nsec);
    }}
    printf("BENCH %lu %zu %llu\n",sample,batch,total);
    fflush(stdout);
}}
"#,
        )
        .unwrap();
    }
    source.push_str("return 0;\n}\n");
    (source, checked_call())
}

/// The native wrapper that detects a change to preserved ABI state.
fn checked_call() -> String {
    if cfg!(target_arch = "x86_64") {
        x86_64_checked_call()
    } else {
        aarch64_checked_call()
    }
}

fn aarch64_checked_call() -> String {
    let mut assembly = String::from(
        "#ifdef __APPLE__\n#define SYM(x) _##x\n#else\n#define SYM(x) x\n#endif\n.text\n.p2align 2\n.globl SYM(lab_checked_call)\nSYM(lab_checked_call):\nsub sp,sp,#192\n",
    );
    for (index, register) in (18..=30).enumerate() {
        writeln!(assembly, "str x{register},[sp,#{}]", index * 8).unwrap();
    }
    for (index, register) in (8..=15).enumerate() {
        writeln!(assembly, "str d{register},[sp,#{}]", 112 + index * 8).unwrap();
    }
    assembly.push_str("mrs x9,fpcr\nstr x9,[sp,#176]\n");
    assembly.push_str(&saved_sp_address());
    assembly.push_str("mov x10,sp\nstr x10,[x9]\nmov x9,#0x5a5a\n");
    for register in 19..=29 {
        writeln!(assembly, "mov x{register},x9").unwrap();
    }
    for register in 8..=15 {
        writeln!(assembly, "fmov d{register},x9").unwrap();
    }
    assembly.push_str("blr x4\n");
    assembly.push_str(&saved_sp_address());
    assembly.push_str("ldr x9,[x9]\nmov x1,sp\neor x1,x1,x9\nmov sp,x9\nmov x9,#0x5a5a\n");
    for register in 19..=29 {
        writeln!(assembly, "eor x10,x{register},x9\norr x1,x1,x10").unwrap();
    }
    for register in 8..=15 {
        writeln!(
            assembly,
            "fmov x10,d{register}\neor x10,x10,x9\norr x1,x1,x10"
        )
        .unwrap();
    }
    assembly.push_str("#ifdef __APPLE__\nldr x10,[sp]\neor x10,x10,x18\norr x1,x1,x10\n#endif\nmrs x9,fpcr\nldr x10,[sp,#176]\neor x9,x9,x10\norr x1,x1,x9\nmsr fpcr,x10\n");
    for (index, register) in (8..=15).enumerate() {
        writeln!(assembly, "ldr d{register},[sp,#{}]", 112 + index * 8).unwrap();
    }
    for (index, register) in (18..=30).enumerate() {
        writeln!(assembly, "ldr x{register},[sp,#{}]", index * 8).unwrap();
    }
    assembly.push_str("add sp,sp,#192\nret\n");
    assembly
}

/// SysV AMD64 preserves RBX, RBP, R12-R15, MXCSR control bits, and the x87
/// control word. The candidate must restore RSP and return with DF clear.
/// The frame uses RSP offsets because RBP itself is under test.
fn x86_64_checked_call() -> String {
    String::from(
        r#".text
.p2align 4
.globl lab_checked_call
.type lab_checked_call,@function
lab_checked_call:
	pushq %rbx
	pushq %rbp
	pushq %r12
	pushq %r13
	pushq %r14
	pushq %r15
	subq $56, %rsp
	movq %rsp, lab_saved_sp(%rip)
	stmxcsr 8(%rsp)
	fnstcw 12(%rsp)
	cld
	movq %r8, %r11
	movabsq $0x5a5a5a5a5a5a5a5a, %r9
	movq %r9, %rbx
	movq %r9, %rbp
	movq %r9, %r12
	movq %r9, %r13
	movq %r9, %r14
	movq %r9, %r15
	callq *%r11
	xorl %r10d, %r10d
	movq lab_saved_sp(%rip), %r11
	cmpq %r11, %rsp
	je 1f
	orq $1, %r10
1:
	movq %r11, %rsp
	movq %rax, 16(%rsp)
	pushfq
	popq %r11
	testq $0x400, %r11
	je 2f
	orq $16, %r10
2:
	movabsq $0x5a5a5a5a5a5a5a5a, %r11
	cmpq %r11, %rbx
	je 3f
	orq $2, %r10
3:
	cmpq %r11, %rbp
	je 4f
	orq $2, %r10
4:
	cmpq %r11, %r12
	je 5f
	orq $2, %r10
5:
	cmpq %r11, %r13
	je 6f
	orq $2, %r10
6:
	cmpq %r11, %r14
	je 7f
	orq $2, %r10
7:
	cmpq %r11, %r15
	je 8f
	orq $2, %r10
8:
	stmxcsr 24(%rsp)
	movl 8(%rsp), %r11d
	cmpl 24(%rsp), %r11d
	je 9f
	orq $4, %r10
9:
	fnstcw 24(%rsp)
	movzwl 12(%rsp), %r11d
	movzwl 24(%rsp), %r9d
	cmpl %r9d, %r11d
	je 10f
	orq $8, %r10
10:
	ldmxcsr 8(%rsp)
	fldcw 12(%rsp)
	movq 16(%rsp), %rax
	movq %r10, %rdx
	addq $56, %rsp
	popq %r15
	popq %r14
	popq %r13
	popq %r12
	popq %rbp
	popq %rbx
	retq
.size lab_checked_call, .-lab_checked_call
"#,
    )
}

fn saved_sp_address() -> String {
    String::from(
        "#ifdef __APPLE__\nadrp x9,SYM(lab_saved_sp)@PAGE\nadd x9,x9,SYM(lab_saved_sp)@PAGEOFF\n#else\nadrp x9,SYM(lab_saved_sp)\nadd x9,x9,:lo12:SYM(lab_saved_sp)\n#endif\n",
    )
}

use crate::case::Case;
use std::fmt::Write;

pub(super) fn render(
    mut script: String,
    case: &Case,
    stack_read_bytes: usize,
    control: super::KernelControl,
) -> String {
    let mut call = String::new();
    let mut state = String::new();
    let mut result = String::new();
    let mut readable = String::new();
    let mut writable = String::new();
    let mut frame = String::new();
    if let Some(buffers) = &case.buffers {
        let input_bytes = buffers.input.len() * 8;
        let output_bytes = if matches!(control, super::KernelControl::NarrowedBufferClaim) {
            buffers.output_len * 8 - 1
        } else {
            buffers.output_len * 8
        };
        write!(call, "/\\ aligned 8 inputpointer /\\ aligned 8 outputpointer /\\ nonoverlapping (inputpointer,{input_bytes}) (outputpointer,{output_bytes})").unwrap();
        for (pointer, size) in [
            ("inputpointer", input_bytes),
            ("outputpointer", output_bytes),
        ] {
            if size != 0 {
                write!(call, " /\\ nonoverlapping ({pointer},{size}) (word pc,@@SIZE@@) /\\ nonoverlapping ({pointer},{size}) (word_sub stackpointer (word 1048576),{stack_read_bytes})").unwrap();
            }
        }
        if input_bytes != 0 {
            write!(readable, ";(inputpointer,{input_bytes})").unwrap();
        }
        for (index, value) in buffers.input.iter().enumerate() {
            write!(
                state,
                " /\\ read (memory :> bytes64 {}) s = word {value}",
                address("inputpointer", index)
            )
            .unwrap();
        }
        for index in 0..buffers.output_len {
            let pointer = address("outputpointer", index);
            write!(state, " /\\ read (memory :> bytes64 {pointer}) s = word 0").unwrap();
            write!(result, "read (memory :> bytes64 {pointer}) s = EL {index} (lab_eval_output lab_case x y) /\\ ").unwrap();
        }
        if output_bytes != 0 {
            write!(writable, ";(outputpointer,{output_bytes})").unwrap();
            write!(
                frame,
                " ,, MAYCHANGE [memory :> bytes (outputpointer,{output_bytes})]"
            )
            .unwrap();
        }
    }
    for (marker, value) in [
        (
            "@@EXTRA_PARAMETERS@@",
            if case.buffers.is_some() {
                " inputpointer outputpointer"
            } else {
                ""
            },
        ),
        ("@@BUFFER_CALL_PRE@@", call.as_str()),
        (
            "@@BUFFER_ARGUMENTS@@",
            if case.buffers.is_some() {
                ";inputpointer;outputpointer"
            } else {
                ""
            },
        ),
        ("@@BUFFER_STATE_PRE@@", state.as_str()),
        ("@@BUFFER_RESULT@@", result.as_str()),
        ("@@BUFFER_READ_RANGES@@", readable.as_str()),
        ("@@BUFFER_WRITE_RANGES@@", writable.as_str()),
        ("@@BUFFER_FRAME@@", frame.as_str()),
    ] {
        script = script.replace(marker, value);
    }
    script
}

pub(super) const WITNESS_INPUT_ADDRESS: u64 = 4096;
pub(super) const WITNESS_OUTPUT_ADDRESS: u64 = 8192;
pub(super) const WITNESS_STACK_ADDRESS: u64 = 0xFFF0_0000;
const WITNESS_STACK_BYTES: usize = 1_048_576;

/// The address premises of a buffered claim, instantiated at one concrete layout.
/// The artifact theorem keeps its pointers symbolic, so this witness shows that the
/// alignment and disjointness premises admit at least one real layout.
pub(super) fn witness(
    case: &Case,
    code_address: usize,
    code_bytes: usize,
    stack_read_bytes: usize,
    control: super::KernelControl,
) -> String {
    let Some(buffers) = &case.buffers else {
        return String::new();
    };
    let input_bytes = buffers.input.len() * 8;
    let output_bytes = buffers.output_len * 8;
    let output = if matches!(control, super::KernelControl::ContradictoryBufferWitness) {
        WITNESS_STACK_ADDRESS + 0x100
    } else {
        WITNESS_OUTPUT_ADDRESS
    };
    let mut script = String::new();
    write!(
        script,
        "\nlet lab_witness_input = `word {WITNESS_INPUT_ADDRESS}:int64`;;\n\
         let lab_witness_output = `word {output}:int64`;;\n\
         let lab_witness_code = `word {code_address}:int64`;;\n\
         let lab_witness_stack = `word {WITNESS_STACK_ADDRESS}:int64`;;\n"
    )
    .unwrap();
    let aligned = |name: &str, pointer: u64| {
        format!(
            "lab_witness_accept \"{name}\"\n  (prove (`aligned 8 (word {pointer}:int64)`,\n     \
             REWRITE_TAC[aligned; DIMINDEX_64; VAL_WORD; DIVIDES_MOD] THEN\n     \
             lab_retain_goal \"buffer-witness-{name}\" THEN\n     \
             TRY(CONV_TAC NUM_REDUCE_CONV)))"
        )
    };
    let mut premises = Vec::new();
    premises.push(aligned("input-aligned", WITNESS_INPUT_ADDRESS));
    premises.push(aligned("output-aligned", output));
    for (name, left, left_bytes, right, right_bytes) in [
        (
            "input-output",
            WITNESS_INPUT_ADDRESS,
            input_bytes,
            output,
            output_bytes,
        ),
        (
            "input-code",
            WITNESS_INPUT_ADDRESS,
            input_bytes,
            code_address as u64,
            code_bytes,
        ),
        (
            "output-code",
            output,
            output_bytes,
            code_address as u64,
            code_bytes,
        ),
        (
            "input-stack",
            WITNESS_INPUT_ADDRESS,
            input_bytes,
            WITNESS_STACK_ADDRESS,
            stack_read_bytes,
        ),
        (
            "output-stack",
            output,
            output_bytes,
            WITNESS_STACK_ADDRESS,
            stack_read_bytes,
        ),
    ] {
        premises.push(format!(
            "lab_witness_accept \"{name}\"\n  (prove (`nonoverlapping \
             (word {left}:int64,{left_bytes}) (word {right}:int64,{right_bytes})`,\n   \
             REWRITE_TAC[NONOVERLAPPING; GSYM WORD_ADD; WORD_EQ; CONG; DIMINDEX_64] THEN\n   \
             REPEAT STRIP_TAC THEN\n   \
             lab_retain_goal \"buffer-witness-{name}\" THEN\n   \
             TRY(SUBGOAL_THEN `{left} + i < 2 EXP 64 /\\ {right} + j < 2 EXP 64` ASSUME_TAC THENL\n    \
             [CONV_TAC NUM_REDUCE_CONV THEN ASM_ARITH_TAC;\n     \
              UNDISCH_TAC `({left} + i) MOD (2 EXP 64) = ({right} + j) MOD (2 EXP 64)` THEN\n     \
              ASM_SIMP_TAC[MOD_LT] THEN ASM_ARITH_TAC])))"
        ));
    }
    let premises = premises.join(";\n   ");
    write!(
        script,
        "let lab_witness_accept name th =\n  Printf.printf \"\\nCOMPILER_LAB_BUFFER_WITNESS:%s\\n%!\" name;\n  th;;\n\
         let lab_witness_theorems =\n  try [\n   {premises}\n  ] with Failure detail ->\n           Printf.printf \"\\nCOMPILER_LAB_BUFFER_WITNESS_REJECT:%s\\n%!\" detail;\n           failwith \"Buffer witness rejected\";;\n\
         Printf.printf \"\\nCOMPILER_LAB_BUFFER_WITNESS_ACCEPT:@@IDENTITY@@:%d\\n%!\"\n  \
         (length lab_witness_theorems);;\n",
    )
    .unwrap();
    script
}

pub(super) fn witness_count(case: &Case) -> usize {
    match &case.buffers {
        Some(_) => 7,
        None => 0,
    }
}

fn address(pointer: &str, index: usize) -> String {
    if index == 0 {
        pointer.to_owned()
    } else {
        format!("(word_add {pointer} (word {}))", index * 8)
    }
}

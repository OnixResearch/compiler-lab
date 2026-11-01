use crate::case::Case;
use std::fmt::Write;

pub(super) fn render(mut script: String, case: &Case, stack_read_bytes: usize) -> String {
    let mut call = String::new();
    let mut state = String::new();
    let mut result = String::new();
    let mut readable = String::new();
    let mut writable = String::new();
    let mut frame = String::new();
    if let Some(buffers) = &case.buffers {
        let input_bytes = buffers.input.len() * 8;
        let output_bytes = buffers.output_len * 8;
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

fn address(pointer: &str, index: usize) -> String {
    if index == 0 {
        pointer.to_owned()
    } else {
        format!("(word_add {pointer} (word {}))", index * 8)
    }
}

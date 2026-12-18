use anyhow::Result;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    AbiParam, BlockArg, Function, InstBuilder, Signature, UserFuncName, Value, ValueLabel, types,
};
use cranelift_codegen::isa::TargetFrontendConfig;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};

pub const VALUE_COUNT: usize = 96;
pub const SUBJECT: &str = "pressure-loop-v1";

const INITIAL_STEP: u64 = 0x9e37_79b9_7f4a_7c15;
const ROUND_STEP: u64 = 0xd1b5_4a32_d192_ed03;
const MULTIPLIER: u64 = 0x94d0_49bb_1331_11eb;
const NEIGHBOR_DISTANCE: usize = 37;

pub fn reference(a: u64, b: u64) -> u64 {
    let mut states: [u64; VALUE_COUNT] = std::array::from_fn(|position| {
        a.wrapping_add(INITIAL_STEP.wrapping_mul(position as u64 + 1))
    });
    let mut scratch = [0_u64; VALUE_COUNT];
    let mut current = &mut states;
    let mut next = &mut scratch;
    let count = (b & 7) + 1;
    for index in 0..count {
        for (position, output) in next.iter_mut().enumerate() {
            let neighbor = current[(position + NEIGHBOR_DISTANCE) % VALUE_COUNT]
                .rotate_left((position % 63 + 1) as u32);
            let round = b
                .wrapping_add(index)
                .wrapping_add(ROUND_STEP.wrapping_mul(position as u64 + 1));
            *output = (current[position].wrapping_add(neighbor) ^ round)
                .wrapping_mul(MULTIPLIER)
                .rotate_left(((position * 11 + 7) % 63 + 1) as u32);
        }
        std::mem::swap(&mut current, &mut next);
    }
    let mut result = b;
    for &state in current.iter() {
        result = result.rotate_left(9).wrapping_add(state);
    }
    result
}

pub(super) fn build_function(config: TargetFrontendConfig) -> Result<Function> {
    let mut signature = Signature::new(config.default_call_conv);
    signature
        .params
        .extend([AbiParam::new(types::I64), AbiParam::new(types::I64)]);
    signature.returns.push(AbiParam::new(types::I64));
    let mut function = Function::with_name_signature(UserFuncName::user(0, 0), signature);
    function.collect_debug_info();
    let mut context = FunctionBuilderContext::new();
    {
        let mut builder = FunctionBuilder::new(&mut function, &mut context);
        let entry = builder.create_block();
        let header = builder.create_block();
        let body = builder.create_block();
        let exit = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        let states: [Value; VALUE_COUNT] =
            std::array::from_fn(|_| builder.append_block_param(header, types::I64));
        let index = builder.append_block_param(header, types::I64);

        builder.switch_to_block(entry);
        let a = builder.block_params(entry)[0];
        let b = builder.block_params(entry)[1];
        let zero = builder.ins().iconst(types::I64, 0);
        let one = builder.ins().iconst(types::I64, 1);
        let mask = builder.ins().iconst(types::I64, 7);
        let low_bits = builder.ins().band(b, mask);
        let count = builder.ins().iadd(low_bits, one);
        let initial: [BlockArg; VALUE_COUNT + 1] = std::array::from_fn(|position| {
            if position == VALUE_COUNT {
                zero.into()
            } else {
                let seed = INITIAL_STEP.wrapping_mul(position as u64 + 1);
                let constant = builder.ins().iconst(types::I64, seed as i64);
                builder.ins().iadd(a, constant).into()
            }
        });
        builder.ins().jump(header, &initial);

        builder.switch_to_block(header);
        // Each label follows one header value through its actual allocation ranges.
        for (position, &state) in states.iter().enumerate() {
            builder.set_val_label(state, ValueLabel::from_u32(position as u32));
        }
        let more = builder.ins().icmp(IntCC::UnsignedLessThan, index, count);
        builder.ins().brif(more, body, &[], exit, &[]);

        builder.switch_to_block(body);
        let round_base = builder.ins().iadd(b, index);
        let multiplier = builder.ins().iconst(types::I64, MULTIPLIER as i64);
        // Use only old header states. The distant second use retains live values.
        let updates: [BlockArg; VALUE_COUNT + 1] = std::array::from_fn(|position| {
            if position == VALUE_COUNT {
                builder.ins().iadd(index, one).into()
            } else {
                let neighbor_shift = builder.ins().iconst(types::I64, (position % 63 + 1) as i64);
                let neighbor = builder.ins().rotl(
                    states[(position + NEIGHBOR_DISTANCE) % VALUE_COUNT],
                    neighbor_shift,
                );
                let combined = builder.ins().iadd(states[position], neighbor);
                let round_constant = ROUND_STEP.wrapping_mul(position as u64 + 1);
                let constant = builder.ins().iconst(types::I64, round_constant as i64);
                let round = builder.ins().iadd(round_base, constant);
                let mixed = builder.ins().bxor(combined, round);
                let product = builder.ins().imul(mixed, multiplier);
                let shift = builder
                    .ins()
                    .iconst(types::I64, ((position * 11 + 7) % 63 + 1) as i64);
                builder.ins().rotl(product, shift).into()
            }
        });
        builder.ins().jump(header, &updates);

        builder.switch_to_block(exit);
        let reduction_shift = builder.ins().iconst(types::I64, 9);
        let mut result = b;
        for state in states {
            let rotated = builder.ins().rotl(result, reduction_shift);
            result = builder.ins().iadd(rotated, state);
        }
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(config);
    }
    Ok(function)
}

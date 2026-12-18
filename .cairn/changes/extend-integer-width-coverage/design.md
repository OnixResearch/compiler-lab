# Extend integer width coverage

## Decisions

Use the [narrow operation contract](../../../src/integer.rs#L135-L150). Truncate both operands first. The operation selects signed or unsigned arithmetic. A separate bit selects result extension. Mask shifts by the narrow width minus one. Keep the existing checksum fold.

Give the new profile its own case discriminator. Store each word as named `hi` and `lo` limbs with 16 hex digits each. Limb names define numeric significance on every host. 

Start with bounded straight-line add, sub, xor, and left shift. Use modulo 2^128 arithmetic and mask shift counts by 127. Both inputs, immediates, accumulator, saved values, and final result use both limbs. Return the final word without a fold.

Use a two-limb reference with explicit carry, borrow, and shifts across the limb boundary. Compile a separate Rust `u128` implementation. Pass and return limbs through a fixed word buffer, not an assumed C `u128` ABI. Record the exact input row and limb for each difference.

## Rejected Alternatives

A 128-bit temporary followed by a 64-bit cast cannot expose loss of the high input. A low-word checksum can hide the same error.

## Verification

For each narrow width, add one to the largest positive signed value. Check the complete 64-bit accumulator after sign extension and zero extension. Check count `width` and `width + 1` for masked shifts.

Use equal low limbs with different high limbs. Include carry from all low bits set, borrow from zero, and shifts by 63, 64, and 127. Inject loss of the high input and loss of the high output separately. Replay both original and reduced cases.

## Risks and Limits

Some consumers assume one word per result. Dispatch on the case version before decode. A missing wide emitter is unsupported, not evidence for the new width.

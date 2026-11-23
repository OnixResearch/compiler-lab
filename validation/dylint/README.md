# Dylint effect and proposal pilot

This lane runs the pinned Dylint `non_local_effect_before_unhandled_error` example lint and a small `manual_answer` proposal lint on a frozen fixture.
The lane is default off.

The sources come from Dylint v6.4.0 at the [upstream example](https://github.com/trailofbits/dylint/tree/v6.4.0/examples/general/non_local_effect_before_unhandled_error).
The upstream repository is Apache-2.0 or MIT. The [licenses](LICENSES/) are retained.
The effect lint flags calls that do a non-local effect before returning an error when the caller does not handle the result.
The manual-answer lint suggests replacing `41 + 1` with `42`.

The runner checks 5 effect warnings and 1 manual warning.
The proposal gate applies the suggestion to a copy and compares the program output.
The lane does not run a bulk fix.
The effect lint loop, cross-crate, and work-limit gaps stay documented in its source.

The setup installs the pinned toolchain and Dylint binaries.
The runner resolves the lint library and the fixture. It records the diagnostics and suggestions and checks the controls.

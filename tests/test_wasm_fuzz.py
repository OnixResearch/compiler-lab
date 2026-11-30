"""Typed observations for the three Wasm engines and the numeric fault control."""

import unittest

from validation.wasm_fuzz.observations import fault_words, observe, verdict


def result(stdout="", stderr="", status=0, engine="cranelift", bits=32):
    return observe({"exit": status, "stdout": stdout, "stderr": stderr}, engine, "f", bits)


class WasmResultsTest(unittest.TestCase):
    def test_typed_word_agreement_includes_wasmi_fuel_banner(self):
        reference = result("-1\n")
        interpreter = result("fuel consumed: 30, fuel remaining: 9970\n4294967295\n", engine="wasmi")
        self.assertEqual(verdict([reference, reference, interpreter]), "matched-word")
        self.assertEqual(fault_words(reference, interpreter)["altered_winch"], 0)
        self.assertEqual(result("-1", bits=64)["value"], 2**64 - 1)

    def test_success_needs_exactly_one_word_of_the_declared_width(self):
        for out in ("", "0.0", "0\n1", "ignored\n3", "4294967296", "-2147483649"):
            with self.subTest(out=out):
                observation = result(out)
                self.assertEqual(observation["kind"], "invalid-result")
                self.assertIsNone(fault_words(observation, observation))

    def test_matching_traps_cannot_satisfy_the_numeric_predicate(self):
        trap = "wasm `unreachable` instruction executed"
        cranelift = result(stderr=f"    2: wasm trap: {trap}\n\n", status=134)
        wasmi = result(stderr=f"Error: failed during execution of f: {trap}\n", status=1, engine="wasmi")
        self.assertEqual(verdict([cranelift, cranelift, wasmi]), "matched-trap")
        self.assertIsNone(fault_words(cranelift, cranelift))
        self.assertIsNone(fault_words(result("3"), wasmi))

    def test_engine_failure_is_not_a_trap_or_a_return(self):
        error = result("0", "Error: cannot open unreachable.wasm", 1)
        self.assertEqual(verdict([error, error, error]), "error")
        self.assertIsNone(fault_words(error, error))

    def test_fuel_is_not_agreement_and_cannot_mask_a_disagreement(self):
        limited = result(stderr="2: wasm trap: all fuel consumed by WebAssembly\n\n", status=134)
        self.assertEqual(verdict([limited] * 3), "inconclusive-fuel")
        self.assertEqual(verdict([limited, result("0"), result("0")]), "inconclusive-fuel")
        self.assertEqual(verdict([limited, result("0"), result("1")]), "mismatch")
        self.assertIsNone(fault_words(limited, limited))
        self.assertIsNone(fault_words(result("0"), result("1")))
        at_start = result(stderr="Error: failed to instantiate and start the Wasm module: all fuel consumed by WebAssembly\n",
                          status=1, engine="wasmi")
        self.assertEqual(at_start, limited)

    def test_every_engine_contributes_to_each_comparison(self):
        for index in range(3):
            engines = [result("7")] * 3
            engines[index] = result("5")
            self.assertEqual(verdict(engines), "mismatch")

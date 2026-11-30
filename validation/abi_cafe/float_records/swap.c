/* Negative control: change only the first two return fields after the callback. */
#undef carry5
Float5 carry5(Float5 value) {
    Float5 result = abi_original_carry5(value);
    float first = result.a;
    result.a = result.b;
    result.b = first;
    return result;
}

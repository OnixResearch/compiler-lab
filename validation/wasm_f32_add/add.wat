(module
  (func (export "add_bits") (param i32 i32) (result i32)
    local.get 0
    f32.reinterpret_i32
    local.get 1
    f32.reinterpret_i32
    f32.add
    i32.reinterpret_f32))

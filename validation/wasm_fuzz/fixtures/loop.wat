(module
  (func (export "f") (param i32 i32) (result i32)
    (local i64)
    (loop $l
      (local.set 2 (i64.add (local.get 2) (i64.const 1)))
      (br_if $l (i64.lt_u (local.get 2) (i64.const 100000000)))
    )
    (local.get 0)
  )
)

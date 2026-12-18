hw.module @signed_scale_direct(in %x : i64, in %y : i64, out out : i64) {
  %c63 = hw.constant 63 : i64
  %shift = comb.and %y, %c63 : i64
  %result = comb.shrs %x, %shift : i64
  hw.output %result : i64
}

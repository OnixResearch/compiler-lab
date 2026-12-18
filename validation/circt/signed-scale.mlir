module {
  func.func @signed_scale(%x: i64, %y: i64) -> i64 {
    %c63 = arith.constant 63 : i64
    %shift = arith.andi %y, %c63 : i64
    %result = arith.shrsi %x, %shift : i64
    return %result : i64
  }
}

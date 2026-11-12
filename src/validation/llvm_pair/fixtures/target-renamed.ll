target datalayout = "e-m:e-i8:8:32-i16:16:32-i64:64-i128:128-n32:64-S128"
target triple = "aarch64-unknown-linux-gnu"

define i64 @scaled_target(i64 %a, i64 %b) {
  %sum = add i64 %a, %b
  %scaled = mul i64 %sum, 4
  ret i64 %scaled
}

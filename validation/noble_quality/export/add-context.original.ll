; ngraph-llvm-i64/0 module: one straight-line function, no memory, no calls
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

define i64 @noble_i64(i64 noundef %a0, i64 noundef %a1) {
entry:
  %v2 = mul i64 %a0, %a1
  %v3 = xor i64 %v2, %a0
  %v4 = xor i64 %a0, %v3
  %v5 = add i64 %v4, %a1
  ret i64 %v5
}

target datalayout = "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32"
target triple = "arm64-apple-macosx14.0.0"

define i64 @probe(i64 %a, i64 %b) {
  %divided = sdiv i64 %b, %b
  ret i64 %divided
}

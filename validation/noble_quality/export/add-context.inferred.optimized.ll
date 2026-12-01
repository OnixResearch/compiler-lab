; ModuleID = '/Users/brittonr/git/compiler-lab/validation/noble_quality/export/add-context.inferred.candidate.ll'
source_filename = "/Users/brittonr/git/compiler-lab/validation/noble_quality/export/add-context.inferred.candidate.ll"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-linux-gnu"

; Function Attrs: mustprogress nofree norecurse nosync nounwind willreturn memory(none)
define noundef i64 @noble_i64(i64 noundef %a0, i64 noundef %a1) local_unnamed_addr #0 {
entry:
  %v21 = add i64 %a0, 1
  %v3 = mul i64 %v21, %a1
  ret i64 %v3
}

attributes #0 = { mustprogress nofree norecurse nosync nounwind willreturn memory(none) }

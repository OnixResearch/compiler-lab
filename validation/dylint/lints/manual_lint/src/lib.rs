#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_ast;
extern crate rustc_errors;
extern crate rustc_hir;

use clippy_utils::diagnostics::span_lint_and_then;
use rustc_ast::LitKind;
use rustc_errors::Applicability;
use rustc_hir::{BinOpKind, Expr, ExprKind};
use rustc_lint::{LateContext, LateLintPass};

dylint_linting::declare_late_lint! {
    pub MANUAL_ANSWER,
    Warn,
    "manual answer expression"
}

impl<'tcx> LateLintPass<'tcx> for ManualAnswer {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'_>) {
        let ExprKind::Binary(operation, left, right) = expr.kind else {
            return;
        };
        if operation.node != BinOpKind::Add {
            return;
        }
        let (ExprKind::Lit(left_literal), ExprKind::Lit(right_literal)) = (left.kind, right.kind)
        else {
            return;
        };
        let (LitKind::Int(left_value, _), LitKind::Int(right_value, _)) =
            (left_literal.node, right_literal.node)
        else {
            return;
        };
        if left_value.get() != 41 || right_value.get() != 1 {
            return;
        }
        span_lint_and_then(
            cx,
            MANUAL_ANSWER,
            expr.span,
            "manual answer expression",
            |diagnostic| {
                diagnostic.span_suggestion(
                    expr.span,
                    "replace with the answer",
                    "42",
                    Applicability::MachineApplicable,
                );
            },
        );
    }
}

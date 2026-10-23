use super::split_mutant_name;
use anyhow::{Context, Result, ensure};
use quote::ToTokens;
use std::collections::BTreeMap;
use syn::{Expr, Item, Stmt, parse_quote};

pub(super) struct Expansion {
    pub source: String,
    pub properties: BTreeMap<(String, u32), Vec<String>>,
}

pub(super) fn expand(source: &str) -> Result<Expansion> {
    let mut file = syn::parse_file(source).context("Parse the upstream runtime expansion")?;
    let mut properties = BTreeMap::new();
    for item in &mut file.items {
        let Item::Mod(module) = item else { continue };
        let Some((_, items)) = &mut module.content else {
            continue;
        };
        for item in items.iter_mut() {
            let Item::Fn(function) = item else { continue };
            let Some((name, mutant)) = split_mutant_name(&function.sig.ident.to_string(), true)
            else {
                continue;
            };
            let seed = blake3::hash(format!("{source}\n{name}\n{mutant}").as_bytes());
            let seed_bytes = seed.as_bytes().iter();
            let replacement: Expr = parse_quote! {
                ::verus_spec_check::proptest::test_runner::TestRunner::new_with_rng(
                    cfg,
                    ::verus_spec_check::proptest::test_runner::TestRng::from_seed(
                        ::verus_spec_check::proptest::test_runner::RngAlgorithm::ChaCha,
                        &[#(#seed_bytes),*],
                    ),
                )
            };
            let mut constructor_found = false;
            let mut run_found = false;
            let mut clauses = Vec::new();
            let mut statements = Vec::new();
            for mut statement in std::mem::take(&mut function.block.stmts) {
                if let Stmt::Local(local) = &mut statement {
                    let binding = match &local.pat {
                        syn::Pat::Ident(binding) => Some(binding.ident.to_string()),
                        _ => None,
                    };
                    if binding.as_deref() == Some("runner") {
                        let initializer = local
                            .init
                            .as_mut()
                            .context("The upstream runner has no constructor")?;
                        let Expr::Call(call) = initializer.expr.as_ref() else {
                            anyhow::bail!("The upstream runner constructor differs")
                        };
                        let Expr::Path(constructor) = call.func.as_ref() else {
                            anyhow::bail!("The upstream runner constructor differs")
                        };
                        let mut segments = constructor.path.segments.iter().rev();
                        ensure!(
                            segments
                                .next()
                                .is_some_and(|segment| segment.ident == "new")
                                && segments
                                    .next()
                                    .is_some_and(|segment| segment.ident == "TestRunner")
                                && call.args.len() == 1
                                && matches!(&call.args[0], Expr::Path(path) if path.path.is_ident("cfg")),
                            "The upstream runner constructor differs"
                        );
                        *initializer.expr = replacement.clone();
                        constructor_found = true;
                    }
                    if binding.as_deref() == Some("run_result") {
                        let initializer = local
                            .init
                            .as_mut()
                            .context("The upstream run has no result")?;
                        let Expr::MethodCall(call) = initializer.expr.as_mut() else {
                            anyhow::bail!("The upstream run interface differs")
                        };
                        ensure!(
                            call.method == "run"
                                && call.args.len() == 2
                                && matches!(call.receiver.as_ref(), Expr::Path(path) if path.path.is_ident("runner")),
                            "The upstream run interface differs"
                        );
                        let Some(Expr::Closure(closure)) = call.args.last_mut() else {
                            anyhow::bail!("The upstream run has no property closure")
                        };
                        ensure!(
                            closure.inputs.len() == 1,
                            "The upstream property binding differs"
                        );
                        let binding = closure.inputs[0].clone();
                        closure.inputs[0] = parse_quote!(__matrix_value);
                        let Expr::Block(body) = closure.body.as_mut() else {
                            anyhow::bail!("The upstream property closure has no block")
                        };
                        let prefix: syn::Block = parse_quote!({
                            let __matrix_input_debug = format!("{:?}", &__matrix_value);
                            let __matrix_sample = __matrix_attempt.get();
                            __matrix_attempt.set(__matrix_sample + 1);
                            __matrix_emit(#name, #mutant, __matrix_sample, "input", usize::MAX, &__matrix_input_debug);
                            let #binding = __matrix_value;
                        });
                        let mut body_statements = prefix.stmts;
                        for mut clause in std::mem::take(&mut body.block.stmts) {
                            if let Stmt::Expr(Expr::If(condition), _) = &mut clause
                                && is_failure(&condition.then_branch)
                            {
                                let index = clauses.len();
                                let expression = match condition.cond.as_ref() {
                                    Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Not(_)) => {
                                        unary.expr.to_token_stream().to_string()
                                    }
                                    _ => anyhow::bail!("The upstream postcondition guard differs"),
                                };
                                clauses.push(expression);
                                body_statements.push(parse_quote!(__matrix_emit(#name, #mutant, __matrix_sample, "reached", #index, &__matrix_input_debug);));
                                condition.then_branch.stmts.insert(0, parse_quote!(__matrix_emit(#name, #mutant, __matrix_sample, "failed", #index, &__matrix_input_debug);));
                            }
                            body_statements.push(clause);
                        }
                        body.block.stmts = body_statements;
                        statements.push(
                            parse_quote!(let __matrix_attempt = ::std::cell::Cell::new(0_u64);),
                        );
                        run_found = true;
                    }
                }
                let result = matches!(&statement, Stmt::Local(local) if matches!(&local.pat, syn::Pat::Ident(binding) if binding.ident == "run_result"));
                statements.push(statement);
                if result {
                    statements.push(parse_quote! {
                        if let Err(::verus_spec_check::proptest::test_runner::TestError::Fail(_, value)) = &run_result {
                            __matrix_emit(#name, #mutant, u64::MAX, "counterexample", usize::MAX, &format!("{:?}", value));
                        }
                    });
                    statements.push(parse_quote! {
                        if let Err(::verus_spec_check::proptest::test_runner::TestError::Abort(reason)) = &run_result {
                            __matrix_emit(#name, #mutant, u64::MAX, "aborted", usize::MAX, &reason.to_string());
                        }
                    });
                }
            }
            ensure!(
                constructor_found && run_found,
                "The upstream mutant runner interface differs"
            );
            function.block.stmts = statements;
            properties.insert((name, mutant), clauses);
        }
        let helper: syn::ItemFn = parse_quote! {
            fn __matrix_emit(function: &str, mutant: u32, attempt: u64, event: &str, property: usize, input: &str) {
                let encoded: String = input.as_bytes().iter().map(|byte| format!("{:02x}", byte)).collect();
                println!("MATRIX_EVIDENCE\t{}\t{}\t{}\t{}\t{}\t{}", function, mutant, attempt, event, property, encoded);
            }
        };
        items.push(Item::Fn(helper));
    }
    ensure!(
        !properties.is_empty(),
        "The expansion has no upstream mutant runners"
    );
    Ok(Expansion {
        source: file.to_token_stream().to_string(),
        properties,
    })
}

fn is_failure(block: &syn::Block) -> bool {
    struct Failure(bool);
    impl<'ast> syn::visit::Visit<'ast> for Failure {
        fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
            if let Expr::Path(path) = call.func.as_ref() {
                let mut segments = path.path.segments.iter().rev();
                if segments
                    .next()
                    .is_some_and(|segment| segment.ident == "fail")
                    && segments
                        .next()
                        .is_some_and(|segment| segment.ident == "TestCaseError")
                {
                    self.0 = true;
                }
            }
            syn::visit::visit_expr_call(self, call);
        }
    }
    let mut visitor = Failure(false);
    syn::visit::Visit::visit_block(&mut visitor, block);
    visitor.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNER: &str = r#"
        mod generated {
            fn __vcheck_mutant_run_0_probe() -> MutantOutcome {
                let cfg = Config { cases: 64, failure_persistence: None, ..Config::default() };
                let mut runner = TestRunner::new(cfg);
                let strategy = (any::<u8>(),);
                let run_result = runner.run(&strategy, |(x,)| {
                    if !{ x < 10 } { return Err(TestCaseError::reject("requires")); }
                    if !{ x == 1 } { return Err(TestCaseError::fail("ensures")); }
                    Ok(())
                });
                MutantOutcome::Killed
            }
        }
    "#;

    #[test]
    fn instrumentation_keeps_requires_separate_from_property_coverage() {
        let result = expand(RUNNER).unwrap();
        assert_eq!(result.properties[&("probe".into(), 0)], ["{ x == 1 }"]);
    }

    #[test]
    fn unknown_upstream_runner_interface_fails_closed() {
        let changed = RUNNER.replace("TestRunner::new(cfg)", "make_runner(cfg)");
        assert!(expand(&changed).is_err());
    }
}

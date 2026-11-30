/*! Ruler adapter for the wrapping-u64 training language.

The language has two inputs (`a`, `b`), the constants `0` and `1`, and the
wrapping 64-bit operations `add`, `mul`, and `xor`. The adapter reads training
terms from the frozen experiment manifest and never opens the held-out split.
Rules are validated with Z3 and emitted in the local canonical rule format.
*/

use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Instant;

use egg::{ENodeOrVar, Id, Language};
use ruler::enumo::{Ruleset, Workload};
use ruler::recipe_utils::run_workload;
use ruler::{
    EGraph, Interval, SynthAnalysis, SynthLanguage, Symbol, ValidationResult,
};
use serde_json::{json, Value};

type RulerId = ruler::Id;

/// Wrapping 64-bit word value.
#[derive(Copy, Clone, Hash, PartialOrd, Ord, PartialEq, Eq, Debug)]
pub struct U64(pub u64);

impl fmt::Display for U64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl FromStr for U64 {
    type Err = std::num::ParseIntError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse::<u64>().map(U64)
    }
}

egg::define_language! {
    pub enum U64Lang {
        "add" = Add([Id; 2]),
        "mul" = Mul([Id; 2]),
        "xor" = Xor([Id; 2]),
        Lit(U64),
        Var(egg::Symbol),
    }
}

fn map2(cvec_len: usize, left: &[Option<u64>], right: &[Option<u64>], op: impl Fn(u64, u64) -> u64) -> Vec<Option<u64>> {
    if cvec_len == 0 {
        return vec![];
    }
    left.iter()
        .zip(right.iter())
        .map(|pair| match pair {
            (Some(x), Some(y)) => Some(op(*x, *y)),
            _ => None,
        })
        .collect()
}

impl SynthLanguage for U64Lang {
    type Constant = u64;

    fn eval<'a, F>(&'a self, cvec_len: usize, mut get_cvec: F) -> Vec<Option<Self::Constant>>
    where
        F: FnMut(&'a RulerId) -> &'a Vec<Option<Self::Constant>>,
    {
        match self {
            U64Lang::Add([a, b]) => {
                let (x, y) = (get_cvec(a).clone(), get_cvec(b).clone());
                map2(cvec_len, &x, &y, u64::wrapping_add)
            }
            U64Lang::Mul([a, b]) => {
                let (x, y) = (get_cvec(a).clone(), get_cvec(b).clone());
                map2(cvec_len, &x, &y, u64::wrapping_mul)
            }
            U64Lang::Xor([a, b]) => {
                let (x, y) = (get_cvec(a).clone(), get_cvec(b).clone());
                map2(cvec_len, &x, &y, |p, q| p ^ q)
            }
            U64Lang::Lit(value) => vec![Some(value.0); cvec_len],
            U64Lang::Var(_) => vec![],
        }
    }

    fn mk_interval<'a, F>(&'a self, mut get_interval: F) -> Interval<Self::Constant>
    where
        F: FnMut(&'a RulerId) -> &'a Interval<Self::Constant>,
    {
        let _ = &mut get_interval;
        match self {
            U64Lang::Lit(value) => Interval::new(Some(value.0), Some(value.0)),
            _ => Interval::default(),
        }
    }

    fn initialize_vars(egraph: &mut EGraph<Self, SynthAnalysis>, vars: &[String]) {
        let mut consts: Vec<Option<u64>> = vec![];
        for i in 0..2u64 {
            consts.push(Some(u64::MIN.wrapping_add(i)));
            consts.push(Some(u64::MAX.wrapping_sub(i)));
            consts.push(Some(i));
            consts.push(Some(i.wrapping_neg()));
        }
        consts.sort();
        consts.dedup();

        let columns = ruler::self_product(&consts, vars.len());
        egraph.analysis.cvec_len = columns[0].len();
        for (index, name) in vars.iter().enumerate() {
            let id = egraph.add(U64Lang::Var(Symbol::from(name.clone())));
            egraph[id].data.cvec = columns[index].clone();
        }
    }

    fn to_var(&self) -> Option<Symbol> {
        if let U64Lang::Var(symbol) = self {
            Some(*symbol)
        } else {
            None
        }
    }

    fn mk_var(symbol: Symbol) -> Self {
        U64Lang::Var(symbol)
    }

    fn is_constant(&self) -> bool {
        matches!(self, U64Lang::Lit(_))
    }

    fn mk_constant(value: Self::Constant, _egraph: &mut EGraph<Self, SynthAnalysis>) -> Self {
        U64Lang::Lit(U64(value))
    }

    fn validate(lhs: &egg::Pattern<Self>, rhs: &egg::Pattern<Self>) -> ValidationResult {
        use z3::ast::Ast;
        use z3::{SatResult, Solver};

        fn to_z3<'a>(ctx: &'a z3::Context, expr: &[U64Lang]) -> z3::ast::BV<'a> {
            let mut stack: Vec<z3::ast::BV<'a>> = vec![];
            for node in expr {
                match node {
                    U64Lang::Var(symbol) => stack.push(z3::ast::BV::new_const(
                        ctx,
                        symbol.to_string(),
                        64,
                    )),
                    U64Lang::Lit(value) => {
                        stack.push(z3::ast::BV::from_u64(ctx, value.0, 64))
                    }
                    U64Lang::Add([a, b]) => {
                        let (x, y) = (stack[usize::from(*a)].clone(), stack[usize::from(*b)].clone());
                        stack.push(x.bvadd(&y));
                    }
                    U64Lang::Mul([a, b]) => {
                        let (x, y) = (stack[usize::from(*a)].clone(), stack[usize::from(*b)].clone());
                        stack.push(x.bvmul(&y));
                    }
                    U64Lang::Xor([a, b]) => {
                        let (x, y) = (stack[usize::from(*a)].clone(), stack[usize::from(*b)].clone());
                        stack.push(x.bvxor(&y));
                    }
                }
            }
            stack.pop().expect("well-formed expression")
        }

        let mut config = z3::Config::new();
        config.set_timeout_msec(1000);
        let context = z3::Context::new(&config);
        let solver = Solver::new(&context);
        let left = to_z3(&context, Self::instantiate(lhs).as_ref());
        let right = to_z3(&context, Self::instantiate(rhs).as_ref());
        solver.assert(&left._eq(&right).not());
        match solver.check() {
            SatResult::Sat => ValidationResult::Invalid,
            SatResult::Unsat => ValidationResult::Valid,
            SatResult::Unknown => ValidationResult::Unknown,
        }
    }
}

/// Tree-node count, including leaves. This matches the experiment cost rule.
fn cost(term: &Value) -> u64 {
    match term {
        Value::Array(items) => 1 + items.iter().map(cost).sum::<u64>(),
        _ => 1,
    }
}

fn term_to_sexp(term: &Value) -> String {
    match term {
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(term_to_sexp).collect();
            format!("({})", parts.join(" "))
        }
        Value::String(name) => name.clone(),
        Value::Number(number) => number.to_string(),
        other => panic!("term node outside grammar: {other}"),
    }
}

fn normalize_variable(text: String) -> String {
    if text.starts_with('?') {
        text
    } else {
        format!("?{text}")
    }
}

fn variable_name(symbol: &egg::Symbol) -> String {
    normalize_variable(symbol.to_string())
}

fn node_to_term(ast: &[ENodeOrVar<U64Lang>], id: Id) -> Value {
    match &ast[usize::from(id)] {
        ENodeOrVar::Var(variable) => json!(normalize_variable(variable.to_string())),
        ENodeOrVar::ENode(node) => {
            let children: Vec<Id> = node.children().to_vec();
            match node {
                U64Lang::Var(symbol) => json!(variable_name(symbol)),
                U64Lang::Lit(value) => json!(value.0),
                U64Lang::Add(_) => json!(["add", node_to_term(ast, children[0]), node_to_term(ast, children[1])]),
                U64Lang::Mul(_) => json!(["mul", node_to_term(ast, children[0]), node_to_term(ast, children[1])]),
                U64Lang::Xor(_) => json!(["xor", node_to_term(ast, children[0]), node_to_term(ast, children[1])]),
            }
        }
    }
}

fn pattern_to_term(pattern: &egg::Pattern<U64Lang>) -> Value {
    let ast = pattern.ast.as_ref();
    node_to_term(ast, Id::from(ast.len() - 1))
}

/// Rename variables in first-occurrence order, starting at `?a`.
fn canonical_pair(lhs: &Value, rhs: &Value) -> (Value, Value) {
    fn walk(term: &Value, names: &mut std::collections::HashMap<String, String>) -> Value {
        match term {
            Value::String(name) if name.starts_with('?') => {
                let next = names.len();
                let canonical = names
                    .entry(name.clone())
                    .or_insert_with(|| {
                        let letter = char::from(b'a' + (next as u8 % 26));
                        match next / 26 {
                            0 => format!("?{letter}"),
                            round => format!("?{letter}{round}"),
                        }
                    })
                    .clone();
                json!(canonical)
            }
            Value::Array(items) => {
                json!(items.iter().map(|item| walk(item, names)).collect::<Vec<_>>())
            }
            other => other.clone(),
        }
    }

    let mut names = std::collections::HashMap::new();
    let canonical_lhs = walk(lhs, &mut names);
    let canonical_rhs = walk(rhs, &mut names);
    (canonical_lhs, canonical_rhs)
}

fn z3_version() -> String {
    unsafe {
        let version = z3_sys::Z3_get_full_version();
        std::ffi::CStr::from_ptr(version)
            .to_string_lossy()
            .into_owned()
    }
}

fn main() {
    let manifest_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("experiment.json"));
    let out_path = std::env::args().nth(2).map(PathBuf::from);

    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
            .expect("parse manifest");
    let training = manifest["training"]
        .as_object()
        .expect("manifest.training object");
    let mut terms: Vec<String> = vec![];
    for (_, term) in training {
        terms.push(term_to_sexp(term));
    }

    let start = Instant::now();
    let workload = Workload::new(terms.iter().map(String::as_str));
    let ruleset: Ruleset<U64Lang> = run_workload(
        workload,
        Ruleset::default(),
        ruler::Limits::synthesis(),
        ruler::Limits::minimize(),
        true,
    );
    let elapsed = start.elapsed().as_secs_f64();

    let mut rules: Vec<Value> = vec![];
    for (_, rule) in &ruleset {
        let (lhs, rhs) = canonical_pair(&pattern_to_term(&rule.lhs), &pattern_to_term(&rule.rhs));
        let verdict = match U64Lang::validate(&rule.lhs, &rule.rhs) {
            ValidationResult::Valid => "valid",
            ValidationResult::Invalid => "invalid",
            ValidationResult::Unknown => "unknown",
        };
        rules.push(json!({
            "lhs": lhs,
            "rhs": rhs,
            "lhs_cost": cost(&lhs),
            "rhs_cost": cost(&rhs),
            "z3": verdict,
            "ruler_name": rule.name.to_string(),
        }));
    }

    let report = json!({
        "schema": 1,
        "engine": "ruler",
        "ruler_revision": "7ed456de94df26fdddc0c15417a987d101dc57b5",
        "grammar": {"bits": 64, "ops": ["add", "mul", "xor"], "inputs": ["a", "b"], "constants": [0, 1]},
        "z3": {"crate": "0.12.1", "feature": "system-link", "version": z3_version()},
        "training_only": true,
        "holdout_used": false,
        "workload": {
            "source": "experiment.json training",
            "cases": training.keys().cloned().collect::<Vec<String>>(),
            "terms": terms,
            "count": terms.len(),
        },
        "limits": {"iter": 2, "node": 300000, "match": 200000, "smt_ms": 1000},
        "fast_match": true,
        "seconds": elapsed,
        "rules": rules,
    });

    let text = serde_json::to_string_pretty(&report).expect("serialize report");
    println!("{text}");
    if let Some(path) = out_path {
        fs::write(path, text + "\n").expect("write report");
    }
}

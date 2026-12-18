#![feature(rustc_private)]
//! Extract borrow, move, and drop facts for the local bodies.

extern crate rustc_borrowck;
extern crate rustc_data_structures;
extern crate rustc_errors;
extern crate rustc_driver;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_mir_dataflow;
extern crate rustc_session;
extern crate rustc_span;

use std::sync::{Mutex, OnceLock};

use rustc_borrowck::consumers::{ConsumerOptions, get_bodies_with_borrowck_facts};
use rustc_mir_dataflow::move_paths::MoveData;
use rustc_driver::{Callbacks, Compilation};
use rustc_interface::interface::Compiler;
use rustc_middle::mir::{Operand, StatementKind, TerminatorKind};
use rustc_middle::util::Providers;
use rustc_middle::ty::TyCtxt;
use rustc_session::Session;

#[derive(Clone)]
struct Item {
    name: String,
    borrows: Vec<String>,
    drops: usize,
    writes: Vec<String>,
    calls: Vec<String>,
    exit: String,
}

static ITEMS: Mutex<Vec<Item>> = Mutex::new(Vec::new());

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn serde_like(values: &[String]) -> String {
    let inner = values
        .iter()
        .map(|value| format!("\"{}\"", escape(value)))
        .collect::<Vec<_>>()
        .join(",");
    format!("[{inner}]")
}

fn record(tcx: TyCtxt<'_>, def_id: rustc_span::def_id::LocalDefId) {
    let facts = get_bodies_with_borrowck_facts(
        tcx,
        def_id,
        ConsumerOptions::RegionInferenceContext,
    );
    let Some(body) = facts.get(&def_id) else { return };
    let name = tcx.def_path_str(def_id);
    let mut borrows: Vec<String> = body
        .borrow_set
        .iter()
        .map(|borrow| {
            format!(
                "{} {}",
                match borrow.kind() {
                    rustc_middle::mir::BorrowKind::Shared => "shared",
                    rustc_middle::mir::BorrowKind::Mut { .. } => "mut",
                    rustc_middle::mir::BorrowKind::Fake(_) => "fake",
                },
                escape(&format!("{:?}", borrow.borrowed_place())),
            )
        })
        .collect();
    borrows.sort();
    let drops = body
        .body
        .basic_blocks
        .iter()
        .filter(|block| matches!(block.terminator().kind, TerminatorKind::Drop { .. }))
        .count();
    let move_data = MoveData::gather_moves(&body.body, tcx, |_| true);
    let mut moved: Vec<String> = move_data
        .move_outs
        .iter()
        .map(|move_out| {
            format!(
                "{:?}@{:?}",
                move_data.move_paths[move_out.path].place, move_out.source
            )
        })
        .collect();
    moved.sort();
    let exit = moved.join(" ");
    let mut writes: Vec<String> = Vec::new();
    let mut calls: Vec<String> = Vec::new();
    for block in body.body.basic_blocks.iter() {
        for statement in &block.statements {
            if let StatementKind::Assign(assign) = &statement.kind {
                let (place, _) = &**assign;
                writes.push(format!("{:?}", place));
            }
        }
        if let TerminatorKind::Call { func, .. } = &block.terminator().kind
            && let Operand::Constant(constant) = func
            && let rustc_middle::ty::TyKind::FnDef(def, _) = constant.const_.ty().kind()
        {
            calls.push(escape(&tcx.def_path_str(*def)));
        }
    }
    writes.sort();
    writes.dedup();
    calls.sort();
    calls.dedup();
    ITEMS.lock().unwrap().push(Item {
        name,
        borrows,
        drops,
        writes,
        calls,
        exit,
    });
}

type MirBorrowckFn = for<'tcx> fn(
    TyCtxt<'tcx>,
    rustc_span::def_id::LocalDefId,
) -> Result<
    &'tcx rustc_data_structures::fx::FxIndexMap<
        rustc_span::def_id::LocalDefId,
        rustc_middle::ty::DefinitionSiteHiddenType<'tcx>,
    >,
    rustc_errors::ErrorGuaranteed,
>;

static ORIGINAL: OnceLock<MirBorrowckFn> = OnceLock::new();

fn wrapped_mir_borrowck(
    tcx: TyCtxt<'_>,
    def_id: rustc_span::def_id::LocalDefId,
) -> Result<
    &rustc_data_structures::fx::FxIndexMap<
        rustc_span::def_id::LocalDefId,
        rustc_middle::ty::DefinitionSiteHiddenType<'_>,
    >,
    rustc_errors::ErrorGuaranteed,
> {
    let result = (ORIGINAL.get().unwrap())(tcx, def_id);
    record(tcx, def_id);
    result
}

fn override_queries(_session: &Session, providers: &mut Providers) {
    let _ = ORIGINAL.set(providers.queries.mir_borrowck);
    providers.queries.mir_borrowck = wrapped_mir_borrowck;
}

struct Extract;

impl Callbacks for Extract {
    fn config(&mut self, config: &mut rustc_interface::Config) {
        config.override_queries = Some(override_queries);
    }

    fn after_analysis<'tcx>(&mut self, _compiler: &Compiler, _tcx: TyCtxt<'tcx>) -> Compilation {
        let mut items = ITEMS.lock().unwrap().clone();
        items.sort_by(|a, b| a.name.cmp(&b.name));
        let mut writes: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        let mut calls: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        for item in &items {
            writes.insert(item.name.clone(), item.writes.clone());
            calls.insert(item.name.clone(), item.calls.clone());
        }
        let mut summaries = std::collections::BTreeMap::new();
        for name in writes.keys() {
            let mut seen = std::collections::BTreeSet::new();
            let mut effect = writes[name].clone();
            let mut pending = calls[name].clone();
            while let Some(callee) = pending.pop() {
                if !seen.insert(callee.clone()) {
                    continue;
                }
                if let Some(callee_writes) = writes.get(&callee) {
                    effect.extend(callee_writes.iter().cloned());
                }
                if let Some(callee_calls) = calls.get(&callee) {
                    pending.extend(callee_calls.iter().cloned());
                }
            }
            effect.sort();
            effect.dedup();
            summaries.insert(name.clone(), effect);
        }
        let rendered = items
            .iter()
            .map(|item| {
                let effect = summaries.get(&item.name).cloned().unwrap_or_default();
                format!(
                    "{{\"name\":\"{}\",\"borrows\":{},\"drops\":{},\"writes\":{},\"calls\":{},\"may_writes\":{},\"exit\":\"{}\"}}",
                    escape(&item.name),
                    serde_like(&item.borrows),
                    item.drops,
                    serde_like(&item.writes),
                    serde_like(&item.calls),
                    serde_like(&effect),
                    escape(&item.exit),
                )
            })
            .collect::<Vec<_>>();
        println!("{{\"schema\":1,\"items\":[{}]}}", rendered.join(","));
        Compilation::Stop
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut callbacks = Extract;
    rustc_driver::compiler_entrypoint(&args, &mut callbacks);
}

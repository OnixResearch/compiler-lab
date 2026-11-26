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

static ITEMS: Mutex<Vec<String>> = Mutex::new(Vec::new());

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
    ITEMS.lock().unwrap().push(format!(
        "{{\"name\":\"{}\",\"borrows\":{},\"drops\":{},\"writes\":{},\"calls\":{},\"exit\":\"{}\"}}",
        escape(&name),
        serde_like(&borrows),
        drops,
        serde_like(&writes),
        serde_like(&calls),
        escape(&exit),
    ));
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
        items.sort();
        println!("{{\"schema\":1,\"items\":[{}]}}", items.join(","));
        Compilation::Stop
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut callbacks = Extract;
    rustc_driver::compiler_entrypoint(&args, &mut callbacks);
}

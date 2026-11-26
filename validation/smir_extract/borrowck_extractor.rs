#![feature(rustc_private)]
//! Extract borrow, move, and drop facts for the local bodies.

extern crate rustc_borrowck;
extern crate rustc_driver;
extern crate rustc_interface;
extern crate rustc_middle;

use rustc_borrowck::consumers::{ConsumerOptions, get_bodies_with_borrowck_facts};
use rustc_driver::{Callbacks, Compilation};
use rustc_interface::interface::Compiler;
use rustc_middle::mir::TerminatorKind;
use rustc_middle::ty::TyCtxt;

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

struct Extract;

impl Callbacks for Extract {
    fn after_analysis<'tcx>(&mut self, _compiler: &Compiler, tcx: TyCtxt<'tcx>) -> Compilation {
        let mut items: Vec<String> = Vec::new();
        for def_id in tcx.hir_body_owners() {
            let name = tcx.def_path_str(def_id);
            let facts = get_bodies_with_borrowck_facts(
                tcx,
                def_id,
                ConsumerOptions::RegionInferenceContext,
            );
            let Some(body) = facts.get(&def_id) else { continue };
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
                .filter(|block| {
                    matches!(block.terminator().kind, TerminatorKind::Drop { .. })
                })
                .count();
            items.push(format!(
                "{{\"name\":\"{}\",\"borrows\":{},\"drops\":{}}}",
                escape(&name),
                serde_like(&borrows),
                drops,
            ));
        }
        items.sort();
        println!("{{\"schema\":1,\"items\":[{}]}}", items.join(","));
        Compilation::Stop
    }
}

fn serde_like(values: &[String]) -> String {
    let inner = values
        .iter()
        .map(|value| format!("\"{}\"", escape(value)))
        .collect::<Vec<_>>()
        .join(",");
    format!("[{inner}]")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut callbacks = Extract;
    rustc_driver::compiler_entrypoint(&args, &mut callbacks);
}

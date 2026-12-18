#![feature(rustc_private)]
//! Extract a small, portable record of the local MIR facts.
//!
//! Numeric compiler ids never leave this process. Item names, block counts,
//! statement counts, terminator kinds, call target names, and spans are kept.

extern crate rustc_driver;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_public;

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use rustc_public::mir::mono::Instance;
use rustc_public::ty::{GenericArgKind, GenericArgs, RigidTy, Ty, TyKind, UintTy};

fn escape(text: &str) -> String {
    text.chars().flat_map(|c| match c {
        '"' => "\\\"".chars().collect::<Vec<_>>(),
        '\\' => "\\\\".chars().collect(),
        c => vec![c],
    }).collect()
}

fn name_of(debug: &str) -> Option<String> {
    let marker = "name: \"";
    let start = debug.rfind(marker)? + marker.len();
    let end = debug[start..].find('"')? + start;
    Some(debug[start..end].to_owned())
}

fn kind_name(debug: &str) -> String {
    debug.split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("").to_owned()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let json = std::sync::Mutex::new(String::new());
    let result = rustc_public::run!(&args, || -> ControlFlow<()> {
        let krate = rustc_public::local_crate();
        let mut items = Vec::new();
        for item in rustc_public::all_local_items() {
            let name = name_of(&format!("{:?}", item)).unwrap_or_default();
            let mut record = BTreeMap::new();
            record.insert("name", name);
            match item.body() {
                Some(body) => {
                    record.insert("blocks", body.blocks.len().to_string());
                    record.insert("locals", body.locals().len().to_string());
                    let mut statements = 0usize;
                    let mut kinds = Vec::new();
                    let mut calls: Vec<String> = Vec::new();
                    let mut spans: Vec<String> = Vec::new();
                    for block in body.blocks.iter() {
                        statements += block.statements.len();
                        let debug = format!("{:?}", block.terminator.kind);
                        let kind = kind_name(&debug);
                        if kind == "Call"
                            && let Some(target) = name_of(&debug) {
                                if !calls.contains(&target) {
                                    calls.push(target);
                                }
                            }
                        kinds.push(kind);
                        let span = format!("{:?}", block.terminator.source_info.span);
                        if let Some(index) = span.find("repr: \"") {
                            let start = index + 7;
                            if let Some(end) = span[start..].find('"') {
                                spans.push(span[start..start + end].to_owned());
                            }
                        }
                    }
                    record.insert("statements", statements.to_string());
                    record.insert("terminators", kinds.join(","));
                    record.insert("calls", calls.join(","));
                    record.insert("spans", spans.join(";"));
                }
                None => {
                    record.insert("body", "none".to_owned());
                }
            }
            items.push(record);
        }
        let mut crates: Vec<String> = Vec::new();
        for krate in rustc_public::external_crates() {
            if !crates.contains(&krate.name) {
                crates.push(krate.name.clone());
            }
        }
        crates.sort();
        let options: Vec<String> = args.iter().skip(2)
            .filter(|arg| arg.starts_with('-') || arg.contains('='))
            .cloned().collect();
        let mut text = String::from("{\"schema\":1,\"mir_phase\":\"optimized\",\"options\":\"");
        text.push_str(&escape(&options.join(" ")));
        text.push_str("\",\"crates\":\"");
        text.push_str(&escape(&crates.join(",")));
        text.push_str("\",\"crate\":\"");
        text.push_str(&escape(&krate.name));
        text.push_str("\",\"items\":[");
        let mut first = true;
        for item in &items {
            if !first {
                text.push(',');
            }
            first = false;
            text.push('{');
            let mut first_field = true;
            for (key, value) in item {
                if !first_field {
                    text.push(',');
                }
                first_field = false;
                text.push_str(&format!("\"{}\":\"{}\"", key, escape(value)));
            }
            text.push('}');
        }
        text.push(']');
        text.push_str(",\"instances\":[");
        let mut first_instance = true;
        for item in rustc_public::all_local_items() {
            let ty = item.ty();
            let TyKind::RigidTy(RigidTy::FnDef(def, _)) = ty.kind() else { continue };
            let args = GenericArgs(vec![GenericArgKind::Type(
                Ty::from_rigid_kind(RigidTy::Uint(UintTy::U32)))]);
            let Ok(instance) = Instance::resolve(def, &args) else { continue };
            if !instance.has_body() {
                continue;
            }
            if !first_instance {
                text.push(',');
            }
            first_instance = false;
            let body = instance.body();
            let name = name_of(&format!("{:?}", item)).unwrap_or_default();
            let blocks = body.as_ref().map(|body| body.blocks.len()).unwrap_or(0);
            let locals = body.as_ref().map(|body| body.locals().len()).unwrap_or(0);
            text.push_str(&format!(
                "{{\"definition\":\"{}\",\"blocks\":\"{}\",\"locals\":\"{}\"}}",
                escape(&name), blocks, locals));
        }
        text.push(']');
        text.push('}');
        *json.lock().unwrap() = text;
        ControlFlow::Continue(())
    });
    match result {
        Ok(_) => {
            println!("{}", json.lock().unwrap());
            std::process::exit(0);
        }
        Err(_) => std::process::exit(1),
    }
}

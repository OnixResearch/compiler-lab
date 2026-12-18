#![allow(method_call_on_diverging_infer_var)]
#![allow(unreachable_code)]

trait Probe {
    fn probe(&self) -> &'static str;
}

impl Probe for () {
    fn probe(&self) -> &'static str {
        "unit"
    }
}

fn main() {
    println!("annotation:ok");
    if false {
        let value: () = panic!();
        let label = value.probe();
        std::hint::black_box(label);
    }
}

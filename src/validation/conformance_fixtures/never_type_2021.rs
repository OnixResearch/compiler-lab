use std::convert::Infallible;

fn checked(value: u64) -> Result<u64, !> {
    Ok(value)
}

fn diverge() -> ! {
    panic!("unreachable")
}

fn main() {
    let outcome: Result<u64, Infallible> = checked(7);
    let value = match outcome {
        Ok(value) => value,
        Err(never) => match never {},
    };
    let label = if value == 7 { "seven" } else { diverge() };
    println!("never-type-2021:{value}:{label}");
}

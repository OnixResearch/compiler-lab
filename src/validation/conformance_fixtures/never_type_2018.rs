fn main() {
    let value: Result<u64, !> = Ok(11);
    let number = match value {
        Ok(number) => number,
        Err(never) => match never {},
    };
    println!("never-type-2018:{number}");
}

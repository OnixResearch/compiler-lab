fn main() {
    let value: Result<u64, !> = Ok(13);
    let number = match value {
        Ok(number) => number,
        Err(never) => match never {},
    };
    println!("never-type-2024:{number}");
}

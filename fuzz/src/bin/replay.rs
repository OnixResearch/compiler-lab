use compiler_lab_fuzz::{MAX_BYTES, Outcome, check};
use std::{env, fs::File, io::Read, process::ExitCode};

fn replay() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let first = args.next().ok_or("usage: replay [--wrong-result-control] FILE")?;
    let control = first == "--wrong-result-control";
    let path = if control { args.next().ok_or("missing input file")? } else { first };
    if args.next().is_some() {
        return Err("expected one input file".into());
    }
    let mut bytes = Vec::new();
    File::open(&path)?.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    match check(&bytes, control) {
        Ok(Outcome::Match) => {
            println!("match");
            Ok(ExitCode::SUCCESS)
        }
        Ok(Outcome::Rejected) => Err("input rejected".into()),
        Err(mismatch) => {
            eprintln!("{}: {mismatch}", path.to_string_lossy());
            Ok(ExitCode::from(1))
        }
    }
}

fn main() -> ExitCode {
    replay().unwrap_or_else(|error| {
        eprintln!("{error}");
        ExitCode::from(2)
    })
}

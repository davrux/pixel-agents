//! `pixel-webhost --socket <name> --kind cabinet|iframe`.

use std::process::ExitCode;

fn main() -> ExitCode {
    match pa_webhost::Args::parse(std::env::args().skip(1)) {
        Ok(args) => pa_webhost::host::run(args),
        Err(e) => {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "pixel-webhost: {e}");
            ExitCode::from(2)
        }
    }
}

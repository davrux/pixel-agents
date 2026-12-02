//! `pixel-agents-native`: see the `pa_app` library for what is in it.

use std::process::ExitCode;

fn main() -> ExitCode {
    let mode = match pa_app::parse_args(std::env::args().skip(1)) {
        Ok(m) => m,
        Err(e) => {
            #[expect(clippy::print_stderr, reason = "command-line usage error")]
            {
                eprintln!("pixel-agents-native: {e}");
            }
            return ExitCode::from(pa_app::exit::USAGE);
        }
    };
    ExitCode::from(pa_app::run(mode))
}

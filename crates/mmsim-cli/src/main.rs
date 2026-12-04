//! Entrypoint for the headless pure-Rust `mmsim` CLI binary.

use std::io::{self, Read, Write};
use std::process;

fn stdin_needed(args: &[String]) -> bool {
    args.windows(2).any(|w| w[0] == "--params-json" && w[1] == "-")
        || args.iter().any(|a| a == "--params-json=-")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut stdin_text = String::new();
    if stdin_needed(&args)
        && let Err(e) = io::stdin().read_to_string(&mut stdin_text)
    {
        let json_mode = args.iter().any(|a| a == "--json");
        let err = mmsim_cli::error::CliError::io(format!("failed to read stdin: {e}"));
        if json_mode {
            let _ = writeln!(io::stdout(), "{}", err.to_json_value().to_compact_string());
        } else {
            let _ = writeln!(io::stderr(), "error [{}]: {}", err.code, err.message);
        }
        process::exit(err.exit_code);
    }

    let outcome = mmsim_cli::run_cli(&args, &stdin_text);
    if !outcome.stderr.is_empty() {
        let _ = io::stderr().write_all(outcome.stderr.as_bytes());
    }
    if !outcome.stdout.is_empty() {
        let _ = io::stdout().write_all(outcome.stdout.as_bytes());
    }
    process::exit(outcome.exit_code);
}

//! `eo-core-host`: EO's Rust core without windows, for the scenario harness's `mixed:<owns>`
//! configuration (rust/CORE.md §3.1). It speaks the link to a backend the harness runs, and the
//! harness's own lines beside it, on stdin and stdout (LINK.md, "The core host"); what it does
//! is `eo_core::core::host`. With the shell, it is the composition root: it names the packs
//! (`eo_shell::installed_packs`).

use std::process::ExitCode;
use std::sync::Arc;

use eo_core::core::host;

fn main() -> ExitCode {
    // Every tree the core started (the provider host and its CLIs, module hosts) goes with it,
    // however `main` ends (rust/eo-process).
    let _backstop = eo_process::ExitBackstop::new();
    let _packs = eo_shell::installed_packs();
    let options = match host::parse_args(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("eo-core-host: {error}\n{}", host::USAGE);
            return ExitCode::from(2);
        }
    };
    let input = Box::new(std::io::BufReader::new(std::io::stdin()));
    match host::run(options, input, Arc::new(host::StdoutLines::default())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("eo-core-host: {error}");
            ExitCode::FAILURE
        }
    }
}

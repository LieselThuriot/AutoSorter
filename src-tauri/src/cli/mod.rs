pub mod args;
pub mod run;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::sync::Arc;

use clap::error::ErrorKind;
use clap::Parser;

pub use args::{Cli, Command, MediaType, SortArgs};
pub use run::{run_sort, StderrEvents};

use crate::app::events::EventSink;
use crate::bootstrap::build_default_deps;
use crate::mal::UrlOpener;

pub const EXIT_OK: i32 = 0;
pub const EXIT_PARTIAL: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_NOTHING_APPLIED: i32 = 3;
pub const EXIT_LIST_UPDATES: i32 = 4;

/// True if the first argument selects CLI mode rather than the GUI.
pub fn is_cli_invocation(first_arg: Option<&OsString>) -> bool {
    first_arg
        .and_then(|a| a.to_str())
        .is_some_and(|a| matches!(a, "sort" | "--help" | "-h" | "--version" | "-V"))
}

/// Parses arguments (including the program name); `Err` holds the exit code after printing.
pub fn parse_args<I, T>(args: I) -> Result<SortArgs, i32>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    match Cli::try_parse_from(args) {
        Ok(cli) => {
            let Command::Sort(a) = cli.command;
            Ok(a)
        }
        Err(e) => {
            let _ = e.print();
            Err(match e.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => EXIT_OK,
                _ => EXIT_USAGE,
            })
        }
    }
}

fn init_tracing(default_filter: &str) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default_filter));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

/// CLI entry point with production dependencies; returns the process exit code.
pub fn main_entry() -> i32 {
    let args = match parse_args(std::env::args_os()) {
        Ok(a) => a,
        Err(code) => return code,
    };
    init_tracing(args.log_filter());

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: failed to start async runtime: {e}");
            return EXIT_USAGE;
        }
    };
    runtime.block_on(async move {
        let events: Arc<dyn EventSink> = Arc::new(StderrEvents);
        let opener = |_: &str| -> Result<(), String> {
            Err("browser login is not available in CLI mode".into())
        };
        let opener: Arc<dyn UrlOpener> = Arc::new(opener);
        let (deps, warnings) = build_default_deps(events, opener);
        for w in warnings {
            eprintln!("warning: {w}");
        }
        let mut out = std::io::stdout();
        let mut err = std::io::stderr();
        run_sort(args, deps, &mut out, &mut err).await
    })
}

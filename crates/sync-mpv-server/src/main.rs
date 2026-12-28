//! The `sync-mpv-server` command.

use std::process::ExitCode;

use sync_mpv_server::config::{self, Request};
use tracing_subscriber::EnvFilter;

fn main() -> ExitCode {
    let request = match config::parse(std::env::args().skip(1)) {
        Ok(request) => request,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let config = match request {
        Request::Help => {
            print!("{}", config::HELP);
            return ExitCode::SUCCESS;
        }
        Request::Version => {
            println!("sync-mpv-server {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Request::Run(config) => config,
    };

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(sync_mpv_server::serve(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("The server stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

//! Settings from the command line and the environment.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::{env, fs};

/// The settings of the server.
#[derive(Clone, Debug)]
pub struct Config {
    /// The address to listen on.
    pub listen: SocketAddr,
    /// The password that clients must send, if any.
    pub password: Option<String>,
    /// The most rooms at the same time.
    pub max_rooms: usize,
    /// How long a room stays after its last member left, in seconds.
    pub keep_empty_rooms: u64,
    /// Whether to take the client address from `X-Forwarded-For`, and the host
    /// for invite links from `X-Forwarded-Host`.
    ///
    /// Turn this on only behind a reverse proxy that sets the header, because
    /// clients can send any value in it.
    pub trust_proxy: bool,
    /// A page to download the app from, shown on the invite page.
    pub download_url: Option<String>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            listen: SocketAddr::from(([0, 0, 0, 0], 8999)),
            password: None,
            max_rooms: 1000,
            keep_empty_rooms: 600,
            trust_proxy: false,
            download_url: None,
        }
    }
}

/// What the command line asked for.
#[derive(Debug)]
pub enum Request {
    /// Runs the server.
    Run(Config),
    /// Prints the help and exits.
    Help,
    /// Prints the version and exits.
    Version,
}

/// The help text for `--help`.
pub const HELP: &str = "\
sync-mpv-server keeps the rooms of sync-mpv.

Usage: sync-mpv-server [options]

Options:
  --listen <address>         Address and port to listen on [default: 0.0.0.0:8999]
  --password-file <path>     Read a password that clients must send from a file
  --max-rooms <count>        Most rooms at the same time [default: 1000]
  --keep-empty-rooms <secs>  How long an empty room stays [default: 600]
  --trust-proxy              Read client addresses from X-Forwarded-For
  --download-url <url>       Link to the app on the invite page
  -h, --help                 Print this help
  -V, --version              Print the version

Each option can also be set with an environment variable, such as
SYNC_MPV_LISTEN, SYNC_MPV_PASSWORD_FILE or SYNC_MPV_TRUST_PROXY=1.
SYNC_MPV_PASSWORD sets the password directly. Options on the command line win.
Set RUST_LOG to change how much is logged, for example RUST_LOG=debug.
";

/// Reads the settings from the environment, then from the arguments.
///
/// # Errors
///
/// Returns a message for the user if a value is not valid or a file cannot be read.
pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Request, String> {
    let mut config = Config::default();
    let mut password_file: Option<PathBuf> = None;

    if let Ok(value) = env::var("SYNC_MPV_LISTEN") {
        config.listen = parse_value("SYNC_MPV_LISTEN", &value)?;
    }
    if let Ok(value) = env::var("SYNC_MPV_PASSWORD")
        && !value.is_empty()
    {
        config.password = Some(value);
    }
    if let Ok(value) = env::var("SYNC_MPV_PASSWORD_FILE") {
        password_file = Some(PathBuf::from(value));
    }
    if let Ok(value) = env::var("SYNC_MPV_MAX_ROOMS") {
        config.max_rooms = parse_value("SYNC_MPV_MAX_ROOMS", &value)?;
    }
    if let Ok(value) = env::var("SYNC_MPV_KEEP_EMPTY_ROOMS") {
        config.keep_empty_rooms = parse_value("SYNC_MPV_KEEP_EMPTY_ROOMS", &value)?;
    }
    if let Ok(value) = env::var("SYNC_MPV_DOWNLOAD_URL")
        && !value.is_empty()
    {
        config.download_url = Some(value);
    }
    if let Ok(value) = env::var("SYNC_MPV_TRUST_PROXY") {
        config.trust_proxy = matches!(value.as_str(), "1" | "true" | "yes");
    }

    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        let mut value_for = |name: &str| {
            arguments
                .next()
                .ok_or_else(|| format!("{name} needs a value. Run with --help to see the options."))
        };
        match argument.as_str() {
            "-h" | "--help" => return Ok(Request::Help),
            "-V" | "--version" => return Ok(Request::Version),
            "--listen" => config.listen = parse_value("--listen", &value_for("--listen")?)?,
            "--password-file" => password_file = Some(PathBuf::from(value_for("--password-file")?)),
            "--max-rooms" => {
                config.max_rooms = parse_value("--max-rooms", &value_for("--max-rooms")?)?
            }
            "--keep-empty-rooms" => {
                config.keep_empty_rooms =
                    parse_value("--keep-empty-rooms", &value_for("--keep-empty-rooms")?)?;
            }
            "--trust-proxy" => config.trust_proxy = true,
            "--download-url" => config.download_url = Some(value_for("--download-url")?),
            other => {
                return Err(format!(
                    "Unknown option {other}. Run with --help to see the options."
                ));
            }
        }
    }

    if let Some(path) = password_file {
        let text = fs::read_to_string(&path).map_err(|error| {
            format!(
                "Could not read the password file {}: {error}",
                path.display()
            )
        })?;
        let password = text.trim_end_matches(['\n', '\r']);
        if password.is_empty() {
            return Err(format!("The password file {} is empty.", path.display()));
        }
        config.password = Some(password.to_owned());
    }
    Ok(Request::Run(config))
}

fn parse_value<T: std::str::FromStr>(name: &str, value: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("{value:?} is not a valid value for {name}."))
}

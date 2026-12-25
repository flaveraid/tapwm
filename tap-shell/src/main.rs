use std::{error::Error, path::PathBuf, process::ExitCode};

use tap_shell::{config, Sources};
use wayland_client::Connection;

const HELP: &str = "\
tap-shell, a gesture bar for tapwm

Usage: tap-shell [OPTIONS]

  -c, --config <FILE>  Settings file [default: ~/.config/tap-shell/config.toml]
      --print-config   Print the default settings file
  -h, --help           Show this help
  -V, --version        Show the version
";

/// The settings file to use. Returns `None` if help or the like was printed.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Option<PathBuf>>, String> {
    let mut path = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" | "--config" => {
                let value = args.next().ok_or(format!("{arg} needs a value"))?;
                // It is watched through its directory, so that has to be clear.
                path = Some(std::path::absolute(value).map_err(|err| err.to_string())?);
            }
            "--print-config" => {
                print!("{}", config::DEFAULT);
                return Ok(None);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("tap-shell {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(Some(path))
}

fn run(path: Option<PathBuf>) -> Result<(), Box<dyn Error>> {
    let path = path.or_else(config::default_path);
    let connection = Connection::connect_to_env()?;
    tap_shell::run(&connection, path.as_deref(), Sources::default())
}

fn main() -> ExitCode {
    let path = match parse_args(std::env::args().skip(1)) {
        Ok(Some(path)) => path,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tap-shell: {err}\nTry 'tap-shell --help'.");
            return ExitCode::from(2);
        }
    };
    match run(path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tap-shell: {err}");
            ExitCode::FAILURE
        }
    }
}

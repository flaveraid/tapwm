use std::{
    error::Error,
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use rustix::{
    fs::{flock, FlockOperation},
    process::{kill_process, Pid, Signal},
};
use tapboard::config::{self, Config, Watch};
use wayland_client::Connection;

const HELP: &str = "\
tapboard, an on-screen keyboard for Wayland

Usage: tapboard [OPTIONS]

      --toggle         Hide the keyboard if it is showing, or show it
      --hide           Hide the keyboard if it is showing
      --height <N>     Height in logical pixels [default: 300]
  -c, --config <FILE>  Settings file [default: ~/.config/tapboard/config.toml]
      --print-config   Print the default settings file
  -h, --help           Show this help
  -V, --version        Show the version
";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Show,
    Toggle,
    Hide,
}

#[derive(Debug, PartialEq)]
struct Args {
    mode: Mode,
    height: Option<u32>,
    config: Option<PathBuf>,
}

/// Returns `None` if help or the like was printed.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut parsed = Args {
        mode: Mode::Show,
        height: None,
        config: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--toggle" => parsed.mode = Mode::Toggle,
            "--hide" => parsed.mode = Mode::Hide,
            "--height" => {
                let height = value()?;
                parsed.height = match height.parse() {
                    Ok(height @ 100..=2000) => Some(height),
                    _ => return Err(format!("height must be from 100 to 2000, not {height}")),
                };
            }
            "-c" | "--config" => parsed.config = Some(value()?.into()),
            "--print-config" => {
                print!("{}", config::DEFAULT);
                return Ok(None);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("tapboard {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(Some(parsed))
}

/// Where the running keyboard for a display leaves its process id.
fn lock_path(runtime_dir: &Path, display: &OsStr) -> PathBuf {
    // The display can be a full path.
    let display = display.to_string_lossy().replace('/', "_");
    runtime_dir.join(format!("tapboard-{display}.lock"))
}

enum Lock {
    /// Nothing else is running. Keep the file open for as long as this runs.
    Ours(#[allow(dead_code)] File),
    Running(Option<Pid>),
}

fn lock(path: &Path) -> Result<Lock, Box<dyn Error>> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    if flock(&file, FlockOperation::NonBlockingLockExclusive).is_err() {
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        let pid = text.trim().parse().ok().and_then(Pid::from_raw);
        return Ok(Lock::Running(pid));
    }
    file.set_len(0)?;
    writeln!(file, "{}", std::process::id())?;
    Ok(Lock::Ours(file))
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
    let _lock = match (lock(&lock_path(runtime_dir.as_ref(), &display))?, args.mode) {
        (Lock::Running(_), Mode::Show) => return Err("already running".into()),
        (Lock::Running(pid), _) => {
            let pid = pid.ok_or("could not tell which process to stop")?;
            kill_process(pid, Signal::TERM)?;
            return Ok(());
        }
        (Lock::Ours(_), Mode::Hide) => return Ok(()),
        (lock, _) => lock,
    };

    let path = args.config.or_else(config::default_path);
    // Before reading them, so that no change is missed.
    let watch = path.as_deref().map(Watch::new);
    let (mut config, problems) = Config::load(path.as_deref());
    for problem in problems {
        eprintln!("tapboard: {problem}");
    }
    if let Some(height) = args.height {
        config.height = height;
    }
    let connection = Connection::connect_to_env()?;
    tapboard::run(&connection, config, watch)
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tapboard: {err}\nTry 'tapboard --help'.");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tapboard: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_read() {
        let parse = |args: &[&str]| parse_args(args.iter().map(|a| a.to_string()));
        let args = parse(&["--toggle", "--height", "250"]).unwrap().unwrap();
        assert_eq!((args.mode, args.height), (Mode::Toggle, Some(250)));
        assert!(parse(&["--height", "5"]).is_err());
        assert!(parse(&["--height"]).is_err());
        assert!(parse(&["x"]).is_err());
    }

    #[test]
    fn second_one_finds_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = lock_path(dir.path(), OsStr::new("/run/wayland-1"));
        let first = lock(&path).unwrap();
        assert!(matches!(first, Lock::Ours(_)));
        let own = Pid::from_raw(std::process::id() as i32);
        assert!(matches!(lock(&path).unwrap(), Lock::Running(pid) if pid == own));
        drop(first);
        assert!(matches!(lock(&path).unwrap(), Lock::Ours(_)));
    }
}

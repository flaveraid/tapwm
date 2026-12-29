use std::{
    error::Error,
    ffi::CString,
    io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
};

use nix::unistd::{Uid, User};
use rustix::process::{set_dumpable_behavior, DumpableBehavior};
use tap_lock::{
    checker::{serve, Checker},
    config,
};
use wayland_client::Connection;

mod pam;

const HELP: &str = "\
tap-lock, a lock screen for Wayland

Usage: tap-lock [OPTIONS]

Locks the screen until you type your password.

  -c, --config <FILE>  Settings file [default: ~/.config/tap-lock/config.toml]
      --print-config   Print the default settings file
  -h, --help           Show this help
  -V, --version        Show the version
";

/// Makes this program check passwords that come in on its standard input. It is started like
/// this by itself.
const CHECK: &str = "--check-passwords";

#[derive(Debug, PartialEq, Eq)]
enum What {
    Lock(Option<PathBuf>),
    Check,
    Nothing,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<What, String> {
    let mut path = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" | "--config" => {
                path = Some(args.next().ok_or(format!("{arg} needs a value"))?.into());
            }
            "--print-config" => {
                print!("{}", config::DEFAULT);
                return Ok(What::Nothing);
            }
            CHECK => return Ok(What::Check),
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(What::Nothing);
            }
            "-V" | "--version" => {
                println!("tap-lock {}", env!("CARGO_PKG_VERSION"));
                return Ok(What::Nothing);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(What::Lock(path))
}

/// Without our file, PAM refuses every password, and nobody could unlock the screen.
fn find_rules() -> Result<(), String> {
    let mut places = pam::PLACES
        .iter()
        .map(|dir| Path::new(dir).join(pam::SERVICE));
    if places.any(|file| file.exists()) {
        return Ok(());
    }
    Err(format!(
        "{}/{} is missing, so passwords cannot be checked. See docs/lock-screen.md in the source \
         of tapwm",
        pam::PLACES[0],
        pam::SERVICE
    ))
}

/// Keep other programs of the user from reading the memory of this one, and passwords out of
/// core dumps.
fn hide_memory() {
    if let Err(err) = set_dumpable_behavior(DumpableBehavior::NotDumpable) {
        eprintln!("tap-lock: could not protect its memory: {err}");
    }
}

fn check() -> Result<(), Box<dyn Error>> {
    hide_memory();
    let user = User::from_uid(Uid::current())?.ok_or("this user has no name")?;
    let user = CString::new(user.name)?;
    let stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    serve(stream, |password, say| {
        pam::check(&user, password, say).unwrap_or_else(|err| {
            eprintln!("tap-lock: {err}");
            say("The password could not be checked");
            false
        })
    })?;
    Ok(())
}

/// Starts this program once more, to check passwords. Ends the one from before.
fn start_check(before: &mut Option<Child>) -> io::Result<UnixStream> {
    if let Some(mut child) = before.take() {
        let _ = child.kill();
        child.wait()?;
    }
    let (own, other) = UnixStream::pair()?;
    // Works even if an update has replaced the file meanwhile.
    let child = Command::new("/proc/self/exe")
        .arg0("tap-lock")
        .arg(CHECK)
        .stdin(OwnedFd::from(other))
        .stdout(Stdio::null())
        .spawn()?;
    *before = Some(child);
    Ok(own)
}

fn lock(path: Option<PathBuf>) -> Result<(), Box<dyn Error>> {
    find_rules()?;
    let connection = Connection::connect_to_env()?;
    // The limits of tapwm look at which program this is when it connects, which has to be over.
    connection.roundtrip()?;
    let mut child = None;
    let checker = Checker::new(Box::new(move || start_check(&mut child)))
        .map_err(|err| format!("passwords cannot be checked: {err}"))?;
    hide_memory();
    let path = path.or_else(config::default_path);
    tap_lock::run(&connection, path.as_deref(), checker)
}

fn main() -> ExitCode {
    let result = match parse_args(std::env::args().skip(1)) {
        Ok(What::Lock(path)) => lock(path),
        Ok(What::Check) => check(),
        Ok(What::Nothing) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tap-lock: {err}\nTry 'tap-lock --help'.");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tap-lock: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parse_args_handles_config_and_print_config() {
        assert_eq!(parse_args(args(&[])), Ok(What::Lock(None)));
        assert_eq!(
            parse_args(args(&["-c", "/tmp/lock.toml"])),
            Ok(What::Lock(Some(PathBuf::from("/tmp/lock.toml"))))
        );
        assert_eq!(
            parse_args(args(&["--config", "/tmp/lock.toml"])),
            Ok(What::Lock(Some(PathBuf::from("/tmp/lock.toml"))))
        );
        assert_eq!(parse_args(args(&["--print-config"])), Ok(What::Nothing));
        assert!(parse_args(args(&["-c"])).is_err());
    }
}

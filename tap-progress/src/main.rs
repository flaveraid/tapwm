//! tap-progress runs programs in a terminal, and has the bar show how far they are.

use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    os::unix::process::CommandExt,
    process::{Command, ExitCode},
};

use scan::Progress;

mod report;
mod scan;
mod terminal;

const HELP: &str = "\
tap-progress shows on the bar how far programs in a terminal are

Usage: tap-progress [COMMAND [ARGUMENTS]...]

With a command, such as `tap-progress make`, the bar shows that it is busy, or how far it is if it
tells the terminal. Without one, it starts your shell, and the bar shows what each program in it
tells the terminal. Set it as the shell of your terminal for that.

  -h, --help           Show this help
  -V, --version        Show the version
";

/// The shell of the user, unless that is this program.
fn shell() -> OsString {
    let own = env::current_exe().ok();
    let is_other = |shell: &OsString| fs::canonicalize(shell).is_ok_and(|path| Some(path) != own);
    let shell = env::var_os("SHELL").filter(is_other);
    shell.unwrap_or_else(|| "/bin/sh".into())
}

fn starts_with_dash(text: &OsStr) -> bool {
    text.as_encoded_bytes().starts_with(b"-")
}

fn main() -> ExitCode {
    let mut args = env::args_os();
    // Terminals start a login shell like this.
    let is_login = args.next().is_some_and(|name| starts_with_dash(&name));
    let mut command: Vec<OsString> = args.collect();
    match command.first().and_then(|first| first.to_str()) {
        Some(terminal::INSIDE) => {
            return terminal::become_program(&command[1..], is_login).into();
        }
        Some("-h" | "--help") => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("-V" | "--version") => {
            println!("tap-progress {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--") => drop(command.remove(0)),
        Some(other) if other.starts_with('-') => {
            eprintln!("tap-progress: unknown option: {other}\nTry 'tap-progress --help'.");
            return ExitCode::from(2);
        }
        _ => {}
    }
    let is_shell = command.is_empty();
    if is_shell {
        command.push(shell());
    }
    let ended = if terminal::is_there() {
        match terminal::Inside::start(&command, is_login) {
            Ok(inside) => inside.run((!is_shell).then_some(Progress::Busy)),
            // Then do without knowing how far it is.
            Err(_) if is_shell => {
                let err = Command::new(&command[0]).exec();
                Ok(terminal::not_started(&command[0], &err))
            }
            Err(_) => terminal::run_as_is(&command),
        }
    } else {
        terminal::run_as_is(&command)
    };
    match ended {
        Ok(code) => code.into(),
        Err(err) => {
            eprintln!("tap-progress: {err}");
            ExitCode::FAILURE
        }
    }
}

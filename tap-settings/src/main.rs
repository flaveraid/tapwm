use std::{env, error::Error, path::PathBuf, process::ExitCode};

use tap_settings::pages::Page;
use wayland_client::Connection;

const HELP: &str = "\
tap-settings, the settings of tapwm, tap-shell and tapboard

Usage: tap-settings [OPTIONS] [PAGE]

The page can be wallpaper, gestures, regions, keys, windows, animations, screen, touchpad, power,
programs, bar, shortcuts, keyboard, keyboard-size, languages or lock.

  -h, --help           Show this help
  -V, --version        Show the version
";

/// The page to show. Returns `None` if help or the like was printed.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Option<Page>>, String> {
    let mut page = None;
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("tap-settings {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other if other.starts_with('-') => return Err(format!("unknown option: {other}")),
            name => {
                let known = Page::ALL.into_iter().find(|page| page.name() == name);
                page = Some(known.ok_or(format!("there is no page {name}"))?);
            }
        }
    }
    Ok(Some(page))
}

/// `~/.config`, or its equivalent.
fn settings_dir() -> Option<PathBuf> {
    let set = env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty());
    let usual = || Some(PathBuf::from(env::var_os("HOME")?).join(".config"));
    set.map(PathBuf::from).or_else(usual)
}

fn run(page: Option<Page>) -> Result<(), Box<dyn Error>> {
    let base = settings_dir().ok_or("HOME is not set")?;
    let connection = Connection::connect_to_env()?;
    tap_settings::run(&connection, &base, page)
}

fn main() -> ExitCode {
    let page = match parse_args(env::args().skip(1)) {
        Ok(Some(page)) => page,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tap-settings: {err}\nTry 'tap-settings --help'.");
            return ExitCode::from(2);
        }
    };
    match run(page) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tap-settings: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_can_be_named() {
        let parse = |args: &[&str]| parse_args(args.iter().map(|arg| arg.to_string()));
        assert_eq!(parse(&[]), Ok(Some(None)));
        assert_eq!(parse(&["gestures"]), Ok(Some(Some(Page::Gestures))));
        assert!(parse(&["x"]).is_err() && parse(&["--x"]).is_err());
        assert!(Page::ALL.iter().all(|page| HELP.contains(page.name())));
    }
}

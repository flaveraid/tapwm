use std::{error::Error, path::PathBuf, process::ExitCode};

use smithay::reexports::calloop::EventLoop;
use tapwm::{backend, wallpaper::Wallpaper, App, Options};
use tracing_subscriber::EnvFilter;

const HELP: &str = "\
tapwm, a touch-first scrolling Wayland compositor

Usage: tapwm [OPTIONS]

  -e, --exec <COMMAND>      Start a program once running. May be repeated
      --backend <BACKEND>   auto, tty or winit [default: auto]
      --scale <N>           Output scale, a whole number
      --wallpaper <FILE>    JPEG or PNG shown behind the windows
      --terminal <COMMAND>  Program for the terminal shortcut [default: foot]
  -h, --help                Show this help
  -V, --version             Show the version

Swipe left or right with three fingers to move between windows.

Shortcuts use Super on the tablet, or Alt when running in a window:
  Super+Left, Super+Right   Move between windows
  Super+Return              Open a terminal
  Super+Q                   Close the window
  Super+Shift+E             Quit
  Ctrl+Alt+F1 to F12        Switch virtual terminal
";

#[derive(Debug, Clone, Copy, PartialEq)]
enum BackendChoice {
    Auto,
    Tty,
    Winit,
}

#[derive(Debug, PartialEq)]
struct Args {
    exec: Vec<String>,
    backend: BackendChoice,
    scale: Option<i32>,
    terminal: Option<String>,
    wallpaper: Option<PathBuf>,
}

/// Returns `None` if help or the version was printed.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut parsed = Args {
        exec: Vec::new(),
        backend: BackendChoice::Auto,
        scale: None,
        terminal: None,
        wallpaper: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "-e" | "--exec" => parsed.exec.push(value()?),
            "--terminal" => parsed.terminal = Some(value()?),
            "--wallpaper" => parsed.wallpaper = Some(value()?.into()),
            "--backend" => {
                parsed.backend = match value()?.as_str() {
                    "auto" => BackendChoice::Auto,
                    "tty" => BackendChoice::Tty,
                    "winit" => BackendChoice::Winit,
                    other => return Err(format!("unknown backend: {other}")),
                }
            }
            "--scale" => {
                let scale = value()?;
                parsed.scale = match scale.parse() {
                    Ok(n @ 1..=8) => Some(n),
                    _ => {
                        return Err(format!(
                            "scale must be a whole number from 1 to 8, not {scale}"
                        ))
                    }
                }
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("tapwm {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(Some(parsed))
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    let options = Options {
        scale: args.scale,
        terminal: args.terminal,
    };
    let mut app = App::new(&event_loop, options)?;

    let on_desktop =
        std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some();
    match args.backend {
        BackendChoice::Winit => backend::winit::init(&mut app)?,
        BackendChoice::Auto if on_desktop => backend::winit::init(&mut app)?,
        BackendChoice::Tty | BackendChoice::Auto => backend::tty::init(&mut app)?,
    }

    app.wallpaper = Wallpaper::load(args.wallpaper.as_deref());

    for command in &args.exec {
        app.spawn(command);
    }
    event_loop.run(None, &mut app, App::after_dispatch)?;
    Ok(())
}

fn main() -> ExitCode {
    let filter =
        EnvFilter::try_from_env("TAPWM_LOG").unwrap_or_else(|_| EnvFilter::new("warn,tapwm=info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tapwm: {err}\nTry 'tapwm --help'.");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tapwm: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Args>, String> {
        parse_args(args.iter().map(|a| a.to_string()))
    }

    #[test]
    fn options_are_read() {
        let args = parse(&[
            "-e",
            "foot",
            "--scale",
            "2",
            "--exec",
            "a b",
            "--backend",
            "tty",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(args.exec, ["foot", "a b"]);
        assert_eq!(args.scale, Some(2));
        assert_eq!(args.backend, BackendChoice::Tty);
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(parse(&["--scale", "0"]).is_err());
        assert!(parse(&["--scale"]).is_err());
        assert!(parse(&["--backend", "x"]).is_err());
        assert!(parse(&["foot"]).is_err());
    }
}

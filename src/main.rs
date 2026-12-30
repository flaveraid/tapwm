use std::{
    error::Error,
    path::{Path, PathBuf},
    process::ExitCode,
};

use smithay::reexports::calloop::EventLoop;
use tapwm::{
    backend, colors,
    config::{self, Config},
    limits::{self, Limits},
    memory, rotation, session, sleep, theme, watcher, x11, App, Options,
};
use tracing_subscriber::EnvFilter;

const HELP: &str = "\
tapwm, a touch-first scrolling Wayland compositor

Usage: tapwm [OPTIONS]

  -e, --exec <COMMAND>      Start a program once running. May be repeated
      --backend <BACKEND>   auto, tty or winit [default: auto]
  -c, --config <FILE>       Settings file [default: ~/.config/tapwm/config.toml]
      --print-config        Print the default settings file
      --check-config        Check the settings file for mistakes
      --scale <N>           Output scale, a whole number
      --terminal <COMMAND>  Program for the terminal shortcut [default: foot]
  -h, --help                Show this help
  -V, --version             Show the version

Gestures, which the settings file can change:
  Three-finger swipe left or right    Move between windows
  Three-finger swipe down             Show all windows at once, or go back
  Three-finger swipe up               Split the screen between two windows, or undo it
  Three-finger hold                   Show window previews (tap-shell)
  Swipe in from the left edge         Show all windows at once, or go back
  Swipe down from the top edge        Show or hide the control panel (tap-shell)
  Four-finger pinch                   Show all windows at once
  Four-finger tap                     Open a terminal
  Four-finger swipe up                Open the launcher
  Four-finger swipe left or right     Move the window to the next monitor
  Four-finger swipe down from the top Lock the screen
  Swipe up from the bottom edge       Open the launcher
  Two-finger swipe up from the bottom Show or hide the on-screen keyboard

Three and four finger swipes, pinches, holds, and four-finger tap also work on a touchpad.

Shortcuts, which the settings file can change, use Super on the tablet or Alt when nested:
  Super+Left, Super+Right   Move between windows
  Super+Tab                 Show all windows at once, or go back
  Super+Return              Open a terminal
  Super+D                   Open the launcher
  Super+S                   Split the screen between two windows, or undo it
  Super+F                   Let the window float, or stop that
  Super+V                   Send a picture-in-picture video to the next corner
  Super+C                   Show or hide the panel of tap-shell
  Super+K                   Show or hide the on-screen keyboard
  Super+M                   Go to the next monitor
  Super+Shift+M             Move the window to the next monitor
  Super+P                   Let monitors show the same as the tablet, or stop that
  Super+Q                   Close the window
  Super+R                   Turn the screen by a quarter, and keep it that way
  Super+Shift+R             Let it turn with the tablet, or keep it as it is
  Super+L                   Lock the screen
  Super+Shift+E             Quit
  Volume up / down / Mute   Change or mute volume (wpctl)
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
    config: Option<PathBuf>,
    check_config: bool,
}

/// Returns `None` if help or the version was printed.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Args>, String> {
    let mut parsed = Args {
        exec: Vec::new(),
        backend: BackendChoice::Auto,
        scale: None,
        terminal: None,
        config: None,
        check_config: false,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "-e" | "--exec" => parsed.exec.push(value()?),
            "--terminal" => parsed.terminal = Some(value()?),
            "-c" | "--config" => parsed.config = Some(value()?.into()),
            "--check-config" => parsed.check_config = true,
            "--print-config" => {
                print!("{}", config::DEFAULT);
                return Ok(None);
            }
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

fn run(args: Args) -> Result<ExitCode, Box<dyn Error>> {
    let on_desktop =
        std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some();
    let tty = match args.backend {
        BackendChoice::Auto => !on_desktop,
        choice => choice == BackendChoice::Tty,
    };
    if watcher::is_watched() {
        watcher::start_watched()?;
    } else if tty {
        return watcher::watch();
    }

    memory::return_early();
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    let options = Options {
        scale: args.scale,
        terminal: args.terminal,
    };
    let mut app = App::new(&event_loop, options)?;
    if let Some(path) = args.config.or_else(config::default_path) {
        app.watch_config(path);
    }

    let (limits, problems) = Limits::load(Path::new(limits::LIST));
    for problem in &problems {
        tracing::warn!(
            path = limits::LIST,
            "problem in the list of programs: {problem}"
        );
    }
    app.show_problems(Path::new(limits::LIST), problems);
    app.limits = limits;

    if tty {
        backend::tty::init(&mut app)?;
        x11::listen(&mut app, Path::new("/tmp"));
        session::announce(&app.socket_name, app.x11.display().as_deref());
        sleep::watch(&app, None);
        rotation::watch(&app);
    } else {
        backend::winit::init(&mut app)?;
        x11::listen(&mut app, Path::new("/tmp"));
    }
    theme::watch(&app);

    app.start_wallpaper();
    for command in app.config.startup.iter().chain(&args.exec) {
        app.spawn(command);
    }
    event_loop.run(None, &mut app, App::after_dispatch)?;
    Ok(ExitCode::SUCCESS)
}

fn check_config(path: Option<PathBuf>) -> ExitCode {
    let Some(path) = path.or_else(config::default_path) else {
        eprintln!("tapwm: no settings file");
        return ExitCode::FAILURE;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("tapwm: {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let (config, problems) = Config::parse(&text);
    let mut fine = report(&path, &problems);
    let path = colors::path(&path);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let (_, problems) = colors::Colors::resolve(
            config.theme,
            false,
            config.colors,
            config.light_colors,
            &text,
        );
        fine &= report(&path, &problems);
    }
    let (limits, problems) = Limits::load(Path::new(limits::LIST));
    if limits.are_on() || !problems.is_empty() {
        fine &= report(Path::new(limits::LIST), &problems);
    }
    if fine {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Returns whether there are no problems.
fn report(path: &Path, problems: &[String]) -> bool {
    for problem in problems {
        eprintln!("{}: {problem}", path.display());
    }
    if problems.is_empty() {
        println!("{} is fine", path.display());
    }
    problems.is_empty()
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
    if args.check_config {
        return check_config(args.config);
    }
    match run(args) {
        Ok(code) => code,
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

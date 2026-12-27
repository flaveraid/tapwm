//! tap-profile shows where tapwm and its programs spend their time.

use std::{
    env,
    error::Error,
    fs,
    io::ErrorKind,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::Duration,
};

use report::{Log, Numbers, Recording};
use system::Chip;
use tap_profile::Time;

mod report;
mod system;

const HELP: &str = "\
tap-profile shows where tapwm and its programs spend their time

Usage: tap-profile [OPTIONS] [NAME]
       tap-profile --compare NAME NAME

Records all programs that are running, shows a report, and keeps it under this name.

  -s, --seconds <N>    How long to record, from 1 to 300 [default: 10]
  -d, --delay <N>      Seconds to get ready, up to 60 [default: 3]
      --compare        Show two recordings next to each other
  -h, --help           Show this help
  -V, --version        Show the version

Recordings are in ~/.local/state/tap-profile. To see one on a timeline, open its trace.json in
https://ui.perfetto.dev.
";

const REPORT: &str = "report.txt";
const TRACE: &str = "trace.json";
const NUMBERS: &str = "numbers.tsv";
/// How often to look at the graphics chip.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Time for programs to finish what they do, and write it down.
const AFTER: Duration = Duration::from_millis(300);

#[derive(Debug, PartialEq)]
enum What {
    Record {
        name: String,
        seconds: u64,
        delay: u64,
    },
    Compare([String; 2]),
    Nothing,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<What, String> {
    let (mut seconds, mut delay, mut compare) = (10, 3, false);
    let mut names = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut number = |from: u64, to: u64| {
            let value = args.next().ok_or(format!("{arg} needs a value"))?;
            let number = value.parse().ok().filter(|n| (from..=to).contains(n));
            number.ok_or(format!("{arg} must be from {from} to {to}, not {value}"))
        };
        match arg.as_str() {
            "-s" | "--seconds" => seconds = number(1, 300)?,
            "-d" | "--delay" => delay = number(0, 60)?,
            "--compare" => compare = true,
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(What::Nothing);
            }
            "-V" | "--version" => {
                println!("tap-profile {}", env!("CARGO_PKG_VERSION"));
                return Ok(What::Nothing);
            }
            other if other.starts_with('-') => return Err(format!("unknown option: {other}")),
            // It becomes the name of a directory.
            name if name.is_empty() || name.starts_with('.') || name.contains('/') => {
                return Err(format!("not a name for a recording: {name}"));
            }
            name => names.push(name.to_string()),
        }
    }
    if compare {
        let names = names.try_into();
        return names
            .map(What::Compare)
            .map_err(|_| "--compare needs two names".into());
    }
    if names.len() > 1 {
        return Err("one name is enough".into());
    }
    Ok(What::Record {
        name: names.pop().unwrap_or_else(|| "last".into()),
        seconds,
        delay,
    })
}

/// `~/.local/state/tap-profile`, or its equivalent.
fn kept_dir() -> Result<PathBuf, &'static str> {
    let set = env::var_os("XDG_STATE_HOME").filter(|dir| !dir.is_empty());
    let usual = || Some(PathBuf::from(env::var_os("HOME")?).join(".local/state"));
    let dir = set.map(PathBuf::from).or_else(usual);
    Ok(dir.ok_or("HOME is not set")?.join("tap-profile"))
}

/// Make the directory that programs look for, without what an earlier recording left there.
fn prepare(dir: &Path) -> Result<(), Box<dyn Error>> {
    let until = fs::read_to_string(dir.join(tap_profile::UNTIL)).unwrap_or_default();
    let until: Time = until.trim().parse().unwrap_or(0);
    if until > tap_profile::now() {
        return Err(
            "another recording is going on, or was stopped just now. Try again later".into(),
        );
    }
    match fs::remove_dir_all(dir) {
        Err(err) if err.kind() != ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    Ok(fs::DirBuilder::new().mode(0o700).create(dir)?)
}

fn record(seconds: u64) -> Result<Recording, Box<dyn Error>> {
    let dir = tap_profile::dir().ok_or("XDG_RUNTIME_DIR is not set")?;
    prepare(&dir)?;
    let before = system::programs();
    let mut chip = Chip::find();
    let start = tap_profile::now();
    let end = start + seconds * 1_000_000_000;
    // Programs must not find half of it.
    let new = dir.join("new");
    fs::write(&new, end.to_string())?;
    fs::rename(new, dir.join(tap_profile::UNTIL))?;
    loop {
        let left = Duration::from_nanos(end.saturating_sub(tap_profile::now()));
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(LOOK_EVERY));
        chip.iter_mut().for_each(Chip::look);
    }
    let (speed, asleep) = chip.map_or((None, None), |chip| chip.result(end - start));
    let after = system::programs();
    thread::sleep(AFTER);

    let mut logs = Vec::new();
    for file in fs::read_dir(&dir)? {
        let file = file?;
        if file.file_name() != tap_profile::UNTIL {
            logs.push(Log::new(fs::read_to_string(file.path())?));
        }
    }
    logs.sort_by(|a, b| a.name.cmp(&b.name));
    fs::remove_dir_all(&dir)?;
    Ok(Recording {
        about: system::about(),
        start,
        end,
        logs,
        used: system::used(&before, &after, start),
        speed,
        asleep,
    })
}

fn numbers(name: &str) -> Result<Numbers, Box<dyn Error>> {
    let path = kept_dir()?.join(name).join(NUMBERS);
    let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(Numbers::read(&text))
}

fn run(what: What) -> Result<(), Box<dyn Error>> {
    match what {
        What::Record {
            name,
            seconds,
            delay,
        } => {
            let kept = kept_dir()?.join(name);
            println!("Recording for {seconds} s, starting in {delay} s.");
            thread::sleep(Duration::from_secs(delay));
            // Printing anything before the end would make the terminal draw.
            let recording = record(seconds)?;
            let text = recording.text();
            fs::create_dir_all(&kept)?;
            fs::write(kept.join(REPORT), &text)?;
            fs::write(kept.join(TRACE), recording.trace())?;
            fs::write(kept.join(NUMBERS), recording.numbers().write())?;
            println!("\n{text}\nKept in {}", kept.display());
        }
        What::Compare([a, b]) => {
            print!("{}", numbers(&a)?.compare(&numbers(&b)?, [&a, &b]));
        }
        What::Nothing => {}
    }
    Ok(())
}

fn main() -> ExitCode {
    let what = match parse_args(env::args().skip(1)) {
        Ok(what) => what,
        Err(err) => {
            eprintln!("tap-profile: {err}\nTry 'tap-profile --help'.");
            return ExitCode::from(2);
        }
    };
    match run(what) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tap-profile: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_read() {
        let parse = |args: &[&str]| parse_args(args.iter().map(|arg| arg.to_string()));
        let record = |name: &str, seconds, delay| {
            Ok(What::Record {
                name: name.into(),
                seconds,
                delay,
            })
        };
        assert_eq!(parse(&[]), record("last", 10, 3));
        assert_eq!(parse(&["-s", "20", "a", "-d", "0"]), record("a", 20, 0));
        let both = What::Compare(["a".into(), "b".into()]);
        assert_eq!(parse(&["--compare", "a", "b"]), Ok(both));
        for wrong in [
            &["--compare", "a"][..],
            &["a", "b"],
            &["../a"],
            &["-s", "0"],
            &["-s"],
            &["-x"],
        ] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
    }
}

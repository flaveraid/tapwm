//! Limits for programs outside a sandbox: which of them may do more than an ordinary app.
//!
//! This is off unless there is a list at [`LIST`]. Only the administrator can change that
//! file, and it names what each program may do. Everyone else gets what a sandboxed app gets.
//!
//! The name of a program proves nothing, so when one connects, tapwm asks the kernel which
//! process that is, and compares the file it runs with the one in the list. Any app can start
//! a program from the list, though, for example to take a screenshot. So tapwm or another
//! program in the list also has to have started it.
//!
//! This is no wall. What runs as the user can still change the settings of tapwm and of the
//! programs in the list, or ask one of them for a favor.

use std::{
    collections::HashSet,
    fs, io,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixStream},
    },
    path::{Path, PathBuf},
};

use nix::sys::socket::{getsockopt, sockopt::PeerPidfd};
use serde::Deserialize;
use smithay::reexports::{
    rustix::fs::{statx, AtFlags, StatxFlags, CWD},
    wayland_server::Client,
};
use tracing::{info, warn};

use crate::state::ClientState;

/// The list of programs that may do more.
pub const LIST: &str = "/etc/tapwm/programs.toml";

/// How many programs can be between tapwm and one that it started.
const LONGEST_CHAIN: usize = 16;

/// These are in the list unless it says something else about them. Without them, a mistake in
/// the list could leave nothing to unlock the screen, to type with or to start apps with.
/// The boolean marks programs that get their features only over a connection tapwm makes.
const ALWAYS: [(&str, &[Feature], bool); 4] = [
    ("swaylock", &[Feature::Lock], false),
    ("tap-lock", &[Feature::Lock], true),
    (
        "tapboard",
        &[Feature::Panels, Feature::Typing, Feature::InputMethod],
        true,
    ),
    ("tap-shell", &[Feature::Panels, Feature::Windows], true),
];
const ALWAYS_IN: [&str; 2] = ["/usr/local/bin", "/usr/bin"];

fn is_own(program: &Program) -> bool {
    program.only_from_tapwm
}

/// What not every program may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Feature {
    /// Draw over windows, or behind them.
    Panels,
    /// List windows and workspaces, switch between them and close them.
    Windows,
    /// Take pictures of the screen.
    Screenshots,
    /// Read and change the clipboard at any time.
    Clipboard,
    /// Press keys.
    Typing,
    /// Stand between the keyboard and apps.
    InputMethod,
    /// Lock the screen, and unlock it.
    Lock,
    /// Turn the screen off, and change its scale, rotation and colors.
    Display,
}

/// What a program may do besides what every app may.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Access {
    #[default]
    Everything,
    Only(Vec<Feature>),
    /// It is in a sandbox, see `sandbox.rs`.
    Sandboxed,
}

/// Whether a program may use a feature.
pub fn may(client: &Client, feature: Feature) -> bool {
    let state = client.get_data::<ClientState>();
    state.is_some_and(|state| match &state.access {
        Access::Everything => true,
        Access::Only(features) => features.contains(&feature),
        Access::Sandboxed => false,
    })
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Program {
    path: PathBuf,
    may: Vec<Feature>,
    /// It does not matter who started it.
    #[serde(default)]
    started_by_anyone: bool,
    /// It gets its features only over a connection that tapwm makes for it.
    #[serde(default)]
    only_from_tapwm: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    program: Vec<toml::Value>,
}

/// The programs that may do more than others.
#[derive(Debug, Default)]
pub struct Limits {
    /// `None` if every program may do everything.
    programs: Option<Vec<Program>>,
    /// Those that the log already mentions.
    logged: HashSet<(PathBuf, &'static str)>,
}

impl Limits {
    /// Without a file there are no limits. If something is wrong with it, only what is right
    /// counts, because a mistake must not give programs more than was meant.
    pub fn load(list: &Path) -> (Self, Vec<String>) {
        let text = match fs::metadata(list) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return (Self::default(), Vec::new())
            }
            Err(err) => Err(err.to_string()),
            Ok(about) if !only_root_can_change(about.uid(), about.mode()) => {
                Err("not used, because others than the administrator can change it".into())
            }
            Ok(_) => fs::read_to_string(list).map_err(|err| err.to_string()),
        };
        if let Err(err) = UnixStream::pair().and_then(|(one, _)| Ok(getsockopt(&one, PeerPidfd)?)) {
            // Nothing could be told apart, not even the lock screen.
            let problem = format!("has no effect, because this needs Linux 6.5 or newer: {err}");
            return (Self::default(), vec![problem]);
        }
        match text {
            Ok(text) => Self::parse(&text),
            Err(problem) => (Self::parse("").0, vec![problem]),
        }
    }

    /// The limits that a list sets, and anything wrong with it.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let file: File = toml::from_str(text).unwrap_or_else(|err| {
            problems.push(err.to_string().trim_end().to_string());
            File::default()
        });
        let mut programs = Vec::new();
        for (index, program) in file.program.into_iter().enumerate() {
            match program.try_into::<Program>() {
                Ok(mut program) if program.path.is_absolute() => {
                    if program.only_from_tapwm && program.started_by_anyone {
                        problems.push(format!(
                            "program {}: only-from-tapwm and started-by-anyone cannot both be true",
                            index + 1
                        ));
                        program.started_by_anyone = false;
                    }
                    programs.push(program);
                }
                Ok(_) => problems.push(format!("program {}: needs a whole path", index + 1)),
                Err(err) => {
                    let err = err.to_string();
                    problems.push(format!("program {}: {}", index + 1, err.trim_end()));
                }
            }
        }
        for (name, features, only_from_tapwm) in ALWAYS {
            let paths = ALWAYS_IN.map(|dir| Path::new(dir).join(name));
            if programs.iter().any(|program| paths.contains(&program.path)) {
                continue;
            }
            programs.extend(paths.map(|path| Program {
                path,
                may: features.to_vec(),
                started_by_anyone: false,
                only_from_tapwm,
            }));
        }
        let limits = Self {
            programs: Some(programs),
            logged: HashSet::new(),
        };
        (limits, problems)
    }

    /// Whether there is a list.
    pub fn are_on(&self) -> bool {
        self.programs.is_some()
    }

    /// Whether some program that is installed may lock the screen, and unlock it again.
    pub fn allow_a_lock_program(&self) -> bool {
        self.programs.as_ref().is_none_or(|programs| {
            let mut lockers = programs.iter().filter(|p| p.may.contains(&Feature::Lock));
            lockers.any(|program| program.path.exists())
        })
    }

    /// What a program may do over a connection that tapwm makes for it: those of tapwm, and
    /// any in the list that is the on-screen keyboard. `None` for the others, and without limits.
    pub fn handed(&self, path: &Path, is_keyboard: bool) -> Option<Access> {
        let programs = self.programs.as_ref()?;
        let path = fs::canonicalize(path).ok()?;
        let about = fs::metadata(&path).ok()?;
        let program = programs
            .iter()
            .find(|program| fs::canonicalize(&program.path).is_ok_and(|real| real == path))?;
        let is_handed = is_keyboard || is_own(program);
        (is_handed && only_root_can_change(about.uid(), about.mode()))
            .then(|| Access::Only(program.may.clone()))
    }

    /// What the program at the other end of a new connection may do.
    pub fn access(&mut self, stream: &UnixStream) -> Access {
        let Some(programs) = &self.programs else {
            return Access::Everything;
        };
        let (path, verdict) = match identify(stream, programs) {
            Ok(found) => found,
            Err(err) => {
                warn!(%err, "cannot tell which program connected, so it gets no extra features");
                return Access::Only(Vec::new());
            }
        };
        let (features, note) = match verdict {
            Verdict::Listed(features) => (features, "it is in the list"),
            Verdict::StartedByOther => (Vec::new(), "in the list, but started by another program"),
            Verdict::OnlyHanded => (
                Vec::new(),
                "in the list, but only tapwm can start it with these",
            ),
            Verdict::Unknown => (Vec::new(), "it is not in the list"),
        };
        if self.logged.insert((path.clone(), note)) {
            info!(program = ?path, may = ?features, "Limits: {note}");
        }
        Access::Only(features)
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Listed(Vec<Feature>),
    StartedByOther,
    OnlyHanded,
    Unknown,
}

fn only_root_can_change(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

/// Which program is at the other end, and what the list says about it.
fn identify(stream: &UnixStream, programs: &[Program]) -> io::Result<(PathBuf, Verdict)> {
    // This stands for the very process that connected, while a number can be used again for
    // another one. Linux has it since 6.5.
    let process = getsockopt(stream, PeerPidfd)?;
    let pid = number(&process)?;
    let found = judge(pid, std::process::id(), programs)?;
    if number(&process)? != pid {
        return Err(io::Error::other("it ended"));
    }
    Ok(found)
}

/// The number of a process, as long as it runs.
fn number(process: &OwnedFd) -> io::Result<u32> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", process.as_raw_fd()))?;
    let pid = info.lines().find_map(|line| line.strip_prefix("Pid:"));
    // It is -1 for one that has ended.
    pid.and_then(|pid| pid.trim().parse().ok())
        .ok_or_else(|| io::Error::other("it ended"))
}

fn judge(pid: u32, tapwm: u32, programs: &[Program]) -> io::Result<(PathBuf, Verdict)> {
    let path = executable(pid)?;
    let Some(program) = listed(pid, &path, programs) else {
        return Ok((path, Verdict::Unknown));
    };
    let verdict = if is_own(program) {
        Verdict::OnlyHanded
    } else if program.started_by_anyone || started_by(pid, tapwm, programs) {
        Verdict::Listed(program.may.clone())
    } else {
        Verdict::StartedByOther
    };
    Ok((path, verdict))
}

fn executable(pid: u32) -> io::Result<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe"))
}

fn listed<'a>(pid: u32, path: &Path, programs: &'a [Program]) -> Option<&'a Program> {
    programs.iter().find(|program| {
        fs::canonicalize(&program.path).is_ok_and(|real| real == path && runs(pid, &real))
    })
}

/// Whether a process runs this very file. The path alone is not enough: a process can have a
/// view of its own of what is where.
fn runs(pid: u32, path: &Path) -> bool {
    let about = |path: &Path| {
        // Does not wait for file systems that other programs provide.
        let flags = AtFlags::STATX_DONT_SYNC;
        statx(CWD, path, flags, StatxFlags::BASIC_STATS).ok()
    };
    let running = about(Path::new(&format!("/proc/{pid}/exe")));
    let (Some(running), Some(file)) = (running, about(path)) else {
        return false;
    };
    let id = |file: &smithay::reexports::rustix::fs::Statx| {
        (file.stx_dev_major, file.stx_dev_minor, file.stx_ino)
    };
    id(&running) == id(&file) && only_root_can_change(file.stx_uid, file.stx_mode.into())
}

/// Whether tapwm started a process, directly or through programs in the list.
fn started_by(mut pid: u32, tapwm: u32, programs: &[Program]) -> bool {
    for _ in 0..LONGEST_CHAIN {
        let Some(parent) = parent(pid) else {
            return false;
        };
        if parent == tapwm {
            return true;
        }
        let Ok(path) = executable(parent) else {
            return false;
        };
        let program = listed(parent, &path, programs);
        // tapwm starts everything through a shell, which may still be there.
        let trusted =
            program.is_some() || self::parent(parent) == Some(tapwm) && is_shell(parent, &path);
        // If the parent ended meanwhile, the number may have stood for another process.
        if !trusted || self::parent(pid) != Some(parent) {
            return false;
        }
        if program.is_some_and(|program| program.started_by_anyone) {
            return true;
        }
        pid = parent;
    }
    false
}

fn is_shell(pid: u32, path: &Path) -> bool {
    fs::canonicalize("/bin/sh").is_ok_and(|shell| shell == path && runs(pid, &shell))
}

fn parent(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name comes before it, in brackets, and may contain anything.
    let (_, rest) = stat.rsplit_once(") ")?;
    rest.split(' ').nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::{fs::PermissionsExt, process::CommandExt},
        process::{Child, Command},
        slice::from_ref,
        time::{Duration, Instant},
    };

    use super::*;

    fn program(name: &str) -> Program {
        let path = ALWAYS_IN.iter().map(|dir| Path::new(dir).join(name));
        Program {
            path: path.into_iter().find(|path| path.exists()).unwrap(),
            may: vec![Feature::Screenshots],
            started_by_anyone: false,
            only_from_tapwm: false,
        }
    }

    /// A command and all it starts, until this is dropped.
    struct Running(Child);

    impl Running {
        fn new(command: &str) -> Self {
            let mut shell = Command::new("/bin/sh");
            Self(
                shell
                    .args(["-c", command])
                    .process_group(0)
                    .spawn()
                    .unwrap(),
            )
        }

        /// The process id of the `sleep` in it, once `ready`.
        fn sleep(&self, ready: impl Fn(u32) -> bool) -> u32 {
            let start = Instant::now();
            loop {
                assert!(start.elapsed() < Duration::from_secs(10));
                let group = self.0.id().to_string();
                let found = fs::read_dir("/proc").unwrap().find_map(|entry| {
                    let pid = entry.ok()?.file_name().to_str()?.parse().ok()?;
                    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
                    let (name, rest) = stat.rsplit_once(") ")?;
                    let ours = rest.split(' ').nth(2) == Some(group.as_str());
                    (ours && name.ends_with("(sleep") && ready(pid)).then_some(pid)
                });
                if let Some(pid) = found {
                    return pid;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            use smithay::reexports::rustix::process::{kill_process_group, Pid, Signal};
            let _ = kill_process_group(Pid::from_child(&self.0), Signal::KILL);
            let _ = self.0.wait();
        }
    }

    fn verdict(command: &str, programs: &[Program]) -> Verdict {
        let running = Running::new(command);
        let pid = running.sleep(|_| true);
        judge(pid, std::process::id(), programs).unwrap().1
    }

    #[test]
    fn only_programs_in_the_list_get_more() {
        let listed = Verdict::Listed(vec![Feature::Screenshots]);
        assert_eq!(verdict("exec sleep 20", &[program("sleep")]), listed);
        assert_eq!(
            verdict("exec sleep 20", &[program("env")]),
            Verdict::Unknown
        );
    }

    #[test]
    fn it_matters_who_started_a_program() {
        let listed = Verdict::Listed(vec![Feature::Screenshots]);
        let (sleep, timeout) = (program("sleep"), program("timeout"));
        // The shell that tapwm runs a command with.
        assert_eq!(verdict("sleep 20; true", from_ref(&sleep)), listed);
        // A shell further down can belong to anyone.
        let command = "sh -c 'sleep 20; true'; true";
        assert_eq!(verdict(command, from_ref(&sleep)), Verdict::StartedByOther);

        let command = "exec timeout --foreground 20 sleep 20";
        assert_eq!(verdict(command, from_ref(&sleep)), Verdict::StartedByOther);
        assert_eq!(verdict(command, &[sleep.clone(), timeout.clone()]), listed);

        let free = |program: &Program| Program {
            started_by_anyone: true,
            ..program.clone()
        };
        assert_eq!(verdict(command, &[free(&sleep)]), listed);
        // What such a program starts counts as well.
        let command = "sh -c 'timeout --foreground 20 sleep 20; true'; true";
        let both = [sleep.clone(), timeout.clone()];
        assert_eq!(verdict(command, &both), Verdict::StartedByOther);
        assert_eq!(verdict(command, &[sleep, free(&timeout)]), listed);
    }

    #[test]
    fn a_program_that_was_let_go_counts_as_started_by_someone_else() {
        let running = Running::new("sleep 20 & exit");
        let shell = running.0.id();
        let pid = running.sleep(|pid| parent(pid) != Some(shell));
        if parent(pid) == Some(std::process::id()) {
            return; // Tests run as the first process of a container.
        }
        let (_, verdict) = judge(pid, std::process::id(), &[program("sleep")]).unwrap();
        assert_eq!(verdict, Verdict::StartedByOther);
    }

    #[test]
    fn the_programs_of_tapwm_get_features_only_from_tapwm() {
        let sleep = program("sleep");
        let (limits, _) = Limits::parse("");
        assert_eq!(limits.handed(&sleep.path, true), None);
        let limits = Limits {
            programs: Some(vec![sleep.clone()]),
            logged: HashSet::new(),
        };
        let given = Some(Access::Only(sleep.may.clone()));
        assert_eq!(limits.handed(&sleep.path, true), given);
        assert_eq!(limits.handed(&sleep.path, false), None);

        let own = Program {
            path: "/usr/bin/my-shell".into(),
            only_from_tapwm: true,
            ..sleep.clone()
        };
        assert!(is_own(&own) && !is_own(&sleep));

        let handed_sleep = Program {
            only_from_tapwm: true,
            ..sleep.clone()
        };
        let limits = Limits {
            programs: Some(vec![handed_sleep.clone()]),
            logged: HashSet::new(),
        };
        assert_eq!(limits.handed(&sleep.path, false), given);
        assert_eq!(
            verdict("exec sleep 20", &[handed_sleep]),
            Verdict::OnlyHanded
        );

        let (parsed, problems) = Limits::parse(
            r#"
            [[program]]
            path = "/usr/bin/my-shell"
            may = ["panels", "windows"]
            only-from-tapwm = true
            started-by-anyone = true
            "#,
        );
        let parsed = &parsed.programs.unwrap()[0];
        assert_eq!(problems.len(), 1);
        assert!(parsed.only_from_tapwm && !parsed.started_by_anyone);
    }

    #[test]
    fn a_program_that_others_can_change_gets_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("sleep");
        fs::copy(&program("sleep").path, &copy).unwrap();
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o777)).unwrap();
        let listed = Program {
            path: copy.clone(),
            ..program("sleep")
        };
        let command = format!("exec {} 20", copy.display());
        assert_eq!(verdict(&command, &[listed]), Verdict::Unknown);
    }

    #[test]
    fn mistakes_in_the_list_give_nobody_more() {
        let limits = |text: &str| {
            let (limits, problems) = Limits::parse(text);
            (limits.programs.unwrap(), problems.len())
        };
        let (always, _) = limits("");
        assert_eq!(always.len(), 8);
        assert_eq!(limits("[[program]"), (always.clone(), 1));
        assert_eq!(limits("[[programs]]"), (always.clone(), 1));
        let (programs, problems) = limits(
            r#"
            [[program]]
            path = "/usr/bin/a"
            may = ["everything"]
            [[program]]
            path = "b"
            may = ["lock"]
            [[program]]
            path = "/usr/bin/c"
            may = ["lock"]
            started-by = "anyone"
            [[program]]
            path = "/usr/bin/swaylock"
            may = []
            "#,
        );
        assert_eq!(problems, 3);
        assert_eq!(programs.len(), 7);
        assert_eq!(programs[0].may, []);
        assert_eq!(programs[1..], always[2..]);
    }

    #[test]
    fn the_example_is_fine() {
        let (limits, problems) = Limits::parse(include_str!("../assets/programs.toml"));
        assert_eq!(problems, Vec::<String>::new());
        assert!(limits.programs.unwrap().len() > 4);
    }

    #[test]
    fn a_list_that_others_can_change_is_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("programs.toml");
        let (limits, problems) = Limits::load(&list);
        assert!(!limits.are_on() && problems.is_empty());

        fs::write(
            &list,
            "[[program]]\npath = \"/usr/bin/a\"\nmay = [\"lock\"]",
        )
        .unwrap();
        fs::set_permissions(&list, fs::Permissions::from_mode(0o666)).unwrap();
        let (limits, problems) = Limits::load(&list);
        assert_eq!(problems.len(), 1);
        assert_eq!(limits.programs, Limits::parse("").0.programs);
    }
}

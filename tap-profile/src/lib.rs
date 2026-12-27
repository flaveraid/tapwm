//! Lets tapwm and its programs say what they spend time on, while `tap-profile` records.
//!
//! A program calls [`pass`] each time that its main loop has something to do, and [`span`] around
//! the steps in it. The recorder makes a directory with a file that says until when to record, and
//! each program that finds it writes its steps to a file next to that one. Programs look for it at
//! most four times per second, and only when they are awake anyway, so this costs next to nothing
//! while nobody records. Because of the time in the file, they also stop if the recorder dies.
//!
//! Names of steps are part of the program. Nothing that a user typed or opened can get into them.

use std::{
    cell::Cell,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        Mutex, MutexGuard, PoisonError,
    },
};

use rustix::time::{clock_gettime, ClockId};

/// Nanoseconds, by a clock that is the same for all programs.
pub type Time = u64;

/// Names of the steps of [`Track::Screen`]. A frame is in time if it shows at the next refresh.
pub const IN_TIME: &str = "frame in time";
pub const LATE: &str = "late frame";

/// Has the time at which to stop.
pub const UNTIL: &str = "until";
/// How often programs look whether to record.
pub const LOOK_EVERY: Time = 250_000_000;
/// Recordings are kept in main memory, so there is an end to them, whatever the file says.
pub const LONGEST: Time = 600_000_000_000;
const MOST_BYTES: usize = 64 << 20;

/// What did something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Track {
    /// A thread of the program, by its ID.
    Thread(u32),
    /// The graphics chip.
    Graphics,
    /// Frames, from the start of drawing until they show.
    Screen,
}

impl Track {
    fn letter(self) -> (char, u32) {
        match self {
            Self::Thread(id) => ('t', id),
            Self::Graphics => ('g', 0),
            Self::Screen => ('s', 0),
        }
    }
}

/// One step that a program did.
#[derive(Debug, Clone, PartialEq)]
pub struct Step<'a> {
    pub track: Track,
    pub start: Time,
    pub end: Time,
    pub name: &'a str,
}

impl<'a> Step<'a> {
    fn write(&self, to: &mut Vec<u8>) {
        let (letter, id) = self.track.letter();
        let Self {
            start, end, name, ..
        } = self;
        // This cannot fail in memory.
        let _ = writeln!(to, "{letter}{id} {start} {end} {name}");
    }

    /// Read a line of a file.
    pub fn read(line: &'a str) -> Option<Self> {
        let mut parts = line.splitn(4, ' ');
        let track = parts.next()?;
        let id = track.get(1..)?.parse().ok()?;
        let track = match track.get(..1)? {
            "t" => Track::Thread(id),
            "g" => Track::Graphics,
            "s" => Track::Screen,
            _ => return None,
        };
        let start = parts.next()?.parse().ok()?;
        let end = parts.next()?.parse().ok()?;
        let name = parts.next()?;
        (start <= end).then_some(Self {
            track,
            start,
            end,
            name,
        })
    }
}

/// Where recordings are made, which only this user can get at.
pub fn dir() -> Option<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty())?;
    Some(Path::new(&runtime).join("tap-profile"))
}

pub fn now() -> Time {
    let time = clock_gettime(ClockId::Monotonic);
    time.tv_sec as Time * 1_000_000_000 + time.tv_nsec as Time
}

/// Writes the steps of this program down.
struct Recorder {
    file: fs::File,
    until: Time,
    /// Not in the file yet.
    waiting: Vec<u8>,
    /// How much more may be written.
    room: usize,
}

impl Recorder {
    /// Join the recording in `dir`, if there is one that is not over.
    fn join(dir: &Path, now: Time) -> Option<Self> {
        let until = until(dir, now)?;
        let name = format!("{}-{until}", rustix::process::getpid().as_raw_nonzero());
        let file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join(name));
        let mut waiting = fs::read("/proc/self/comm").ok()?;
        if !waiting.ends_with(b"\n") {
            waiting.push(b'\n');
        }
        Some(Self {
            file: file.ok()?,
            until,
            waiting,
            room: MOST_BYTES,
        })
    }

    fn add(&mut self, step: &Step) {
        if step.start < self.until && self.waiting.len() < self.room {
            step.write(&mut self.waiting);
        }
    }

    fn save(&mut self) {
        let written = self.file.write_all(&self.waiting);
        self.room = match written {
            Ok(()) => self.room.saturating_sub(self.waiting.len()),
            // The memory is full, for example.
            Err(_) => 0,
        };
        self.waiting.clear();
    }
}

/// When the recording in `dir` ends, if there is one.
fn until(dir: &Path, now: Time) -> Option<Time> {
    let until = fs::read_to_string(dir.join(UNTIL)).ok()?;
    let until: Time = until.trim().parse().ok()?;
    (now..now + LONGEST).contains(&until).then_some(until)
}

static IS_ON: AtomicBool = AtomicBool::new(false);
static NEXT_LOOK: AtomicU64 = AtomicU64::new(0);
static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);

fn recorder() -> MutexGuard<'static, Option<Recorder>> {
    RECORDER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether someone records.
pub fn is_on() -> bool {
    IS_ON.load(Relaxed)
}

/// See whether someone records.
fn look(dir: &Path, now: Time) {
    let mut recorder = recorder();
    let until = until(dir, now);
    if recorder.as_ref().map(|recorder| recorder.until) != until {
        *recorder = until.and_then(|_| Recorder::join(dir, now));
        IS_ON.store(recorder.is_some(), Relaxed);
    }
}

/// Note something that is over.
pub fn add(track: Track, name: &'static str, start: Time, end: Time) {
    if let Some(recorder) = &mut *recorder() {
        recorder.add(&Step {
            track,
            start,
            end,
            name,
        });
    }
}

fn thread() -> u32 {
    thread_local!(static ID: Cell<Option<u32>> = const { Cell::new(None) });
    ID.get().unwrap_or_else(|| {
        let id = rustix::thread::gettid()
            .as_raw_nonzero()
            .get()
            .unsigned_abs();
        ID.set(Some(id));
        id
    })
}

/// A step that lasts until this is dropped.
#[must_use]
#[derive(Debug)]
pub struct Span {
    name: &'static str,
    start: Option<Time>,
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(start) = self.start {
            add(Track::Thread(thread()), self.name, start, now());
        }
    }
}

/// Begin a step. It has to end within the step that it began in.
pub fn span(name: &'static str) -> Span {
    Span {
        name,
        start: is_on().then(now),
    }
}

/// Everything that a program does before it waits again.
#[must_use]
#[derive(Debug)]
pub struct Pass(Option<Span>);

impl Drop for Pass {
    fn drop(&mut self) {
        self.0 = None;
        if is_on() {
            if let Some(recorder) = &mut *recorder() {
                recorder.save();
            }
        }
    }
}

/// Begin a round of the main loop. This has to be dropped before the program waits.
pub fn pass() -> Pass {
    let now = now();
    if now >= NEXT_LOOK.load(Relaxed) {
        NEXT_LOOK.store(now + LOOK_EVERY, Relaxed);
        if let Some(dir) = dir() {
            look(&dir, now);
        }
    }
    Pass(Some(span("pass")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_read_back() {
        let step = Step {
            track: Track::Thread(12),
            start: 5,
            end: 9,
            name: "blur behind panels",
        };
        let mut line = Vec::new();
        step.write(&mut line);
        let line = String::from_utf8(line).unwrap();
        assert_eq!(Step::read(line.trim_end()), Some(step));
        for wrong in ["", "x0 1 2 a", "t1 3 2 a", "t1 1 a", "é1 1 2 a"] {
            assert_eq!(Step::read(wrong), None);
        }
    }

    #[test]
    fn a_recording_is_joined_until_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let says = |until: Time| fs::write(dir.join(UNTIL), until.to_string()).unwrap();
        let start = now();
        look(dir, start);
        assert!(!is_on());
        // Nobody records for that long, so this is a mistake.
        says(start + 2 * LONGEST);
        look(dir, start);
        assert!(!is_on());

        let until = start + LONGEST / 2;
        says(until);
        look(dir, start);
        assert!(is_on());
        {
            let _outer = span("outer");
            drop(span("inner"));
        }
        add(Track::Graphics, "too late", until, until + 1);
        recorder().as_mut().unwrap().save();
        let name = format!("{}-{until}", std::process::id());
        let text = fs::read_to_string(dir.join(name)).unwrap();
        let steps: Vec<_> = text.lines().skip(1).filter_map(Step::read).collect();
        let names: Vec<_> = steps.iter().map(|step| step.name).collect();
        assert_eq!(names, ["inner", "outer"]);
        assert!(steps[1].start <= steps[0].start && steps[0].end <= steps[1].end);

        look(dir, until + 1);
        assert!(!is_on());
    }
}

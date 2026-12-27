//! Turns a recording into tables, a file for trace viewers, and numbers to compare.

use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write,
};

use tap_profile::{Step, Time, Track, IN_TIME, LATE};

use crate::system::Used;

/// Steps and programs that are less busy than this are left out of tables.
const LEAST: f64 = 0.0005;
/// Shares of the time, in percent, that tell how busy something is.
const SHARES: [&str; 3] = ["share %", "processor %", "graphics %"];
/// Below this many percent in both recordings, a comparison leaves it out.
const MATTERS: f64 = 0.5;
/// How many of the longest passes to show.
const LONGEST: usize = 8;

/// What one program wrote down.
#[derive(Debug, Default)]
pub struct Log {
    pub name: String,
    pub text: String,
}

impl Log {
    /// Read a file from a recording.
    pub fn new(text: String) -> Self {
        let name = text.lines().next().unwrap_or_default().into();
        Self { name, text }
    }

    /// What it did between these times.
    fn steps(&self, start: Time, end: Time) -> Vec<Step<'_>> {
        let steps = self.text.lines().skip(1).filter_map(Step::read);
        steps
            .filter(|step| step.start >= start && step.end <= end)
            .collect()
    }
}

/// Everything about one recording.
#[derive(Debug, Default)]
pub struct Recording {
    pub about: String,
    pub start: Time,
    pub end: Time,
    pub logs: Vec<Log>,
    pub used: Vec<Used>,
    /// Average speed of the graphics chip in MHz.
    pub speed: Option<f64>,
    /// Share of the time that it slept.
    pub asleep: Option<f64>,
}

/// How long something took each time.
#[derive(Debug, Default, Clone)]
struct Times {
    all: Vec<Time>,
    /// Without the steps in it.
    own: Time,
}

fn ms(time: Time) -> f64 {
    time as f64 / 1e6
}

impl Times {
    fn total(&self) -> Time {
        self.all.iter().sum()
    }

    /// In milliseconds, where this share of them took less long.
    fn at(&self, share: f64) -> f64 {
        let last = self.all.len().saturating_sub(1);
        let index = (last as f64 * share).round() as usize;
        self.all.get(index).map_or(0.0, |time| ms(*time))
    }
}

/// A step, and those that it is in.
struct Nested<'a> {
    step: &'a Step<'a>,
    /// The index of the one that it is directly in.
    parent: Option<usize>,
    own: Time,
}

/// Find out which steps are in which others. All have to be from the same track.
fn nested<'a>(steps: &[&'a Step<'a>]) -> Vec<Nested<'a>> {
    let mut steps = steps.to_vec();
    steps.sort_by_key(|step| (step.start, std::cmp::Reverse(step.end)));
    let mut all: Vec<Nested> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for step in steps {
        while open
            .last()
            .is_some_and(|last| all[*last].step.end < step.end)
        {
            open.pop();
        }
        let length = step.end - step.start;
        let parent = open.last().copied();
        if let Some(parent) = parent {
            let own = &mut all[parent].own;
            *own = own.saturating_sub(length);
        }
        open.push(all.len());
        all.push(Nested {
            step,
            parent,
            own: length,
        });
    }
    all
}

/// Steps with the same name in the same program, on its threads or on the graphics chip.
type Table<'a> = BTreeMap<(bool, &'a str, &'a str), Times>;

/// One round of a main loop, or a step outside of it.
struct Round<'a> {
    program: &'a str,
    start: Time,
    length: Time,
    /// The longest step, the longest in that one, and so on.
    inside: Vec<(&'a str, Time)>,
}

struct Parts<'a> {
    table: Table<'a>,
    rounds: Vec<Round<'a>>,
    frames: Times,
    late: usize,
}

fn parts<'a>(logs: &'a [(&'a str, Vec<Step<'a>>)]) -> Parts<'a> {
    let mut table = Table::new();
    let mut rounds = Vec::new();
    let mut frames = Times::default();
    let mut late = 0;
    for (program, steps) in logs {
        let mut tracks: BTreeMap<Track, Vec<&Step>> = BTreeMap::new();
        for step in steps {
            tracks.entry(step.track).or_default().push(step);
        }
        for (track, steps) in tracks {
            if track == Track::Screen {
                let is_frame = |step: &&&Step| matches!(step.name, IN_TIME | LATE);
                frames
                    .all
                    .extend(steps.iter().filter(is_frame).map(|s| s.end - s.start));
                late += steps.iter().filter(|step| step.name == LATE).count();
                continue;
            }
            let is_graphics = track == Track::Graphics;
            let nested = nested(&steps);
            let mut children: HashMap<usize, usize> = HashMap::new();
            let length = |index: usize| nested[index].step.end - nested[index].step.start;
            for (index, Nested { step, parent, own }) in nested.iter().enumerate() {
                let times = table.entry((is_graphics, program, step.name)).or_default();
                times.all.push(step.end - step.start);
                times.own += own;
                if let Some(parent) = parent {
                    let longest = children.entry(*parent).or_insert(index);
                    if length(index) > length(*longest) {
                        *longest = index;
                    }
                }
            }
            if is_graphics {
                continue;
            }
            for (index, own) in nested.iter().enumerate() {
                if own.parent.is_some() {
                    continue;
                }
                let mut inside = vec![(own.step.name, length(index))];
                let mut at = index;
                while let Some(next) = children.get(&at) {
                    at = *next;
                    inside.push((nested[at].step.name, length(at)));
                }
                rounds.push(Round {
                    program,
                    start: own.step.start,
                    length: length(index),
                    inside,
                });
            }
        }
    }
    frames.all.sort_unstable();
    table
        .values_mut()
        .for_each(|times| times.all.sort_unstable());
    rounds.sort_by_key(|round| std::cmp::Reverse(round.length));
    Parts {
        table,
        rounds,
        frames,
        late,
    }
}

fn percent(share: f64) -> String {
    format!("{:.1}%", share * 100.0)
}

fn or_unknown(value: Option<String>) -> String {
    value.unwrap_or_else(|| "?".into())
}

fn mib(bytes: u64) -> String {
    format!("{:.0} MiB", bytes as f64 / f64::from(1 << 20))
}

/// Rows of text below each other. The first `left` columns begin at the same place, and the
/// others end there.
fn columns(rows: &[Vec<String>], left: usize) -> String {
    let mut widths: Vec<usize> = Vec::new();
    for row in rows {
        widths.resize(widths.len().max(row.len()), 0);
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut text = String::new();
    for row in rows {
        let cells = row.iter().zip(&widths).enumerate();
        let cells = cells.map(|(index, (cell, width))| {
            if index < left {
                format!("{cell:<width$}")
            } else {
                format!("{cell:>width$}")
            }
        });
        text += cells.collect::<Vec<_>>().join("  ").trim_end();
        text.push('\n');
    }
    text
}

fn row<const N: usize>(cells: [&str; N]) -> Vec<String> {
    cells.map(String::from).to_vec()
}

impl Recording {
    fn length(&self) -> f64 {
        (self.end - self.start).max(1) as f64
    }

    fn steps(&self) -> Vec<(&str, Vec<Step<'_>>)> {
        let logs = self.logs.iter();
        logs.map(|log| (log.name.as_str(), log.steps(self.start, self.end)))
            .collect()
    }

    /// What to show to the user.
    pub fn text(&self) -> String {
        let steps = self.steps();
        let parts = parts(&steps);
        let mut text = format!("{}\n{:.1} s recorded\n", self.about, self.length() / 1e9);
        if self.logs.is_empty() {
            text += "\nNo steps: no program of tapwm that can be profiled did anything. After an \
                     update, log out and in again.\n";
        }

        let frames = &parts.frames;
        let count = frames.all.len();
        if count > 0 {
            let late = percent(parts.late as f64 / count as f64);
            let _ = write!(
                text,
                "\nFRAMES\n{count} shown, {} late ({late})\n\
                 From the start of drawing to the screen: median {:.1} ms, 95% below {:.1} ms, \
                 longest {:.1} ms\n",
                parts.late,
                frames.at(0.5),
                frames.at(0.95),
                frames.at(1.0),
            );
        }
        if self.speed.is_some() || self.asleep.is_some() {
            let speed = or_unknown(self.speed.map(|speed| format!("{speed:.0} MHz")));
            let asleep = or_unknown(self.asleep.map(percent));
            let _ = write!(
                text,
                "\nGRAPHICS CHIP\n{speed} on average while awake, asleep {asleep} of the time\n"
            );
        }

        let mut rows = vec![row([
            "PROGRAMS",
            "processor",
            "graphics",
            "wakeups/s",
            "memory",
            "graphics memory",
        ])];
        for used in &self.used {
            let is_own = self.logs.iter().any(|log| log.name == used.name);
            if !is_own && used.processor + used.graphics.unwrap_or(0.0) < LEAST {
                continue;
            }
            rows.push(vec![
                used.name.clone(),
                percent(used.processor),
                or_unknown(used.graphics.map(percent)),
                format!("{:.1}", used.wakeups),
                or_unknown(used.memory.map(mib)),
                or_unknown(used.graphics_memory.map(mib)),
            ]);
        }
        let _ = write!(text, "\n{}", columns(&rows, 1));

        for (graphics, title) in [(true, "GRAPHICS CHIP"), (false, "PROCESSOR")] {
            let own = parts.table.iter().filter(|(key, _)| key.0 == graphics);
            let mut own: Vec<_> = own.collect();
            own.retain(|(_, times)| times.total() as f64 / self.length() >= LEAST);
            own.sort_by_key(|(_, times)| std::cmp::Reverse(times.total()));
            if own.is_empty() {
                continue;
            }
            let mut rows = vec![row([
                title,
                "step",
                "share",
                "own share",
                "times/s",
                "median ms",
                "95%",
                "longest",
            ])];
            for ((_, program, name), times) in own {
                rows.push(vec![
                    program.to_string(),
                    name.to_string(),
                    percent(times.total() as f64 / self.length()),
                    percent(times.own as f64 / self.length()),
                    format!("{:.1}", times.all.len() as f64 / self.length() * 1e9),
                    format!("{:.2}", times.at(0.5)),
                    format!("{:.2}", times.at(0.95)),
                    format!("{:.2}", times.at(1.0)),
                ]);
            }
            let _ = write!(text, "\n{}", columns(&rows, 2));
        }

        if !parts.rounds.is_empty() {
            let mut rows = vec![row(["LONGEST", "at", "ms, and the longest step in it"])];
            for round in parts.rounds.iter().take(LONGEST) {
                let inside = round.inside.iter();
                let inside = inside.map(|(name, time)| format!("{name} {:.1}", ms(*time)));
                rows.push(vec![
                    round.program.into(),
                    format!("{:.2} s", (round.start - self.start) as f64 / 1e9),
                    inside.collect::<Vec<_>>().join(" > "),
                ]);
            }
            let _ = write!(text, "\n{}", columns(&rows, 3));
        }
        text
    }

    /// For ui.perfetto.dev and other viewers of the trace event format.
    pub fn trace(&self) -> String {
        let mut events = Vec::new();
        let us = |time: Time| time.saturating_sub(self.start) as f64 / 1e3;
        for (index, (program, steps)) in self.steps().iter().enumerate() {
            let pid = index + 1;
            let name = |kind: &str, tid: u32, name: &str| {
                let name = quoted(name);
                format!(
                    r#"{{"ph":"M","pid":{pid},"tid":{tid},"name":"{kind}","args":{{"name":{name}}}}}"#
                )
            };
            events.push(name("process_name", 0, program));
            events.push(name("thread_name", 0, "graphics chip"));
            for (id, step) in steps.iter().enumerate() {
                let what = quoted(step.name);
                let (from, to) = (us(step.start), us(step.end));
                let tid = match step.track {
                    Track::Thread(id) => id,
                    Track::Graphics => 0,
                    // Those of several monitors overlap.
                    Track::Screen => {
                        for (phase, at) in [("b", from), ("e", to)] {
                            events.push(format!(
                                r#"{{"ph":"{phase}","cat":"frame","id":{id},"pid":{pid},"tid":0,"name":{what},"ts":{at:.3}}}"#
                            ));
                        }
                        continue;
                    }
                };
                events.push(format!(
                    r#"{{"ph":"X","pid":{pid},"tid":{tid},"name":{what},"ts":{from:.3},"dur":{:.3}}}"#,
                    to - from
                ));
            }
        }
        format!("{{\"traceEvents\":[\n{}\n]}}\n", events.join(",\n"))
    }

    /// The same as the tables, to compare with another recording.
    pub fn numbers(&self) -> Numbers {
        let steps = self.steps();
        let parts = parts(&steps);
        let mut all = Vec::new();
        let mut add = |place: &str, what: &str, value: Option<f64>| {
            if let Some(value) = value {
                all.push((place.to_string(), what.to_string(), value));
            }
        };
        let count = parts.frames.all.len();
        if count > 0 {
            let per_second = count as f64 / self.length() * 1e9;
            add("frames", "shown/s", Some(per_second));
            let late = parts.late as f64 / count as f64 * 100.0;
            add("frames", "late %", Some(late));
            add("frames", "median ms", Some(parts.frames.at(0.5)));
            add("frames", "95% ms", Some(parts.frames.at(0.95)));
        }
        add("graphics chip", "MHz", self.speed);
        let asleep = self.asleep.map(|share| share * 100.0);
        add("graphics chip", "asleep %", asleep);

        // There can be several of the same program.
        let mut programs: BTreeMap<&str, Vec<&Used>> = BTreeMap::new();
        for used in &self.used {
            programs.entry(&used.name).or_default().push(used);
        }
        let sum = |all: &[&Used], value: &dyn Fn(&Used) -> Option<f64>| {
            all.iter()
                .filter_map(|used| value(used))
                .reduce(|a, b| a + b)
        };
        let mib = |bytes: Option<u64>| bytes.map(|bytes| bytes as f64 / f64::from(1 << 20));
        for (name, all) in programs {
            let processor = sum(&all, &|used| Some(used.processor * 100.0));
            let graphics = sum(&all, &|used| Some(used.graphics? * 100.0));
            if processor.unwrap_or(0.0) + graphics.unwrap_or(0.0) < LEAST * 100.0 {
                continue;
            }
            add(name, "processor %", processor);
            add(name, "graphics %", graphics);
            add(name, "wakeups/s", sum(&all, &|used| Some(used.wakeups)));
            add(name, "memory MiB", sum(&all, &|used| mib(used.memory)));
            let memory = sum(&all, &|used| mib(used.graphics_memory));
            add(name, "graphics memory MiB", memory);
        }
        for ((is_graphics, program, name), times) in &parts.table {
            let on = if *is_graphics {
                "graphics"
            } else {
                "processor"
            };
            let place = format!("{program}: {name}, {on}");
            let share = times.total() as f64 / self.length() * 100.0;
            add(&place, "share %", Some(share));
            add(&place, "median ms", Some(times.at(0.5)));
            add(&place, "95% ms", Some(times.at(0.95)));
        }
        Numbers(all)
    }
}

fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for letter in text.chars() {
        match letter {
            '"' | '\\' => quoted.extend(['\\', letter]),
            letter if letter.is_control() => {
                let _ = write!(quoted, "\\u{:04x}", u32::from(letter));
            }
            letter => quoted.push(letter),
        }
    }
    quoted.push('"');
    quoted
}

/// What was measured: where, what and how much.
#[derive(Debug, Clone, PartialEq)]
pub struct Numbers(Vec<(String, String, f64)>);

impl Numbers {
    pub fn write(&self) -> String {
        let lines = self.0.iter();
        let lines = lines.map(|(place, what, value)| format!("{place}\t{what}\t{value}\n"));
        lines.collect()
    }

    pub fn read(text: &str) -> Self {
        let read = |line: &str| {
            let mut parts = line.split('\t');
            let (place, what) = (parts.next()?, parts.next()?);
            Some((place.into(), what.into(), parts.next()?.parse().ok()?))
        };
        Self(text.lines().filter_map(read).collect())
    }

    fn get(&self, place: &str, what: &str) -> Option<f64> {
        let mut all = self.0.iter();
        all.find(|(p, w, _)| p == place && w == what)
            .map(|(.., value)| *value)
    }

    /// Whether something took a share of the time that matters, or is no such thing.
    fn is_busy(&self, place: &str) -> bool {
        let mut shares = SHARES.iter().filter_map(|what| self.get(place, what));
        let first = shares.next();
        first.is_none_or(|first| first >= MATTERS || shares.any(|share| share >= MATTERS))
    }

    /// Both next to each other, without what is hardly busy in both.
    pub fn compare(&self, other: &Self, names: [&str; 2]) -> String {
        let only_there = other.0.iter();
        let only_there = only_there.filter(|(place, what, _)| self.get(place, what).is_none());
        let mut rows = vec![row(["WHERE", "WHAT", names[0], names[1], "change"])];
        for (place, what, _) in self.0.iter().chain(only_there) {
            let (a, b) = (self.get(place, what), other.get(place, what));
            let is_in = |all: &Self| all.0.iter().any(|(other, ..)| other == place);
            if ![self, other]
                .iter()
                .any(|all| is_in(all) && all.is_busy(place))
            {
                continue;
            }
            let shown = |value: Option<f64>| value.map_or("-".into(), |v| format!("{v:.2}"));
            let change = match (a, b) {
                (Some(a), Some(b)) if a > 0.0 => format!("{:+.0}%", (b / a - 1.0) * 100.0),
                _ => String::new(),
            };
            rows.push(vec![
                place.clone(),
                what.clone(),
                shown(a),
                shown(b),
                change,
            ]);
        }
        columns(&rows, 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Time = 1_000_000;

    fn log(name: &str, steps: &[(&str, Time, Time, &str)]) -> Log {
        let mut text = format!("{name}\n");
        for (track, start, end, name) in steps {
            let _ = writeln!(text, "{track} {} {} {name}", start * MS, end * MS);
        }
        Log::new(text)
    }

    fn recording() -> Recording {
        let tapwm = [
            ("t5", 2, 3, "scene"),
            ("t5", 1, 6, "frame"),
            ("t5", 0, 10, "pass"),
            ("t5", 20, 21, "pass"),
            // Another thread at the same time.
            ("t6", 2, 9, "label"),
            ("g0", 4, 6, "blur surface"),
            ("g0", 4, 12, "frame"),
            ("s0", 1, 16, IN_TIME),
            ("s0", 20, 54, LATE),
            ("t5", 98, 101, "pass"),
        ];
        Recording {
            about: "Test".into(),
            start: 0,
            end: 100 * MS,
            logs: vec![log("tapwm", &tapwm)],
            ..Recording::default()
        }
    }

    #[test]
    fn time_of_steps_is_not_counted_twice() {
        let recording = recording();
        let steps = recording.steps();
        let parts = parts(&steps);
        let times = |graphics, name| {
            let times = &parts.table[&(graphics, "tapwm", name)];
            (times.all.len(), times.total() / MS, times.own / MS)
        };
        // The last one was not over in time.
        assert_eq!(times(false, "pass"), (2, 11, 6));
        assert_eq!(times(false, "frame"), (1, 5, 4));
        assert_eq!(times(false, "label"), (1, 7, 7));
        assert_eq!(times(true, "frame"), (1, 8, 6));
        assert_eq!((parts.frames.all.len(), parts.late), (2, 1));
        let inside: Vec<_> = parts.rounds[0].inside.iter().map(|part| part.0).collect();
        assert_eq!(inside, ["pass", "frame", "scene"]);
    }

    #[test]
    fn report_has_what_matters() {
        let text = recording().text();
        assert!(text.contains("2 shown, 1 late (50.0%)"), "{text}");
        assert!(text.contains("pass 10.0 > frame 5.0 > scene 1.0"), "{text}");
        let nothing = Recording::default().text();
        assert!(nothing.contains("No steps"), "{nothing}");
    }

    #[test]
    fn recordings_are_compared() {
        let idle = Numbers(vec![("a".into(), "processor %".into(), 0.1)]);
        assert_eq!(idle.compare(&idle, ["a", "b"]).lines().count(), 1);
        let a = recording().numbers();
        assert_eq!(Numbers::read(&a.write()), a);
        let mut slower = recording();
        slower.logs = vec![log("tapwm", &[("g0", 4, 8, "blur surface")])];
        let text = a.compare(&slower.numbers(), ["a", "b"]);
        let line = |start: &str| text.lines().find(|line| line.starts_with(start));
        let blur = line("tapwm: blur surface, graphics  share %").unwrap();
        assert!(blur.ends_with("+100%"), "{text}");
        assert!(line("tapwm: label").unwrap().ends_with(" -"), "{text}");
    }

    #[test]
    fn traces_are_valid() {
        let trace = recording().trace();
        assert!(trace.contains(r#""tid":5,"name":"scene","ts":2000.000,"dur":1000.000"#));
        assert_eq!(trace.matches('{').count(), trace.matches('}').count());
        assert_eq!(quoted("a\"\\\n"), r#""a\"\\\u000a""#);
    }
}

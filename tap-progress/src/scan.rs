//! Finds what programs tell a terminal about their progress.
//!
//! This began in ConEmu, and Windows Terminal, Ghostty and others know it by now:
//! `ESC ] 9 ; 4 ; state ; percent`, with BEL or `ESC \` at the end.

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
/// These end a sequence early.
const CANCEL: [u8; 2] = [0x18, 0x1a];
/// No report is longer than this. Other sequences can have whole pictures in them.
const LONGEST: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Nobody knows how far it is.
    Busy,
    /// Up to 100.
    Percent(u8),
}

#[derive(Default)]
enum State {
    #[default]
    Text,
    /// After an ESC.
    Escape,
    /// In a sequence like that of a report.
    Inside,
    /// The same, after an ESC.
    Ending,
}

/// Goes through what programs write, which can be cut anywhere.
#[derive(Default)]
pub struct Scanner {
    state: State,
    /// The sequence so far, and one byte more if it is too long.
    sequence: Vec<u8>,
    now: Option<Progress>,
}

impl Scanner {
    /// Returns what the last report in there says, if there is one. `Some(None)` is for the end.
    pub fn read(&mut self, mut bytes: &[u8]) -> Option<Option<Progress>> {
        let mut last = None;
        while let Some((&byte, rest)) = bytes.split_first() {
            bytes = rest;
            match self.state {
                State::Text => {
                    // Most of it is text, so go on to the next one at once.
                    if byte != ESC {
                        let next = bytes.iter().position(|byte| *byte == ESC);
                        bytes = &bytes[next.unwrap_or(bytes.len())..];
                        continue;
                    }
                    self.state = State::Escape;
                }
                State::Escape => {
                    self.sequence.clear();
                    self.state = match byte {
                        b']' => State::Inside,
                        ESC => State::Escape,
                        _ => State::Text,
                    };
                }
                State::Inside => match byte {
                    ESC => self.state = State::Ending,
                    BEL => {
                        self.state = State::Text;
                        last = self.report().or(last);
                    }
                    _ if CANCEL.contains(&byte) => self.state = State::Text,
                    _ if self.sequence.len() <= LONGEST => self.sequence.push(byte),
                    _ => {}
                },
                State::Ending => {
                    if byte == b'\\' {
                        self.state = State::Text;
                        last = self.report().or(last);
                    } else {
                        // It was cut off, and another one begins.
                        self.state = State::Escape;
                        self.sequence.clear();
                        if byte == b']' {
                            self.state = State::Inside;
                        } else if byte != ESC {
                            self.state = State::Text;
                        }
                    }
                }
            }
        }
        last
    }

    /// Forget the last report.
    pub fn clear(&mut self) {
        self.now = None;
    }

    fn report(&mut self) -> Option<Option<Progress>> {
        let text = std::str::from_utf8(&self.sequence).ok()?;
        let mut parts = text.strip_prefix("9;4;")?.split(';');
        let state = parts.next()?;
        let percent = parts.next().and_then(|percent| percent.parse::<u32>().ok());
        let percent = percent.map(|percent| Progress::Percent(percent.min(100) as u8));
        self.now = match state {
            "0" => None,
            "1" => Some(percent.unwrap_or(Progress::Percent(0))),
            // Failed or paused, which can leave out how far it got.
            "2" | "4" => percent.or(self.now).or(Some(Progress::Busy)),
            "3" => Some(Progress::Busy),
            _ => return None,
        };
        Some(self.now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: Option<Progress> = Some(Progress::Percent(50));

    #[test]
    fn both_ends_are_known() {
        let mut scanner = Scanner::default();
        assert_eq!(scanner.read(b"a\x1b]9;4;1;50\x07b"), Some(HALF));
        assert_eq!(
            scanner.read(b"\x1b]9;4;3\x1b\\"),
            Some(Some(Progress::Busy))
        );
        assert_eq!(scanner.read(b"\x1b]9;4;0;\x1b\\"), Some(None));
        assert_eq!(scanner.read(b"plain \x1b[1mtext\x1b[0m"), None);
    }

    #[test]
    fn it_can_be_cut_anywhere() {
        let bytes = b"\x1b[1mx\x1b]9;4;1;50\x1b\\y";
        for cut in 0..bytes.len() {
            let mut scanner = Scanner::default();
            let first = scanner.read(&bytes[..cut]);
            assert_eq!(first.or(scanner.read(&bytes[cut..])), Some(HALF), "{cut}");
        }
    }

    #[test]
    fn other_sequences_are_left_out() {
        let mut scanner = Scanner::default();
        let long = [b"\x1b]52;c;".as_slice(), &[b'x'; 1000], b"\x07"].concat();
        assert_eq!(scanner.read(&long), None);
        for other in [
            "\x1b]9;hello\x07",
            "\x1b]0;9;4;1;50\x07",
            "\x1b]9;4;9;1\x07",
            "9;4;1;50\x07",
        ] {
            assert_eq!(scanner.read(other.as_bytes()), None, "{other:?}");
        }
        // One that never ends does not hide the next one.
        assert_eq!(scanner.read(b"\x1b]0;x\x1b]9;4;1;50\x07"), Some(HALF));
        assert_eq!(scanner.read(b"\x1b]0;x\x18\x1b]9;4;1;50\x07"), Some(HALF));
    }

    #[test]
    fn a_failure_stays_where_it_was() {
        let mut scanner = Scanner::default();
        assert_eq!(scanner.read(b"\x1b]9;4;1;50\x07\x1b]9;4;2\x07"), Some(HALF));
        assert_eq!(
            scanner.read(b"\x1b]9;4;4;70\x07"),
            Some(Some(Progress::Percent(70)))
        );
        assert_eq!(
            scanner.read(b"\x1b]9;4;1;900\x07"),
            Some(Some(Progress::Percent(100)))
        );
    }
}

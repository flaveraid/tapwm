//! Has passwords checked by another process.
//!
//! That can take seconds, and runs modules of the system that can do anything, so it should
//! neither hold up the lock screen nor take it down. Only a clear yes from there unlocks.

use std::{
    io::{self, ErrorKind, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::net::UnixStream,
    },
    time::Duration,
};

use zeroize::Zeroizing;

use crate::secret::{Secret, LONGEST};

/// The other process says that it is there within this time.
const PATIENCE: Duration = Duration::from_secs(5);
/// Nothing that it says is longer.
const LONGEST_LINE: usize = 4096;

const READY: &str = "ready";
const YES: &str = "yes";
const NO: &str = "no";
const SAY: &str = "say ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Yes,
    No,
    /// Something to show.
    Say(String),
    /// The other process ended without an answer.
    Gone,
}

/// Starts the other process. Returns the connection to it.
pub type Start = Box<dyn FnMut() -> io::Result<UnixStream>>;

pub struct Checker {
    start: Start,
    stream: Option<UnixStream>,
    /// The part of a line that is there.
    line: Vec<u8>,
}

impl Checker {
    /// Fails if passwords cannot be checked, and then the screen should not be locked.
    pub fn new(start: Start) -> io::Result<Self> {
        let mut checker = Self {
            start,
            stream: None,
            line: Vec::new(),
        };
        checker.connect()?;
        Ok(checker)
    }

    fn connect(&mut self) -> io::Result<&mut UnixStream> {
        self.line.clear();
        let mut stream = (self.start)()?;
        stream.set_read_timeout(Some(PATIENCE))?;
        let mut greeting = [0; READY.len() + 1];
        stream.read_exact(&mut greeting)?;
        if greeting != *format!("{READY}\n").as_bytes() {
            return Err(io::Error::other("not what checks passwords"));
        }
        stream.set_nonblocking(true)?;
        Ok(self.stream.insert(stream))
    }

    /// Have a password checked. The answer comes later.
    pub fn ask(&mut self, secret: &Secret) -> io::Result<()> {
        let text = secret.text().as_bytes();
        let mut message = Zeroizing::new(Vec::with_capacity(2 + LONGEST));
        message.extend((text.len() as u16).to_le_bytes());
        message.extend(text);
        let stream = match &mut self.stream {
            Some(stream) => stream,
            None => self.connect()?,
        };
        // It is short enough to go in one piece.
        let sent = stream.write_all(&message);
        if sent.is_err() {
            self.stream = None;
        }
        sent
    }

    /// Give up on what was asked. The next question goes to a new process.
    pub fn forget(&mut self) {
        self.stream = None;
    }

    /// Readable when there may be a reply.
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.stream.as_ref().map(AsFd::as_fd)
    }

    pub fn replies(&mut self) -> Vec<Reply> {
        let mut replies = Vec::new();
        let mut bytes = [0; 256];
        while let Some(stream) = &mut self.stream {
            match stream.read(&mut bytes) {
                Ok(length) if length > 0 => self.line.extend(&bytes[..length]),
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                _ => self.stream = None,
            }
            while let Some(end) = self.line.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.line.drain(..=end).collect();
                replies.extend(understand(&String::from_utf8_lossy(&line[..end])));
            }
            if self.line.len() > LONGEST_LINE {
                self.stream = None;
            }
            if self.stream.is_none() {
                replies.push(Reply::Gone);
            }
        }
        replies
    }
}

fn understand(line: &str) -> Option<Reply> {
    match line {
        YES => Some(Reply::Yes),
        NO => Some(Reply::No),
        _ => {
            let text = tapdraw::tidy(line.strip_prefix(SAY)?);
            (!text.is_empty()).then_some(Reply::Say(text))
        }
    }
}

/// The other side: check passwords until the lock screen goes away. `check` gets the password and
/// something to show messages with.
pub fn serve(
    mut stream: UnixStream,
    mut check: impl FnMut(&[u8], &mut dyn FnMut(&str)) -> bool,
) -> io::Result<()> {
    writeln!(stream, "{READY}")?;
    loop {
        let mut length = [0; 2];
        match stream.read_exact(&mut length) {
            Err(err) if err.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            result => result?,
        }
        let length = usize::from(u16::from_le_bytes(length));
        if length > LONGEST {
            return Err(io::Error::other("the password is too long"));
        }
        let mut password = Zeroizing::new(vec![0; length]);
        stream.read_exact(&mut password)?;
        let mut say = |text: &str| {
            let text = text.replace(['\n', '\r'], " ");
            // If nobody listens any more, the answer does not get there either.
            let _ = writeln!(&stream, "{SAY}{text}");
        };
        let is_right = check(&password, &mut say);
        writeln!(stream, "{}", if is_right { YES } else { NO })?;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn wait(checker: &mut Checker) -> Vec<Reply> {
        let start = Instant::now();
        let mut replies = Vec::new();
        let is_end = |reply: &Reply| !matches!(reply, Reply::Say(_));
        while !replies.iter().any(is_end) {
            assert!(start.elapsed() < Duration::from_secs(5));
            replies.extend(checker.replies());
            std::thread::sleep(Duration::from_millis(1));
        }
        replies
    }

    fn secret(text: &str) -> Secret {
        let mut secret = Secret::default();
        secret.push(text);
        secret
    }

    /// Takes "right", and ends at "crash".
    fn pretend() -> io::Result<UnixStream> {
        let (own, other) = UnixStream::pair()?;
        std::thread::spawn(move || {
            serve(other, |password, say| {
                say("one\ntwo");
                say(" ");
                assert_ne!(password, b"crash");
                password == b"right"
            })
        });
        Ok(own)
    }

    #[test]
    fn only_the_right_password_gets_a_yes() {
        let mut checker = Checker::new(Box::new(pretend)).unwrap();
        for (text, reply) in [("wrong", Reply::No), ("", Reply::No), ("right", Reply::Yes)] {
            checker.ask(&secret(text)).unwrap();
            assert_eq!(
                wait(&mut checker),
                [Reply::Say("one two".into()), reply],
                "{text}"
            );
        }
    }

    #[test]
    fn a_crash_is_not_a_yes_and_the_next_try_works() {
        let mut checker = Checker::new(Box::new(pretend)).unwrap();
        checker.ask(&secret("crash")).unwrap();
        assert_eq!(wait(&mut checker).last(), Some(&Reply::Gone));
        assert!(checker.fd().is_none());
        checker.ask(&secret("right")).unwrap();
        assert_eq!(wait(&mut checker).last(), Some(&Reply::Yes));
    }

    #[test]
    fn it_does_not_start_with_something_else() {
        let other = |greeting: &'static str| -> Start {
            Box::new(move || {
                let (own, mut other) = UnixStream::pair()?;
                other.write_all(greeting.as_bytes())?;
                Ok(own)
            })
        };
        assert!(Checker::new(other("yes\nyes\n")).is_err());
        assert!(Checker::new(other("")).is_err());
        assert!(Checker::new(Box::new(|| Err(io::Error::other("no")))).is_err());
    }

    #[test]
    fn nonsense_does_not_unlock() {
        for line in ["", "YES", "yes ", " yes", "yesno", "say", "ready"] {
            assert_eq!(understand(line), None, "{line:?}");
        }
        assert_eq!(understand("say yes"), Some(Reply::Say("yes".into())));
    }
}

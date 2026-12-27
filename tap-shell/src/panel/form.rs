//! What there is to type in on a page of the panel.

use std::path::PathBuf;

use super::{
    pages::{Button, Page},
    plan::{Act, Plan},
};
use crate::{
    finder::Key,
    radios::{
        account::{Account, Check, Method},
        bluetooth::Need,
        Network, Secret,
    },
};

/// Nobody has a longer password.
const LONGEST: usize = 128;
/// The name of a network cannot have more bytes.
const LONGEST_NAME: usize = 32;

/// Something to type in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blank {
    Password,
    /// Of a SIM card.
    Pin,
    /// For a device: a number of six digits at most, or whatever it wants.
    Number,
    Code,
    /// Of a hidden network.
    Name,
    User,
    /// The name of the server that checks who someone is.
    Server,
}

impl Blank {
    /// It shows as dots.
    pub fn is_secret(self) -> bool {
        matches!(self, Self::Password | Self::Pin)
    }
}

/// How to check the server of a network, without its name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CheckBy {
    #[default]
    System,
    File(PathBuf),
    Nothing,
}

/// What was typed and chosen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Form {
    /// In the order of `Plan::blanks`.
    pub texts: [Secret; 3],
    /// The one that gets the keys.
    pub focus: usize,
    /// Secrets can be read.
    pub is_shown: bool,
    pub(super) check: CheckBy,
    pub(super) method: Method,
}

/// What was typed for this network.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Attempt {
    network: u32,
    form: Form,
}

impl Plan {
    /// What there is to type in now.
    pub fn blanks(&self) -> &'static [Blank] {
        match self.page() {
            Page::Password(_) => &[Blank::Password],
            Page::Pin(_) => &[Blank::Pin],
            Page::Hidden => &[Blank::Name],
            // Without a check, the name of the server means nothing.
            Page::Account(network) if network.known || self.form.check == CheckBy::Nothing => {
                &[Blank::User, Blank::Password]
            }
            Page::Account(_) => &[Blank::User, Blank::Password, Blank::Server],
            Page::Question(question) => match question.need {
                Need::Number => &[Blank::Number],
                Need::Pin => &[Blank::Code],
                _ => &[],
            },
            _ => &[],
        }
    }

    /// Whether there is something to type in.
    pub fn types(&self) -> bool {
        !self.blanks().is_empty()
    }

    fn typed(&self, index: usize) -> &str {
        &self.form.texts[index].0
    }

    /// The name of the server, which often is the end of that of the user.
    fn server(&self) -> &str {
        let typed = self.typed(2).trim();
        match (&self.form.check, self.typed(0).rsplit_once('@')) {
            (CheckBy::System, Some((_, end))) if typed.is_empty() => end.trim(),
            _ => typed,
        }
    }

    /// What an empty field says.
    pub fn hint(&self, blank: Blank) -> String {
        match blank {
            Blank::User => "User name".into(),
            Blank::Password if self.blanks().len() > 1 => "Password".into(),
            Blank::Name => "Name".into(),
            Blank::Server if !self.server().is_empty() => format!("Server: {}", self.server()),
            Blank::Server if self.form.check == CheckBy::System => {
                "Server, such as example.edu".into()
            }
            Blank::Server => "Name of the server, if you know it".into(),
            _ => String::new(),
        }
    }

    /// Whether what was typed there can be right.
    fn is_filled(&self, index: usize, blank: Blank) -> bool {
        let text = self.typed(index);
        match blank {
            Blank::Password => match self.page() {
                Page::Password(network) => network.lock.accepts(text),
                _ => !text.is_empty(),
            },
            Blank::Pin => {
                (4..=8).contains(&text.len()) && text.bytes().all(|digit| digit.is_ascii_digit())
            }
            Blank::Number => text.parse::<u32>().is_ok_and(|number| number < 1_000_000),
            Blank::Code => (1..=16).contains(&text.len()),
            Blank::Name => (1..=LONGEST_NAME).contains(&text.len()),
            Blank::User => !text.trim().is_empty(),
            Blank::Server => self.form.check != CheckBy::System || !self.server().is_empty(),
        }
    }

    /// The first field that still needs something.
    fn missing(&self) -> Option<usize> {
        let mut blanks = self.blanks().iter().enumerate();
        blanks
            .find(|(index, blank)| !self.is_filled(*index, **blank))
            .map(|(index, _)| index)
    }

    /// Whether everything that was typed can be right.
    pub fn is_complete(&self) -> bool {
        self.missing().is_none()
    }

    /// The form for this network, with what did not work the last time.
    pub(super) fn open_account(&mut self, network: Network) {
        let before = self.attempt.take_if(|before| before.network == network.id);
        let user = network.user.clone();
        self.open(Page::Account(network));
        match before {
            Some(before) => self.form = before.form,
            None => self.form.texts[0] = Secret(user),
        }
    }

    /// What was typed for this network. It is kept until it is clear whether it works.
    pub(super) fn take_account(&mut self, network: u32) -> Account {
        let server = self.server().to_string();
        let form = std::mem::take(&mut self.form);
        let account = Account {
            user: form.texts[0].0.trim().into(),
            password: form.texts[1].clone(),
            check: match form.check.clone() {
                CheckBy::System => Check::System { server },
                CheckBy::File(path) => Check::File { path, server },
                CheckBy::Nothing => Check::Never,
            },
            method: form.method,
        };
        self.attempt = Some(Attempt { network, form });
        account
    }

    pub fn key(&mut self, key: Key) -> Vec<Act> {
        let last = match self.blanks().len() {
            0 => return Vec::new(),
            count => count - 1,
        };
        let focus = self.form.focus.min(last);
        let text = &mut self.form.texts[focus].0;
        match key {
            Key::Text(new) if text.len() + new.len() <= LONGEST => text.push_str(&new),
            Key::Back => {
                text.pop();
            }
            Key::BackWord => text.clear(),
            Key::Enter => match self.missing() {
                Some(missing) => self.form.focus = missing,
                None => return self.press(Button::Yes),
            },
            Key::Right | Key::Down => self.form.focus = (focus + 1).min(last),
            Key::Left | Key::Up => self.form.focus = focus.saturating_sub(1),
            Key::Escape => return self.back(),
            _ => return Vec::new(),
        }
        vec![Act::Redraw]
    }
}

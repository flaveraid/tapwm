//! Networks that want to know who someone is, as those of companies and universities do. This is
//! WPA Enterprise, which is also called 802.1X.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

use zbus::zvariant::Value;

use super::Secret;

/// This part of the settings of a network.
pub(super) const SECTION: &str = "802-1x";
/// Certificates are far smaller.
const LARGEST: u64 = 1 << 20;
/// So many files are enough to choose from.
const MOST: usize = 20;

/// Who someone is, and how to tell the network.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Account {
    pub user: String,
    pub password: Secret,
    pub check: Check,
    pub method: Method,
}

/// How to find out whether a network is what it says, before it gets the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// Its server has a certificate that this computer trusts, for this name or one that ends
    /// with it. Everyone can get such a certificate, so it means nothing without the name.
    System { server: String },
    /// Its server has a certificate from the authority in this file. The name can be empty.
    File { path: PathBuf, server: String },
    /// Not at all.
    Never,
}

impl Default for Check {
    fn default() -> Self {
        Self::System {
            server: String::new(),
        }
    }
}

/// How the password gets there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    /// MSCHAPv2, in PEAP or TTLS.
    #[default]
    Usual,
    /// As it is, in TTLS.
    Plain,
}

impl Account {
    /// What NetworkManager has to know.
    pub(super) fn settings(&self) -> io::Result<HashMap<&'static str, Value<'_>>> {
        let (outer, inner) = match self.method {
            Method::Usual => (vec!["peap", "ttls"], "mschapv2"),
            Method::Plain => (vec!["ttls"], "pap"),
        };
        let mut settings: HashMap<_, Value> = [
            ("eap", outer.into()),
            ("phase2-auth", inner.into()),
            ("identity", self.user.as_str().into()),
            ("password", self.password.0.as_str().into()),
        ]
        .into();
        let server = match &self.check {
            Check::System { server } => {
                settings.insert("system-ca-certs", true.into());
                server
            }
            Check::File { path, server } => {
                settings.insert("ca-cert", certificate(path)?.into());
                server
            }
            Check::Never => return Ok(settings),
        };
        if !server.is_empty() {
            settings.insert("domain-suffix-match", server.as_str().into());
        }
        Ok(settings)
    }
}

/// Read a certificate. NetworkManager cannot do that everywhere, so it gets what is in the file.
fn certificate(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(LARGEST).read_to_end(&mut bytes)?;
    let is_text = bytes
        .windows(BEGIN.len())
        .any(|part| part == BEGIN.as_bytes());
    // Otherwise it is one sequence in DER.
    if is_text || bytes.starts_with(&[0x30, 0x82]) {
        Ok(bytes)
    } else {
        Err(io::Error::new(ErrorKind::InvalidData, "no certificate"))
    }
}

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";

/// The certificates in a folder, by name.
pub fn certificates(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let paths = files.map(|file| file.path()).filter(|path| {
        let ending = path.extension().and_then(|ending| ending.to_str());
        let ending = ending.unwrap_or_default().to_ascii_lowercase();
        ["pem", "crt", "cer", "der"].contains(&ending.as_str()) && path.is_file()
    });
    let mut paths: Vec<_> = paths.filter(|path| certificate(path).is_ok()).collect();
    paths.sort();
    paths.truncate(MOST);
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_certificates_are_offered() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| fs::write(dir.path().join(name), bytes).unwrap();
        write("b.PEM", format!("Subject: x\n{BEGIN}\nAA==").as_bytes());
        write("a.der", &[0x30, 0x82, 1, 2]);
        write("key.pem", b"-----BEGIN PRIVATE KEY-----");
        write("letter.txt", BEGIN.as_bytes());
        let found = certificates(dir.path());
        assert_eq!(found, ["a.der", "b.PEM"].map(|name| dir.path().join(name)));
        assert!(certificates(Path::new("/nowhere")).is_empty());
    }

    #[test]
    fn servers_are_checked_unless_nobody_wants_that() {
        let server = String::from("example.edu");
        let mut account = Account {
            check: Check::System { server },
            ..Account::default()
        };
        let settings = account.settings().unwrap();
        assert_eq!(settings["system-ca-certs"], Value::from(true));
        assert_eq!(settings["domain-suffix-match"], Value::from("example.edu"));
        account.check = Check::Never;
        let settings = account.settings().unwrap();
        assert!(!settings.contains_key("system-ca-certs"));
        // Without the file there is no check, so it must not go on.
        account.check = Check::File {
            path: "/nowhere".into(),
            server: String::new(),
        };
        assert!(account.settings().is_err());
    }
}

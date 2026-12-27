//! Finds out which windows belong to the app that has a tray icon.
//!
//! Nothing says so directly. The process helps with most apps, as long as the same one has
//! the window and the icon. Those from Flatpak talk to D-Bus through another process, but
//! that one runs in a sandbox that has the name of the app. The rest is left to names, which
//! only count when they are the same.

use std::{fs, io::Read, path::Path};

/// Names of tray icons that say nothing about the app.
const GENERIC: [&str; 2] = ["chrome_status_icon", "tray"];
/// `.flatpak-info` is not longer than this.
const LARGEST: u64 = 64 * 1024;

/// Who a tray icon belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Owner {
    /// What the app calls its icon.
    pub id: String,
    pub process: Option<u32>,
    /// The program that it runs.
    pub program: Option<String>,
    /// The name of its Flatpak.
    pub sandbox: Option<String>,
}

impl Owner {
    pub(crate) fn of(process: u32) -> Self {
        let dir = Path::new("/proc").join(process.to_string());
        let program = fs::read_link(dir.join("exe")).ok();
        let program = program.and_then(|path| Some(path.file_name()?.to_str()?.to_string()));
        let mut about = String::new();
        let sandbox = fs::File::open(dir.join("root/.flatpak-info"))
            .and_then(|file| file.take(LARGEST).read_to_string(&mut about))
            .ok()
            .and_then(|_| flatpak_name(&about));
        Self {
            id: String::new(),
            process: Some(process),
            program,
            sandbox,
        }
    }

    /// What the app goes by. It is the same each time that it runs.
    pub fn name(&self) -> &str {
        let names = [
            self.sandbox.as_deref(),
            self.own_id(),
            self.program.as_deref(),
        ];
        names.into_iter().flatten().next().unwrap_or_default()
    }

    /// The name of its icon, if that says something about the app.
    fn own_id(&self) -> Option<&str> {
        let is_generic = GENERIC.iter().any(|name| self.id.starts_with(name));
        Some(self.id.as_str()).filter(|id| !id.is_empty() && !is_generic)
    }

    /// Whether a window with this app ID, of this process, is from the same app.
    pub fn has_window(&self, app_id: &str, process: Option<u32>) -> bool {
        if process.is_some() && process == self.process {
            return true;
        }
        if app_id.is_empty() {
            return false;
        }
        if let Some(sandbox) = &self.sandbox {
            return sandbox.eq_ignore_ascii_case(app_id);
        }
        self.own_id()
            .into_iter()
            .chain(self.program.as_deref())
            .any(|name| is_same(name, app_id))
    }
}

/// `org.example.Chat` and `chat` are the same app, but not `org.example.Chat` and
/// `com.other.Chat`.
fn is_same(a: &str, b: &str) -> bool {
    let last = |name: &str| name.rsplit('.').next().unwrap_or_default().to_lowercase();
    let is_long = |name: &str| name.contains('.');
    if is_long(a) && is_long(b) {
        a.eq_ignore_ascii_case(b)
    } else {
        last(a) == last(b)
    }
}

fn flatpak_name(about: &str) -> Option<String> {
    let (_, application) = about.split_once("[Application]\n")?;
    let own = application
        .lines()
        .take_while(|line| !line.starts_with('['));
    let name = own.filter_map(|line| line.strip_prefix("name=")).next()?;
    Some(name.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(id: &str, process: u32, sandbox: Option<&str>) -> Owner {
        Owner {
            id: id.into(),
            process: Some(process),
            program: None,
            sandbox: sandbox.map(Into::into),
        }
    }

    #[test]
    fn the_same_process_is_the_same_app() {
        let electron = owner("chrome_status_icon_1", 7, None);
        assert!(electron.has_window("Signal", Some(7)));
        assert!(!electron.has_window("Signal", Some(8)));
        assert!(!electron.has_window("chrome_status_icon_1", None));
    }

    #[test]
    fn names_have_to_be_the_same() {
        let steam = owner("steam", 7, None);
        assert!(steam.has_window("steam", Some(8)));
        assert!(steam.has_window("com.valvesoftware.Steam", None));
        assert!(!steam.has_window("steam_app_1234", None));
        assert!(!steam.has_window("", None));
        let long = owner("org.example.Chat", 7, None);
        assert!(long.has_window("org.example.chat", None));
        assert!(!long.has_window("com.other.Chat", None));
        assert!(!owner("", 7, None).has_window("", None));
    }

    #[test]
    fn a_program_can_give_the_name() {
        let mut client = owner("Nextcloud sync 1", 7, None);
        client.program = Some("nextcloud".into());
        assert!(client.has_window("Nextcloud", None));
    }

    #[test]
    fn a_flatpak_goes_by_its_name_only() {
        let about = "[Application]\nname=org.signal.Signal\nruntime=x\n\n[Instance]\nname=no\n";
        assert_eq!(flatpak_name(about).as_deref(), Some("org.signal.Signal"));
        assert_eq!(flatpak_name("[Instance]\nname=no\n"), None);
        let signal = owner("tray", 7, Some("org.signal.Signal"));
        assert!(signal.has_window("org.signal.Signal", Some(8)));
        assert!(!owner("firefox", 7, Some("org.bad.App")).has_window("firefox", None));
    }

    #[test]
    fn a_process_is_looked_up() {
        let own = Owner::of(std::process::id());
        assert!(own.program.is_some());
        assert_eq!(own.sandbox, None);
        assert_eq!(Owner::of(u32::MAX).program, None);
    }
}

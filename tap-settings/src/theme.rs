//! Colors from the wallpaper, which matugen works out.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::files::{Files, Which};

fn template(which: Which) -> &'static str {
    match which {
        Which::Tapwm => include_str!("../assets/matugen/tapwm.toml"),
        Which::Shell => tapui::config::MATUGEN,
        Which::Keyboard => include_str!("../assets/matugen/tapboard.toml"),
    }
}

/// Whether the first word of a command is a program that is installed.
pub fn is_installed(command: &str) -> bool {
    let Some(program) = command.split_whitespace().next() else {
        return false;
    };
    let path = env::var_os("PATH").unwrap_or_default();
    // tapwm finds programs in its own directory as well, which usually is the same as this one.
    let own = env::current_exe().ok();
    let own = own.as_deref().and_then(Path::parent).map(PathBuf::from);
    // For a name with a `/`, this ignores the directory if it is a whole path.
    let mut dirs = env::split_paths(&path).chain(own);
    dirs.any(|dir| dir.join(program).is_file())
}

/// Have the colors made from a picture. This takes a moment. `base` is the directory with
/// the settings of all programs.
pub fn make(picture: &Path, light: bool, base: &Path) -> Result<(), String> {
    let fail = |err: std::io::Error| format!("Could not run matugen: {err}");
    let runtime = tapdraw::runtime_dir().unwrap_or_else(env::temp_dir);
    let dir = tempfile::tempdir_in(&runtime).map_err(fail)?;
    run(picture, light, base, dir.path())
}

fn run(picture: &Path, light: bool, base: &Path, dir: &Path) -> Result<(), String> {
    let fail = |err: std::io::Error| format!("Could not run matugen: {err}");
    let mut settings = toml_edit::DocumentMut::new();
    settings["config"] = toml_edit::table();
    settings["templates"] = toml_edit::table();
    for which in Which::ALL {
        let name = which.name();
        let own = dir.join(format!("{name}.toml"));
        fs::write(&own, template(which)).map_err(fail)?;
        let goes_to = base.join(name).join("colors.toml");
        fs::create_dir_all(base.join(name)).map_err(fail)?;
        let mut table = toml_edit::Table::new();
        table["input_path"] = toml_edit::value(own.to_string_lossy().as_ref());
        table["output_path"] = toml_edit::value(goes_to.to_string_lossy().as_ref());
        settings["templates"][name] = toml_edit::Item::Table(table);
    }
    let config = dir.join("config.toml");
    fs::write(&config, settings.to_string()).map_err(fail)?;
    let mode = if light { "light" } else { "dark" };
    let mut problem = String::new();
    // Newer versions ask which color to use if there are several, unless they are told. Older
    // ones do not know that option.
    for prefer in [&["--prefer", "saturation"][..], &[]] {
        let output = Command::new("matugen")
            .arg("image")
            .args(["--mode", mode, "--config"])
            .arg(&config)
            .args(prefer)
            .arg("--")
            .arg(picture)
            .stdin(Stdio::null())
            .output()
            .map_err(fail)?;
        if output.status.success() {
            return Ok(());
        }
        problem = String::from_utf8_lossy(&output.stderr).into_owned();
    }
    let line = problem.lines().map(str::trim).find(|line| !line.is_empty());
    Err(format!("matugen: {}", line.unwrap_or("it failed")))
}

/// Go back to the colors in the settings. The files of matugen stay, under another name.
pub fn put_away(files: &Files) -> Result<(), String> {
    for which in Which::ALL {
        let path = files.dir(which).join("colors.toml");
        if path.exists() {
            fs::rename(&path, path.with_extension("toml.off"))
                .map_err(|err| format!("{}: {err}", path.display()))?;
        }
    }
    Ok(())
}

/// Tell apps whether to be dark or light via gsettings.
pub fn tell_apps(light: bool) -> Result<(), String> {
    let scheme = if light { "prefer-light" } else { "prefer-dark" };
    let nothing = Stdio::null;
    let status = Command::new("gsettings")
        .args(["set", "org.gnome.desktop.interface", "color-scheme", scheme])
        .stdin(nothing())
        .stdout(nothing())
        .stderr(nothing())
        .status()
        .map_err(|err| format!("Could not change desktop theme: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not change desktop theme: gsettings failed.".into())
    }
}

//! Applications that start with the session (XDG autostart).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::applications::Software;
use crate::command;
use crate::desktop_entry::{DesktopEntry, with_values};
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::shortcuts::write_atomically;
use crate::trash;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartEntry {
    pub file_name: String,
    pub entry: DesktopEntry,
    pub is_enabled: bool,
    /// Installed for all users; switching it off creates an own entry that hides it.
    pub is_system_entry: bool,
}

/// All entries for the running desktop. An entry of the user replaces the system entry
/// with the same file name.
pub fn list(environment: &Environment, language: &str) -> Vec<AutostartEntry> {
    let mut entries: BTreeMap<String, AutostartEntry> = BTreeMap::new();
    let user_directory = user_directory(environment);
    let system_directories = environment.config_directories.iter().rev().map(|path| path.join("autostart"));
    // The most important directory comes last and overwrites the others.
    for directory in system_directories.chain([user_directory.clone()]) {
        let Ok(children) = fs::read_dir(&directory) else { continue };
        for path in children.flatten().map(|child| child.path()) {
            let file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !file_name.ends_with(".desktop") {
                continue;
            }
            let Ok(entry) = DesktopEntry::read(&path, language) else { continue };
            entries.insert(
                file_name.clone(),
                AutostartEntry {
                    file_name,
                    is_enabled: !entry.hidden && !entry.autostart_disabled,
                    is_system_entry: directory != user_directory,
                    entry,
                },
            );
        }
    }
    entries.into_values().filter(|autostart| autostart.entry.is_for_desktop(&environment.desktops)).collect()
}

/// Switches an entry on or off without deleting it.
pub fn set_enabled(environment: &Environment, autostart: &AutostartEntry, is_enabled: bool) -> Result<()> {
    let source = &autostart.entry.path;
    let text = fs::read_to_string(source).map_err(|error| Error::io(source, &error))?;
    let hidden = if is_enabled { "false" } else { "true" };
    let mut values = vec![("Hidden", hidden)];
    if is_enabled && autostart.entry.autostart_disabled {
        values.push(("X-GNOME-Autostart-enabled", "true"));
    }
    write_atomically(&user_directory(environment).join(&autostart.file_name), &with_values(&text, &values))
}

/// Starts installed software together with the session.
pub fn add(environment: &Environment, software: &Software) -> Result<()> {
    let entry = software.entry.as_ref().ok_or(Error::Refused(Refusal::EmptyCommand))?;
    let text = fs::read_to_string(&entry.path).map_err(|error| Error::io(&entry.path, &error))?;
    let file_name = entry.path.file_name().unwrap_or_default();
    write_atomically(
        &user_directory(environment).join(file_name),
        &with_values(&text, &[("Hidden", "false")]),
    )
}

/// Moves an entry of the user to the trash.
pub fn remove(environment: &Environment, autostart: &AutostartEntry) -> Result<()> {
    let path = user_directory(environment).join(&autostart.file_name);
    trash::move_to_trash(environment, &path)
}

/// Window managers do not start these entries themselves; a session manager such as uwsm
/// does it through this systemd target.
pub fn is_supported(environment: &Environment) -> bool {
    const DESKTOPS: [&str; 9] =
        ["gnome", "kde", "xfce", "cinnamon", "mate", "lxqt", "budgie", "pantheon", "cosmic"];
    environment
        .desktops
        .iter()
        .any(|desktop| DESKTOPS.iter().any(|known| desktop.to_lowercase().contains(known)))
        || command::run("systemctl", &["--user", "is-active", "xdg-desktop-autostart.target"]).is_ok()
}

fn user_directory(environment: &Environment) -> PathBuf {
    environment.config_home.join("autostart")
}

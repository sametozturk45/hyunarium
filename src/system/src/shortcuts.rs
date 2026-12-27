//! Changing the application menu. Files of packages are never edited: the user gets an own
//! entry with the same id, which the desktop prefers.

use std::fs;
use std::path::{Path, PathBuf};

use crate::applications::{Origin, Software};
use crate::command;
use crate::desktop_entry::{DesktopEntry, quote_argument, split_command, with_values};
use crate::environment::{Environment, is_executable};
use crate::error::{Error, Refusal, Result};
use crate::steam;
use crate::trash;

/// Marks entries that only exist to change an entry of a package.
const OVERRIDE_KEY: &str = "X-Hyunarium-Override";

/// The fields of the shortcut form.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shortcut {
    pub name: String,
    /// Program with arguments, or just the path of a program.
    pub command: String,
    pub comment: String,
    /// Icon name or path of an image.
    pub icon: String,
    /// Menu category such as `Game`; empty for none.
    pub category: String,
    pub runs_in_terminal: bool,
}

impl Shortcut {
    /// Fills the form from installed software.
    pub fn from_software(software: &Software) -> Self {
        match &software.entry {
            Some(entry) => Self {
                name: entry.name.clone(),
                command: entry.exec.clone(),
                comment: entry.comment.clone(),
                icon: entry.icon.clone().unwrap_or_default(),
                category: main_category(entry),
                runs_in_terminal: entry.terminal,
            },
            // Steam itself starts its games.
            None if matches!(software.origin, Origin::Steam { .. }) => Self {
                name: software.name.clone(),
                command: match &software.origin {
                    Origin::Steam { application_id } => {
                        format!("steam {}", steam::start_address(application_id))
                    }
                    Origin::Package { .. } | Origin::Local => String::new(),
                },
                comment: String::new(),
                icon: software.icon.as_ref().map(|path| path.display().to_string()).unwrap_or_default(),
                category: "Game".to_owned(),
                runs_in_terminal: false,
            },
            None => {
                let package_name = software.package().map_or(software.name.as_str(), |(_, name)| name);
                let program = crate::identity::without_package_suffix(package_name);
                Self {
                    name: software.name.clone(),
                    command: program.to_owned(),
                    comment: software.summary.clone(),
                    icon: software.icon.as_ref().map(|path| path.display().to_string()).unwrap_or_default(),
                    category: String::new(),
                    // Packages without a menu entry are nearly always command line tools.
                    runs_in_terminal: true,
                }
            }
        }
    }
}

/// Main categories of the menu specification.
pub const CATEGORIES: [&str; 11] = [
    "AudioVideo",
    "Development",
    "Education",
    "Game",
    "Graphics",
    "Network",
    "Office",
    "Science",
    "Settings",
    "System",
    "Utility",
];

fn main_category(entry: &DesktopEntry) -> String {
    entry
        .categories
        .iter()
        .find(|category| CATEGORIES.contains(&category.as_str()))
        .cloned()
        .unwrap_or_default()
}

/// Adds a new entry to the application menu and returns its path.
pub fn create(environment: &Environment, shortcut: &Shortcut) -> Result<PathBuf> {
    let values = validated_values(environment, shortcut)?;
    let mut pairs = as_pairs(&values);
    pairs.retain(|(_, value)| !value.is_empty());
    let mut text = with_values("[Desktop Entry]\nType=Application\n", &pairs);
    if !shortcut.category.is_empty() {
        text = with_values(&text, &[("Categories", &format!("{};", shortcut.category))]);
    }

    let directory = environment.user_applications_directory();
    let base_name = file_name_for(&shortcut.name);
    let path = (1..)
        .map(|number| match number {
            1 => directory.join(format!("{base_name}.desktop")),
            _ => directory.join(format!("{base_name}-{number}.desktop")),
        })
        // Also avoid ids of system entries, which the new entry would replace.
        .find(|path| {
            let file_name = path.file_name().unwrap_or_default();
            !path.exists()
                && !environment
                    .data_directories
                    .iter()
                    .any(|data| data.join("applications").join(file_name).exists())
        })
        .unwrap_or_else(|| directory.join("hyunarium-shortcut.desktop"));
    write_entry(environment, &path, &text)?;
    Ok(path)
}

/// Changes the menu entry of installed software.
pub fn edit(environment: &Environment, software: &Software, shortcut: &Shortcut) -> Result<()> {
    let values = validated_values(environment, shortcut)?;
    let (path, text) = editable_entry(environment, software)?;
    // Translated names would win over the new ones.
    let text: String = text
        .lines()
        .filter(|line| !line.starts_with("Name[") && !line.starts_with("Comment["))
        .map(|line| format!("{line}\n"))
        .collect();
    let mut text = with_values(&text, &as_pairs(&values));
    if let Some(entry) = &software.entry
        && main_category(entry) != shortcut.category
    {
        text = with_values(&text, &[("Categories", &format!("{};", shortcut.category))]);
    }
    write_entry(environment, &path, &text)
}

/// Shows or hides software in the application menu.
pub fn set_visible(environment: &Environment, software: &Software, is_visible: bool) -> Result<()> {
    let (path, text) = editable_entry(environment, software)?;

    // Going back to what the package ships: simply drop our own copy again.
    let is_untouched_override = is_override(&text) && software.has_user_entry();
    if is_untouched_override && let Some(system_path) = &software.system_entry_path {
        let system_text = fs::read_to_string(system_path).map_err(|error| Error::io(system_path, &error))?;
        let system_entry = DesktopEntry::parse(&system_text, "");
        let is_system_visible = !system_entry.no_display && !system_entry.hidden;
        if is_system_visible == is_visible && is_same_except_visibility(&text, &system_text) {
            fs::remove_file(&path).map_err(|error| Error::io(&path, &error))?;
            refresh_menu(environment);
            return Ok(());
        }
    }

    let mut values = vec![("NoDisplay", if is_visible { "false" } else { "true" })];
    if is_visible && let Some(entry) = &software.entry {
        if entry.hidden {
            values.push(("Hidden", "false"));
        }
        if !entry.is_for_desktop(&environment.desktops) {
            values.extend([("OnlyShowIn", ""), ("NotShowIn", "")]);
        }
    }
    write_entry(environment, &path, &with_values(&text, &values))
}

/// Removes a menu entry of the user; it can be restored from the trash.
pub fn remove(environment: &Environment, software: &Software) -> Result<()> {
    if let Some(entry) = software.entry.as_ref().filter(|_| software.has_user_entry()) {
        trash::move_to_trash(environment, &entry.path)?;
        refresh_menu(environment);
    }
    Ok(())
}

/// Path and text of the entry of the user, starting from the system entry if there is none.
fn editable_entry(environment: &Environment, software: &Software) -> Result<(PathBuf, String)> {
    let Some((entry, entry_id)) = software.entry.as_ref().zip(software.entry_id.as_ref()) else {
        return Err(Error::Refused(Refusal::EmptyName));
    };
    let text = fs::read_to_string(&entry.path).map_err(|error| Error::io(&entry.path, &error))?;
    if software.has_user_entry() {
        Ok((entry.path.clone(), text))
    } else {
        let path = environment.user_applications_directory().join(entry_id);
        Ok((path, with_values(&text, &[(OVERRIDE_KEY, "true")])))
    }
}

fn is_override(text: &str) -> bool {
    text.lines().any(|line| line.trim() == format!("{OVERRIDE_KEY}=true"))
}

fn is_same_except_visibility(text: &str, system_text: &str) -> bool {
    let relevant_lines = |text: &str| -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|line| {
                !line.is_empty()
                    && ![OVERRIDE_KEY, "NoDisplay=", "Hidden=", "OnlyShowIn=", "NotShowIn="]
                        .iter()
                        .any(|prefix| line.starts_with(prefix))
            })
            .map(str::to_owned)
            .collect()
    };
    relevant_lines(text) == relevant_lines(system_text)
}

fn as_pairs<'a>(values: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    values.iter().map(|(key, value)| (*key, value.as_str())).collect()
}

fn validated_values(environment: &Environment, shortcut: &Shortcut) -> Result<Vec<(&'static str, String)>> {
    let name = shortcut.name.trim();
    if name.is_empty() {
        return Err(Error::Refused(Refusal::EmptyName));
    }
    Ok(vec![
        ("Name", name.to_owned()),
        ("Comment", shortcut.comment.trim().to_owned()),
        ("Exec", checked_command(environment, shortcut.command.trim())?),
        ("Icon", shortcut.icon.trim().to_owned()),
        ("Terminal", shortcut.runs_in_terminal.to_string()),
    ])
}

/// Makes sure the command can start. A plain path with spaces gets its quotes here.
fn checked_command(environment: &Environment, command: &str) -> Result<String> {
    if command.is_empty() {
        return Err(Error::Refused(Refusal::EmptyCommand));
    }
    let whole_path = Path::new(command);
    if whole_path.is_absolute() && whole_path.is_file() {
        make_app_image_executable(whole_path)?;
        if is_executable(whole_path) {
            return Ok(quote_argument(command));
        }
        return Err(Error::Refused(Refusal::NotExecutable(command.to_owned())));
    }
    let program = split_command(command).into_iter().next().unwrap_or_default();
    match environment.find_executable(&program) {
        Some(_) => Ok(command.to_owned()),
        None => Err(Error::Refused(Refusal::NotExecutable(program))),
    }
}

/// Browsers download AppImages without the executable permission.
fn make_app_image_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let is_app_image = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("appimage"));
    if !is_app_image || is_executable(path) {
        return Ok(());
    }
    let metadata = path.metadata().map_err(|error| Error::io(path, &error))?;
    let mut permissions = metadata.permissions();
    permissions.set_mode(permissions.mode() | 0o100);
    fs::set_permissions(path, permissions).map_err(|error| Error::io(path, &error))
}

fn file_name_for(name: &str) -> String {
    let words: Vec<String> = name
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() { "hyunarium-shortcut".to_owned() } else { words.join("-") }
}

fn write_entry(environment: &Environment, path: &Path, text: &str) -> Result<()> {
    write_atomically(path, text)?;
    refresh_menu(environment);
    Ok(())
}

/// Writes next to the target and renames, so a crash never leaves half a file.
pub(crate) fn write_atomically(path: &Path, text: &str) -> Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).map_err(|error| Error::io(directory, &error))?;
    }
    let temporary_path = path.with_extension("hyunarium-new");
    fs::write(&temporary_path, text)
        .and_then(|()| fs::rename(&temporary_path, path))
        .map_err(|error| Error::io(path, &error))
}

/// Optional: only updates the cache of file associations.
fn refresh_menu(environment: &Environment) {
    let directory = environment.user_applications_directory();
    let _ = command::run_lenient("update-desktop-database", &["-q", &directory.to_string_lossy()]);
}

//! Deleting user files, always behind the same safety check.

use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::identity::is_protected_name;

/// Refuses every path that is not clearly the data of one application: the path has to be
/// inside a data folder of the user, never such a folder itself or a shared system folder.
pub fn ensure_deletable(environment: &Environment, path: &Path) -> Result<()> {
    let refuse = || Err(Error::Refused(Refusal::ProtectedPath(path.to_owned())));
    let is_normalized = path.is_absolute()
        && path.components().all(|component| matches!(component, Component::RootDir | Component::Normal(_)));
    if !is_normalized {
        return refuse();
    }
    // A symbolic link in the middle of the path would lead somewhere else.
    if let Some(parent) = path.parent()
        && fs::canonicalize(parent).ok()
            != fs::canonicalize(&environment.home).ok().and_then(|home| {
                parent.strip_prefix(&environment.home).ok().map(|relative| join_relative(&home, relative))
            })
    {
        return refuse();
    }

    let roots = [
        environment.config_home.clone(),
        environment.data_home.clone(),
        environment.cache_home.clone(),
        environment.state_home.clone(),
        environment.home.join(".var/app"),
    ];
    // The roots contain each other's parents (`~/.local`), so an ancestor is never deletable.
    if roots.iter().any(|root| root.starts_with(path)) {
        return refuse();
    }

    let first_name_inside = |root: &PathBuf| {
        path.strip_prefix(root)
            .ok()?
            .components()
            .next()
            .map(|name| name.as_os_str().to_string_lossy().into_owned())
    };
    if let Some(name) = roots.iter().find_map(first_name_inside) {
        // Menu and autostart entries are single files inside a protected folder.
        let is_entry_folder =
            [environment.user_applications_directory(), environment.config_home.join("autostart")]
                .iter()
                .any(|folder| path.parent() == Some(folder));
        let is_menu_entry =
            is_entry_folder && path.extension().is_some_and(|extension| extension == "desktop");
        return if is_protected_name(&name) && !is_menu_entry { refuse() } else { Ok(()) };
    }

    // Outside the XDG folders only hidden folders directly in the home directory qualify.
    match path.strip_prefix(&environment.home).ok().and_then(Path::to_str) {
        Some(name) if name.starts_with('.') && !name.contains('/') && !is_protected_name(name) => Ok(()),
        _ => refuse(),
    }
}

/// `Path::join` with an empty path would add a trailing slash.
fn join_relative(base: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() { base.to_owned() } else { base.join(relative) }
}

/// Moves a file or folder to the trash, from where the user can restore it.
pub fn move_to_trash(environment: &Environment, path: &Path) -> Result<()> {
    ensure_deletable(environment, path)?;
    move_checked_path_to_trash(environment, path)
}

/// The caller has made sure that `path` may be deleted.
pub(crate) fn move_checked_path_to_trash(environment: &Environment, path: &Path) -> Result<()> {
    let trash_directory = environment.data_home.join("Trash");
    let files_directory = trash_directory.join("files");
    let information_directory = trash_directory.join("info");
    for directory in [&files_directory, &information_directory] {
        fs::create_dir_all(directory).map_err(|error| Error::io(directory, &error))?;
    }

    let original_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let information = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(&path.to_string_lossy()),
        local_timestamp()
    );

    for attempt in 1.. {
        let trashed_name =
            if attempt == 1 { original_name.clone() } else { format!("{original_name}.{attempt}") };
        let target = files_directory.join(&trashed_name);
        let information_path = information_directory.join(format!("{trashed_name}.trashinfo"));
        if fs::symlink_metadata(&target).is_ok() {
            continue;
        }
        // `create_new` reserves the name, as the trash specification asks for.
        let mut information_file = match fs::File::create_new(&information_path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(Error::io(&information_path, &error)),
        };
        let moved =
            information_file.write_all(information.as_bytes()).and_then(|()| fs::rename(path, &target));
        if let Err(error) = moved {
            let _ = fs::remove_file(&information_path);
            return Err(Error::io(path, &error));
        }
        break;
    }
    Ok(())
}

/// Deletes for good. Only meant for data that can be recreated, such as caches.
pub fn delete_permanently(environment: &Environment, path: &Path) -> Result<()> {
    ensure_deletable(environment, path)?;
    remove(path)
}

/// Deletes everything in the trash.
pub fn empty_trash(environment: &Environment) -> Result<()> {
    let trash_directory = environment.data_home.join("Trash");
    let mut first_error = None;
    for directory in ["files", "info", "expunged"].map(|name| trash_directory.join(name)) {
        let Ok(children) = fs::read_dir(&directory) else { continue };
        for child in children.flatten() {
            if let Err(error) = remove(&child.path()) {
                first_error.get_or_insert(error);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// `remove_dir_all` does not follow symbolic links.
fn remove(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).map_err(|error| Error::io(path, &error))?;
    let result = if metadata.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    result.map_err(|error| Error::io(path, &error))
}

fn percent_encode(path: &str) -> String {
    path.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The trash specification wants local time; `date` knows the time zone rules.
fn local_timestamp() -> String {
    crate::command::run("date", &["+%Y-%m-%dT%H:%M:%S"]).map(|text| text.trim().to_owned()).unwrap_or_else(
        |_| {
            let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
            format!("1970-01-01T00:00:{:02}", seconds % 60)
        },
    )
}

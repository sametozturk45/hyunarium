//! Backups and copies of Wine installations, and the Proton version a start script uses.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::command;
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::wine;

const BACKUP_DIRECTORY: &str = "Hyunarium Yedekleri";
const ARCHIVE_EXTENSION: &str = "tar.zst";
/// The variable umu-run reads the version from.
const RUNNER_VARIABLE: &str = "PROTONPATH";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineBackup {
    pub archive: PathBuf,
    /// Name of the installation when it was saved.
    pub name: String,
    pub original_path: PathBuf,
    pub bytes: u64,
    /// Seconds since the epoch.
    pub created_at: u64,
}

fn backup_directory(environment: &Environment) -> PathBuf {
    environment.home.join(BACKUP_DIRECTORY)
}

fn ensure_idle(path: &Path) -> Result<()> {
    if wine::is_in_use(path) { Err(Error::Refused(Refusal::InUse(path.to_owned()))) } else { Ok(()) }
}

/// Packs an installation into one compressed file. `created_at` becomes part of its name.
pub fn back_up(environment: &Environment, prefix: &Path, name: &str, created_at: u64) -> Result<WineBackup> {
    wine::ensure_removable(environment, prefix)?;
    // Files that change while they are read would damage the backup.
    ensure_idle(prefix)?;
    let directory = backup_directory(environment);
    fs::create_dir_all(&directory).map_err(|error| Error::io(&directory, &error))?;
    let file_name: String =
        name.chars().map(|character| if "/\0".contains(character) { '-' } else { character }).collect();
    let archive = directory.join(format!("{file_name} {created_at}.{ARCHIVE_EXTENSION}"));
    let partial = directory.join(format!(".{file_name} {created_at}.part"));
    let (Some(parent), Some(folder)) = (prefix.parent(), prefix.file_name()) else {
        return Err(Error::Refused(Refusal::ProtectedPath(prefix.to_owned())));
    };

    let packed = command::run(
        "tar",
        &[
            "--zstd",
            "--create",
            "--file",
            &partial.to_string_lossy(),
            "--directory",
            &parent.to_string_lossy(),
            "--",
            &folder.to_string_lossy(),
        ],
    );
    let information = json!({ "name": name, "path": prefix, "created_at": created_at });
    let result = packed.and_then(|_| {
        fs::write(information_path(&archive), format!("{information:#}\n"))
            .and_then(|()| fs::rename(&partial, &archive))
            .map_err(|error| Error::io(&archive, &error))
    });
    if let Err(error) = result {
        let _ = fs::remove_file(&partial);
        let _ = fs::remove_file(information_path(&archive));
        return Err(error);
    }
    let bytes = archive.metadata().map_or(0, |metadata| metadata.len());
    Ok(WineBackup { archive, name: name.to_owned(), original_path: prefix.to_owned(), bytes, created_at })
}

fn information_path(archive: &Path) -> PathBuf {
    archive.with_extension("json")
}

/// Newest first.
pub fn backups(environment: &Environment) -> Vec<WineBackup> {
    let Ok(files) = fs::read_dir(backup_directory(environment)) else { return Vec::new() };
    let mut backups: Vec<WineBackup> = files
        .flatten()
        .map(|file| file.path())
        .filter(|path| path.to_string_lossy().ends_with(ARCHIVE_EXTENSION))
        .filter_map(|archive| {
            let information = fs::read_to_string(information_path(&archive)).ok()?;
            let information: Value = serde_json::from_str(&information).ok()?;
            Some(WineBackup {
                name: information["name"].as_str()?.to_owned(),
                original_path: PathBuf::from(information["path"].as_str()?),
                created_at: information["created_at"].as_u64()?,
                bytes: archive.metadata().ok()?.len(),
                archive,
            })
        })
        .collect();
    backups.sort_by_key(|backup| std::cmp::Reverse(backup.created_at));
    backups
}

/// Puts a backup back in its place. What is there now goes to the trash, but only after the
/// archive was unpacked completely.
pub fn restore(environment: &Environment, backup: &WineBackup) -> Result<()> {
    let target = &backup.original_path;
    let refuse = || Error::Refused(Refusal::ProtectedPath(target.clone()));
    if !target.starts_with(&environment.home) || *target == environment.home {
        return Err(refuse());
    }
    let parent = target.parent().ok_or_else(refuse)?;
    let folder = target.file_name().ok_or_else(refuse)?;
    if target.exists() {
        wine::ensure_removable(environment, target)?;
        ensure_idle(target)?;
    }
    let staging = parent.join(format!(".{}.hyunarium-restore", folder.to_string_lossy()));
    if staging.exists() {
        // Left behind by an interrupted attempt of Hyunarium itself.
        fs::remove_dir_all(&staging).map_err(|error| Error::io(&staging, &error))?;
    }
    fs::create_dir_all(&staging).map_err(|error| Error::io(&staging, &error))?;
    let result = command::run(
        "tar",
        &[
            "--zstd",
            "--extract",
            "--file",
            &backup.archive.to_string_lossy(),
            "--directory",
            &staging.to_string_lossy(),
        ],
    )
    .and_then(|_| {
        let unpacked = staging.join(folder);
        if !unpacked.is_dir() {
            return Err(refuse());
        }
        if target.exists() {
            wine::move_to_trash(environment, target)?;
        }
        fs::rename(&unpacked, target).map_err(|error| Error::io(target, &error))
    });
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Copies an installation next to the original. File systems such as Btrfs share the data,
/// so the copy takes no space at first.
pub fn duplicate(environment: &Environment, prefix: &Path) -> Result<PathBuf> {
    wine::ensure_removable(environment, prefix)?;
    ensure_idle(prefix)?;
    let refuse = || Error::Refused(Refusal::ProtectedPath(prefix.to_owned()));
    let parent = prefix.parent().ok_or_else(refuse)?;
    let folder = prefix.file_name().ok_or_else(refuse)?.to_string_lossy();
    let target = (2..)
        .map(|number| parent.join(format!("{folder}-kopya{number}")))
        .find(|path| fs::symlink_metadata(path).is_err())
        .ok_or_else(refuse)?;
    let copied = command::run(
        "cp",
        &["--archive", "--reflink=auto", "--", &prefix.to_string_lossy(), &target.to_string_lossy()],
    );
    match copied {
        Ok(_) => Ok(target),
        Err(error) => {
            // Only what this function just created.
            let _ = fs::remove_dir_all(&target);
            Err(error)
        }
    }
}

/// The folder of the Proton version in a start script, as it is written there.
pub fn script_runner(script: &str) -> Option<&str> {
    let mut values = script.lines().filter_map(|line| runner_value(line).map(|(value, _)| value));
    let value = values.next()?;
    // With several versions it is not clear which one counts.
    values.next().is_none().then_some(value)
}

/// The value and its position in a line such as `export PROTONPATH="$HOME/..."`.
fn runner_value(line: &str) -> Option<(&str, usize)> {
    let assignment = line.trim_start();
    let assignment = assignment.strip_prefix("export ").unwrap_or(assignment).trim_start();
    let value = assignment.strip_prefix(RUNNER_VARIABLE)?.strip_prefix('=')?;
    let start = line.len() - value.len();
    let value = value.trim_end();
    let quoted = ['"', '\''].iter().find_map(|quote| {
        value
            .strip_prefix(*quote)
            .and_then(|rest| rest.split_once(*quote))
            .map(|(inner, _)| (inner, start + 1))
    });
    let unquoted = || {
        let end = value.find(char::is_whitespace).unwrap_or(value.len());
        (&value[..end], start)
    };
    Some(quoted.unwrap_or_else(unquoted)).filter(|(value, _)| !value.is_empty())
}

/// The script with another Proton version, or `None` when it names none or several.
pub fn with_script_runner(script: &str, runner: &str) -> Option<String> {
    script_runner(script)?;
    let mut changed = String::with_capacity(script.len());
    for line in script.split_inclusive('\n') {
        match runner_value(line) {
            Some((value, start)) => {
                let is_quoted = line[..start].ends_with(['"', '\'']);
                if !is_quoted && runner.contains(char::is_whitespace) {
                    return None;
                }
                changed.push_str(&line[..start]);
                changed.push_str(runner);
                changed.push_str(&line[start + value.len()..]);
            }
            None => changed.push_str(line),
        }
    }
    Some(changed)
}

/// Lets a start script use another version. The first original stays next to it as
/// `<name>.yedek`.
pub fn set_script_runner(environment: &Environment, script_path: &Path, runner: &Path) -> Result<()> {
    let io_error = |error: std::io::Error| Error::io(script_path, &error);
    let is_plain = runner
        .to_string_lossy()
        .chars()
        .all(|character| character.is_alphanumeric() || " /._-+()".contains(character));
    if !script_path.starts_with(&environment.home) || !is_plain || !runner.is_dir() {
        return Err(Error::Refused(Refusal::ProtectedPath(script_path.to_owned())));
    }
    let script = fs::read_to_string(script_path).map_err(io_error)?;
    let changed = with_script_runner(&script, &runner.to_string_lossy())
        .ok_or_else(|| Error::Refused(Refusal::InvalidName(RUNNER_VARIABLE.to_owned())))?;
    let name = script_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let original = script_path.with_file_name(format!("{name}.yedek"));
    if !original.exists() {
        fs::copy(script_path, &original).map_err(io_error)?;
    }
    // Written in place: the file keeps its permissions.
    fs::write(script_path, changed).map_err(io_error)
}

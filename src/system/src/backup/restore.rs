//! Puts a backup back. Nothing is lost: what it replaces is kept in a folder of its own.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::{Backup, BackupItem, BackupPart, InstalledPackages, content, file_list, private_directory, read};
use crate::command::{self, Invocation};
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::packages::{self, PackageManagerKind};
use crate::{launcher, updates};

/// Where the replaced files of the user go, below the home folder.
const REPLACED_DIRECTORY: &str = "Hyunarium Yedekleri/Geri yükleme öncesi";
/// Where the replaced files of the system go.
const REPLACED_SYSTEM_DIRECTORY: &str = "/var/lib/hyunarium";

/// Applications of a backup that are not installed here.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissingPackages {
    pub installable: Vec<InstalledPackages>,
    /// Have to be built, which the user confirms in a terminal.
    pub user_repository: Vec<String>,
    /// No repository of this computer has them.
    pub unavailable: Vec<String>,
}

impl MissingPackages {
    pub fn installable_count(&self) -> usize {
        self.installable.iter().map(|packages| packages.names.len()).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RestoreOutcome {
    pub changed_file_count: u64,
    /// Holds what was replaced; `None` when nothing was.
    pub replaced_directory: Option<PathBuf>,
    /// The files of the user are back, but this went wrong with the system or the packages.
    pub errors: Vec<Error>,
}

/// Compares the applications of a backup with this computer.
pub fn missing_packages(environment: &Environment, backup: &Backup) -> MissingPackages {
    let mut missing = MissingPackages::default();
    let mut user_repository = backup.content.user_repository_packages.clone();
    let managers = packages::detect(environment);
    for saved in &backup.content.packages {
        let Some(manager) = managers.iter().find(|manager| manager.kind() == saved.kind) else {
            missing.unavailable.extend(saved.names.iter().cloned());
            continue;
        };
        let installed: HashSet<String> =
            manager.installed().unwrap_or_default().into_iter().map(|package| package.name).collect();
        let mut names = saved.names.clone();
        let is_pacman = saved.kind == PackageManagerKind::Pacman;
        if is_pacman {
            // One unknown name would make pacman refuse all of them.
            let output = command::run_lenient("pacman", &["-Slq"]).unwrap_or_default();
            let available: HashSet<&str> = output.lines().collect();
            user_repository.retain(|name| !installed.contains(name));
            let (from_repository, to_build): (Vec<String>, Vec<String>) =
                user_repository.drain(..).partition(|name| available.contains(name.as_str()));
            names.extend(from_repository);
            user_repository = to_build;
            names.retain(|name| {
                let is_available = available.contains(name.as_str()) || installed.contains(name);
                if !is_available {
                    missing.unavailable.push(name.clone());
                }
                is_available
            });
        }
        names.retain(|name| !installed.contains(name));
        if !names.is_empty() {
            missing.installable.push(InstalledPackages { kind: saved.kind, names });
        }
    }
    missing.user_repository = user_repository;
    missing
}

/// Restores the chosen items and installs the given packages. Restored programs should not
/// be running, as they write their old settings when they close.
pub fn restore(
    environment: &Environment,
    archive: &Path,
    items: &[BackupItem],
    missing: &MissingPackages,
    report: &mut dyn FnMut(&str),
) -> Result<RestoreOutcome> {
    let backup = read(archive)?;
    // The description was read again; the choice must still be part of it.
    if let Some(item) = items.iter().find(|item| !backup.content.items.contains(item)) {
        return Err(Error::Refused(Refusal::ProtectedPath(item.path.clone())));
    }
    let staging = private_directory(&environment.home.join(".hyunarium-restore"))?;
    let result = restore_from(environment, &backup, items, missing, &staging, report);
    let _ = fs::remove_dir_all(&staging);
    result
}

fn restore_from(
    environment: &Environment,
    backup: &Backup,
    items: &[BackupItem],
    missing: &MissingPackages,
    staging: &Path,
    report: &mut dyn FnMut(&str),
) -> Result<RestoreOutcome> {
    let mut outcome = RestoreOutcome::default();
    let time = command::run("date", &["+%Y-%m-%d %H.%M.%S"])?.trim().to_owned();
    let files = staging.join("files");
    if !items.is_empty() {
        unpack(backup, items, staging, &files)?;
    }

    let replaced = (1..)
        .map(|number| if number == 1 { time.clone() } else { format!("{time} ({number})") })
        .map(|name| environment.home.join(REPLACED_DIRECTORY).join(name))
        .find(|path| !path.exists())
        .unwrap_or_default();
    for item in items.iter().filter(|item| item.part != BackupPart::System) {
        // Settings and data of one program share a folder; only what was chosen may be used.
        let shares_folder = |other: &&BackupItem| other.path == item.path && other.part != item.part;
        let has_unchosen_part =
            backup.content.items.iter().filter(shares_folder).any(|other| !items.contains(other));
        let paths = if has_unchosen_part { content::files_of(&files, item) } else { vec![item.path.clone()] };
        for path in paths {
            let source = files.join(&path);
            if fs::symlink_metadata(&source).is_ok() {
                let target = environment.home.join(&path);
                outcome.changed_file_count += merge(&source, &target, &replaced.join(&path))?;
            }
        }
    }
    outcome.replaced_directory = replaced.exists().then_some(replaced);

    let has_system = items.iter().any(|item| item.part == BackupPart::System);
    let system_files = if has_system { changed_system_files(&files, Path::new("/")) } else { Vec::new() };
    let services: &[String] = if has_system { &backup.content.services } else { &[] };
    let (required, optional) = root_steps(environment, &files, &system_files, services, missing, &time)?;
    if !required.is_empty() || !optional.is_empty() {
        match command::run_steps_as_root_with_optional(&required, &optional, report) {
            Ok(()) => outcome.changed_file_count += system_files.len() as u64,
            Err(error) => outcome.errors.push(error),
        }
    }
    for packages in missing.installable.iter().filter(|packages| packages.kind == PackageManagerKind::Flatpak)
    {
        if let Err(error) = packages::install(environment, packages.kind, &packages.names, report) {
            outcome.errors.push(error);
        }
    }
    Ok(outcome)
}

fn unpack(backup: &Backup, items: &[BackupItem], staging: &Path, files: &Path) -> Result<()> {
    let list = staging.join("list");
    fs::create_dir(files).map_err(|error| Error::io(files, &error))?;
    fs::write(&list, file_list(items.iter(), |item| vec![item.path.clone()]))
        .map_err(|error| Error::io(&list, &error))?;
    command::run(
        "tar",
        &[
            "--extract",
            "--zstd",
            "--preserve-permissions",
            "--file",
            &backup.archive.to_string_lossy(),
            "--directory",
            &files.to_string_lossy(),
            "--null",
            "--files-from",
            &list.to_string_lossy(),
        ],
    )
    .map(|_| ())
}

/// Moves files into place and what they replace to `replaced`. Files the backup does not
/// know stay. Returns how many files changed.
fn merge(source: &Path, target: &Path, replaced: &Path) -> Result<u64> {
    let source_metadata = fs::symlink_metadata(source).map_err(|error| Error::io(source, &error))?;
    let Ok(target_metadata) = fs::symlink_metadata(target) else {
        let count = count_files(source);
        move_path(source, target)?;
        return Ok(count);
    };
    if source_metadata.is_dir() && target_metadata.is_dir() {
        let mut count = 0;
        for child in fs::read_dir(source).map_err(|error| Error::io(source, &error))?.flatten() {
            let name = child.file_name();
            count += merge(&child.path(), &target.join(&name), &replaced.join(&name))?;
        }
        return Ok(count);
    }
    if is_same_file(source, target) {
        return Ok(0);
    }
    let count = count_files(source);
    move_path(target, replaced)?;
    move_path(source, target)?;
    Ok(count)
}

fn count_files(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::read_dir(path)
            .map_or(0, |children| children.flatten().map(|child| count_files(&child.path())).sum()),
        Ok(_) => 1,
        Err(_) => 0,
    }
}

fn is_same_file(left: &Path, right: &Path) -> bool {
    let kinds = (fs::symlink_metadata(left), fs::symlink_metadata(right));
    let (Ok(left_metadata), Ok(right_metadata)) = kinds else { return false };
    if left_metadata.is_symlink() || right_metadata.is_symlink() {
        return left_metadata.is_symlink()
            && right_metadata.is_symlink()
            && fs::read_link(left).ok() == fs::read_link(right).ok();
    }
    left_metadata.is_file()
        && right_metadata.is_file()
        && left_metadata.len() == right_metadata.len()
        && fs::read(left).ok() == fs::read(right).ok()
}

fn move_path(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|error| Error::io(parent, &error))?;
    }
    match fs::rename(from, to) {
        // The target is on another file system.
        Err(error) if error.kind() == ErrorKind::CrossesDevices => command::run(
            "mv",
            &["--no-target-directory", "--", &from.to_string_lossy(), &to.to_string_lossy()],
        )
        .map(|_| ()),
        result => result.map_err(|error| Error::io(to, &error)),
    }
}

/// Unpacked system files that differ from the installed ones, as `etc/...`.
fn changed_system_files(files: &Path, root: &Path) -> Vec<PathBuf> {
    let mut changed = Vec::new();
    let mut waiting = vec![PathBuf::from("etc")];
    while let Some(path) = waiting.pop() {
        let source = files.join(&path);
        let Ok(metadata) = fs::symlink_metadata(&source) else { continue };
        if metadata.is_dir() {
            let children = fs::read_dir(&source).into_iter().flatten().flatten();
            waiting.extend(children.map(|child| path.join(child.file_name())));
        } else if metadata.is_file()
            && content::is_portable_system_file(&path)
            && !is_same_file(&source, &root.join(&path))
        {
            changed.push(path);
        }
    }
    changed.sort();
    changed
}

/// Everything that needs the password, so it is asked for only once. The second list may
/// fail without stopping the rest.
pub fn root_steps(
    environment: &Environment,
    files: &Path,
    system_files: &[PathBuf],
    services: &[String],
    missing: &MissingPackages,
    time: &str,
) -> Result<(Vec<Invocation>, Vec<Invocation>)> {
    let mut required = Vec::new();
    let mut optional = Vec::new();
    let existing: Vec<String> = system_files
        .iter()
        .filter(|path| Path::new("/").join(path).exists())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    if !existing.is_empty() {
        let archive = format!("{REPLACED_SYSTEM_DIRECTORY}/etc {time}.tar");
        required.push(Invocation::new("mkdir", ["-p", "-m", "700", REPLACED_SYSTEM_DIRECTORY]));
        let options = ["--create", "--file", &archive, "--directory", "/", "--"].map(str::to_owned);
        required.push(Invocation::new("tar", options.into_iter().chain(existing)));
    }
    for path in system_files {
        let source = files.join(path);
        let mode = fs::metadata(&source).map_or(0o644, |metadata| metadata.permissions().mode() & 0o755);
        required.push(Invocation::new(
            "install",
            [
                "-D".to_owned(),
                format!("--mode={mode:o}"),
                "--owner=root".to_owned(),
                "--group=root".to_owned(),
                "--no-target-directory".to_owned(),
                "--".to_owned(),
                source.to_string_lossy().into_owned(),
                Path::new("/").join(path).to_string_lossy().into_owned(),
            ],
        ));
    }
    if system_files.iter().any(|path| path == Path::new("etc/locale.gen")) {
        optional.push(Invocation::new("locale-gen", Vec::<String>::new()));
    }
    for packages in missing.installable.iter().filter(|packages| packages.kind != PackageManagerKind::Flatpak)
    {
        packages.names.iter().try_for_each(|name| command::validate_name(name))?;
        required.push(packages::find(environment, packages.kind)?.installation(&packages.names));
    }
    if !system_files.is_empty() {
        optional.push(Invocation::new("systemctl", ["daemon-reload"]));
    }
    let enabled: HashSet<String> = content::enabled_services().into_iter().collect();
    for service in services.iter().filter(|service| !enabled.contains(*service)) {
        command::validate_name(service)?;
        optional.push(Invocation::new("systemctl", ["enable", service.as_str()]));
    }
    // Not every distribution has all of the optional tools.
    optional.retain(|step| command::is_installed(&step.program));
    Ok((required, optional))
}

/// Builds the packages of the AUR in a terminal, where the user can look at them.
pub fn install_user_repository_packages(
    environment: &Environment,
    names: &[String],
    closing_text: &str,
) -> Result<()> {
    names.iter().try_for_each(|name| command::validate_name(name))?;
    let helper = updates::build_helper().ok_or_else(|| Error::MissingProgram("yay".to_owned()))?;
    let words = ["-S", "--needed"].map(str::to_owned).into_iter().chain(names.iter().cloned());
    launcher::run_in_terminal(environment, &Invocation::new(helper, words), closing_text)
}

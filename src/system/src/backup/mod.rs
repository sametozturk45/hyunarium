//! One portable file with the customizations of a system: settings, themes, the list of
//! applications and changed system files. It can be restored here or on another computer.

mod content;
mod restore;

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::command::{self, Invocation};
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::hardware;
use crate::packages::PackageManagerKind;
use crate::storage;

pub use content::{collect, is_portable_system_file, system_files};
pub use restore::{
    MissingPackages, RestoreOutcome, install_user_repository_packages, missing_packages, restore, root_steps,
};

/// In the home folder or on another drive.
const DIRECTORY: &str = "Hyunarium Yedekleri/Sistem";
const EXTENSION: &str = ".hyunarium.tar.zst";
const MANIFEST: &str = "hyunarium.json";
const FORMAT: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackupPart {
    /// Themes, shortcuts, panels, menus, scripts: how the desktop looks and behaves.
    Settings,
    /// Names only; they are downloaded again.
    Applications,
    /// Changed files in `/etc` and the enabled services.
    System,
    /// Browser profiles, signed-in applications: large and private.
    ApplicationData,
    /// SSH and GPG keys and the password store.
    Keys,
}

impl BackupPart {
    pub const ALL: [Self; 5] =
        [Self::Settings, Self::Applications, Self::System, Self::ApplicationData, Self::Keys];

    fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Applications => "applications",
            Self::System => "system",
            Self::ApplicationData => "application-data",
            Self::Keys => "keys",
        }
    }
}

/// A file or folder that is saved as one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupItem {
    pub part: BackupPart,
    /// Relative to the home folder, or starting with `etc/` for [`BackupPart::System`].
    pub path: PathBuf,
    pub bytes: u64,
    pub file_count: u64,
}

impl BackupItem {
    /// Large folders are data rather than settings, and private data is only saved on request.
    pub fn is_suggested(&self) -> bool {
        const LARGEST_SETTINGS: u64 = 100 * 1024 * 1024;
        match self.part {
            BackupPart::Settings => self.bytes <= LARGEST_SETTINGS,
            BackupPart::Applications | BackupPart::System => true,
            BackupPart::ApplicationData | BackupPart::Keys => false,
        }
    }
}

/// What the user installed on purpose with one package manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackages {
    pub kind: PackageManagerKind,
    pub names: Vec<String>,
}

/// Everything a backup of this computer could contain.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Content {
    pub items: Vec<BackupItem>,
    pub packages: Vec<InstalledPackages>,
    /// Built from the AUR.
    pub user_repository_packages: Vec<String>,
    /// Enabled units of the system.
    pub services: Vec<String>,
}

impl Content {
    pub fn package_count(&self) -> usize {
        self.packages.iter().map(|packages| packages.names.len()).sum::<usize>()
            + self.user_repository_packages.len()
    }
}

/// A backup file with the description it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub archive: PathBuf,
    pub archive_bytes: u64,
    /// Seconds since the epoch.
    pub created_at: u64,
    pub computer: String,
    pub distribution: String,
    /// The home folder at that time. Programs may have written it into their settings.
    pub home: PathBuf,
    pub content: Content,
}

impl Backup {
    pub fn is_from_this_distribution(&self) -> bool {
        self.distribution == this_distribution()
    }
}

fn this_distribution() -> String {
    hardware::parse_distribution_name(&fs::read_to_string("/etc/os-release").unwrap_or_default())
}

/// A place backups can be written to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    /// The home folder, or where a drive is mounted.
    pub root: PathBuf,
    pub available_bytes: u64,
    /// A backup on the same disk is lost together with it.
    pub is_same_disk: bool,
}

/// The home folder first, then every other drive the user may write to.
pub fn destinations(environment: &Environment) -> Vec<Destination> {
    let file_systems = storage::file_systems();
    let home_system = file_systems
        .iter()
        .filter(|file_system| environment.home.starts_with(&file_system.mount_point))
        .max_by_key(|file_system| file_system.mount_point.components().count());
    let home = Destination {
        root: environment.home.clone(),
        available_bytes: home_system.map_or(0, |file_system| file_system.available_bytes),
        is_same_disk: true,
    };
    let drives = file_systems
        .iter()
        .filter(|file_system| home_system.is_none_or(|home| home.device != file_system.device))
        .filter(|file_system| {
            ["/run/media", "/media", "/mnt"].iter().any(|parent| file_system.mount_point.starts_with(parent))
        })
        .filter(|file_system| {
            rustix::fs::access(&file_system.mount_point, rustix::fs::Access::WRITE_OK).is_ok()
        })
        .map(|file_system| Destination {
            root: file_system.mount_point.clone(),
            available_bytes: file_system.available_bytes,
            is_same_disk: false,
        });
    std::iter::once(home).chain(drives).collect()
}

/// Backups in the usual places: the backup folders, the downloads and the top of each drive.
/// Newest first.
pub fn find(environment: &Environment) -> Vec<Backup> {
    let mut folders: Vec<PathBuf> = destinations(environment)
        .into_iter()
        .flat_map(|destination| [destination.root.join(DIRECTORY), destination.root])
        .collect();
    folders.extend(["Downloads", "İndirilenler"].map(|name| environment.home.join(name)));
    let mut backups: Vec<Backup> = folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(EXTENSION))
        .filter_map(|entry| read(&entry.path()).ok())
        .collect();
    backups.sort_by_key(|backup| std::cmp::Reverse(backup.created_at));
    backups
}

/// Reads only the description, which is at the start of the file.
pub fn read(archive: &Path) -> Result<Backup> {
    let text = command::run(
        "tar",
        &[
            "--extract",
            "--zstd",
            "--to-stdout",
            "--occurrence=1",
            "--file",
            &archive.to_string_lossy(),
            MANIFEST,
        ],
    )?;
    let archive_bytes = archive.metadata().map_or(0, |metadata| metadata.len());
    parse_manifest(archive, archive_bytes, &text)
        .ok_or_else(|| Error::Refused(Refusal::DamagedBackup(archive.to_owned())))
}

fn parse_manifest(archive: &Path, archive_bytes: u64, text: &str) -> Option<Backup> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value["format"].as_u64()? > FORMAT {
        return None;
    }
    let names = |value: &Value| -> Vec<String> {
        let names = value.as_array().into_iter().flatten().filter_map(Value::as_str);
        // They end up as arguments of programs that run as root.
        names.filter(|name| command::validate_name(name).is_ok()).map(str::to_owned).collect()
    };
    let items = value["items"].as_array()?.iter().filter_map(|item| {
        let part = item["part"].as_str()?;
        let item = BackupItem {
            part: BackupPart::ALL.into_iter().find(|known| known.name() == part)?,
            path: item["path"].as_str()?.into(),
            bytes: item["bytes"].as_u64()?,
            file_count: item["file_count"].as_u64()?,
        };
        is_safe(&item).then_some(item)
    });
    let packages = value["packages"].as_object()?.iter().filter_map(|(kind, list)| {
        let kind = PackageManagerKind::ALL.into_iter().find(|known| kind_name(*known) == kind)?;
        Some(InstalledPackages { kind, names: names(list) })
    });
    let string = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    Some(Backup {
        archive: archive.to_owned(),
        archive_bytes,
        created_at: value["created_at"].as_u64()?,
        computer: string("computer"),
        distribution: string("distribution"),
        home: string("home").into(),
        content: Content {
            items: items.collect(),
            packages: packages.collect(),
            user_repository_packages: names(&value["user_repository_packages"]),
            services: names(&value["services"]),
        },
    })
}

/// A damaged or manipulated file must not reach anything outside its own places.
fn is_safe(item: &BackupItem) -> bool {
    let is_plain = item.path.components().all(|component| matches!(component, Component::Normal(_)))
        && item.path.components().next().is_some();
    let is_system = item.path.starts_with("etc");
    is_plain
        && match item.part {
            BackupPart::System => is_portable_system_file(&item.path),
            BackupPart::Applications => false,
            BackupPart::Settings | BackupPart::ApplicationData | BackupPart::Keys => !is_system,
        }
}

fn kind_name(kind: PackageManagerKind) -> &'static str {
    match kind {
        PackageManagerKind::Pacman => "pacman",
        PackageManagerKind::Dpkg => "dpkg",
        PackageManagerKind::Rpm => "rpm",
        PackageManagerKind::Flatpak => "flatpak",
    }
}

fn manifest(environment: &Environment, content: &Content, created_at: u64) -> Value {
    let read = |path: &str| fs::read_to_string(path).unwrap_or_default().trim().to_owned();
    let items: Vec<Value> = content
        .items
        .iter()
        .map(|item| {
            json!({
                "part": item.part.name(),
                "path": item.path.to_string_lossy(),
                "bytes": item.bytes,
                "file_count": item.file_count,
            })
        })
        .collect();
    let packages: serde_json::Map<String, Value> = content
        .packages
        .iter()
        .map(|packages| (kind_name(packages.kind).to_owned(), json!(packages.names)))
        .collect();
    json!({
        "format": FORMAT,
        "created_at": created_at,
        "computer": read("/proc/sys/kernel/hostname"),
        "distribution": this_distribution(),
        "home": environment.home,
        "items": items,
        "packages": packages,
        "user_repository_packages": content.user_repository_packages,
        "services": content.services,
    })
}

/// Writes a backup with exactly this content. `written_bytes` counts up to the size of the
/// saved files meanwhile.
pub fn create(
    environment: &Environment,
    content: &Content,
    destination: &Path,
    created_at: u64,
    written_bytes: &AtomicU64,
) -> Result<Backup> {
    /// Records of tar, 10 KiB each.
    const RECORDS_PER_REPORT: u64 = 500;
    const RECORD_BYTES: u64 = 10 * 1024;
    /// Some file changed while it was read, which is normal for programs that are running.
    const FILES_CHANGED: i32 = 1;

    let directory = destination.join(DIRECTORY);
    fs::create_dir_all(&directory).map_err(|error| Error::io(&directory, &error))?;
    let time = command::run("date", &[&format!("--date=@{created_at}"), "+%Y-%m-%d %H.%M.%S"])?;
    let archive = directory.join(format!("{}{EXTENSION}", time.trim()));
    let partial = directory.join(format!(".{}.part", time.trim()));

    let staging = private_directory(&environment.home.join(".hyunarium-backup"))?;
    let write = |name: &str, bytes: &[u8]| {
        let path = staging.join(name);
        fs::write(&path, bytes)
            .map(|()| path.to_string_lossy().into_owned())
            .map_err(|error| Error::io(&path, &error))
    };
    let result = (|| {
        let is_system = |item: &&BackupItem| item.part == BackupPart::System;
        let home_files = file_list(content.items.iter().filter(|item| !is_system(item)), |item| {
            content::files_of(&environment.home, item)
        });
        let system_files = file_list(content.items.iter().filter(is_system), |item| vec![item.path.clone()]);
        write(MANIFEST, format!("{:#}\n", manifest(environment, content, created_at)).as_bytes())?;
        let home_list = write("home", &home_files)?;
        let system_list = write("system", &system_files)?;
        // Nobody else may read it; it can contain private data.
        let file = fs::File::create(&partial).map_err(|error| Error::io(&partial, &error))?;
        let _ = rustix::fs::fchmod(&file, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR);
        let words = [
            "--create",
            "--zstd",
            "--ignore-failed-read",
            "--no-recursion",
            &format!("--checkpoint={RECORDS_PER_REPORT}"),
            "--checkpoint-action=echo=%u",
            "--file",
            &partial.to_string_lossy(),
            "--directory",
            &staging.to_string_lossy(),
            MANIFEST,
            "--directory",
            &environment.home.to_string_lossy(),
            "--null",
            "--files-from",
            &home_list,
            "--directory",
            "/",
            "--files-from",
            &system_list,
        ]
        .map(str::to_owned);
        command::run_reporting_accepting(&Invocation::new("tar", words), &[FILES_CHANGED], &mut |line| {
            if let Some(records) = line.rsplit(' ').next().and_then(|word| word.parse::<u64>().ok()) {
                written_bytes.store(records * RECORD_BYTES, Ordering::Relaxed);
            }
        })?;
        // Read back once: a backup that cannot be read is worse than none.
        command::run("zstd", &["--test", "--quiet", &partial.to_string_lossy()])?;
        fs::rename(&partial, &archive).map_err(|error| Error::io(&archive, &error))?;
        read(&archive)
    })();
    let _ = fs::remove_file(&partial);
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Puts Hyunarium itself next to the backups, so a new system can use them right away.
pub fn save_program(destination: &Path) -> Result<()> {
    let program = std::env::current_exe().map_err(|error| Error::io(Path::new("hyunarium"), &error))?;
    let target = destination.join(DIRECTORY).join("hyunarium");
    fs::copy(&program, &target).map(|_| ()).map_err(|error| Error::io(&target, &error))
}

/// Separated by zero bytes, as names may contain everything else.
fn file_list<'a>(
    items: impl Iterator<Item = &'a BackupItem>,
    files_of: impl Fn(&BackupItem) -> Vec<PathBuf>,
) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut seen = HashSet::new();
    let mut list = Vec::new();
    for path in items.flat_map(files_of) {
        if seen.insert(path.clone()) {
            list.extend_from_slice(path.as_os_str().as_bytes());
            list.push(0);
        }
    }
    list
}

/// An empty folder only the user can look into. What an interrupted attempt left there goes.
fn private_directory(path: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let io_error = |error: std::io::Error| Error::io(path, &error);
    if fs::symlink_metadata(path).is_ok() {
        fs::remove_dir_all(path).map_err(io_error)?;
    }
    fs::DirBuilder::new().mode(0o700).create(path).map_err(io_error)?;
    Ok(path.to_owned())
}

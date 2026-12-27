//! Finds files that only take up space, and deletes the ones the user selected.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::applications::Catalog;
use crate::command::{self, Invocation};
use crate::disk_usage::DiskUsage;
use crate::environment::Environment;
use crate::error::{Error, Result};
use crate::identity::is_protected_name;
use crate::leftovers::{self, KnownNames};
use crate::packages::{self, PackageManagerKind};
use crate::steam;
use crate::trash;

/// Folders without an owner are only suggested after this many days without a change.
const ABANDONED_AFTER_DAYS: u64 = 60;
/// Smaller caches are noise in the list.
const MINIMUM_CACHE_BYTES: u64 = 1024 * 1024;
const JOURNAL_DIRECTORY: &str = "/var/log/journal";
/// What stays of the system log.
const JOURNAL_KEPT_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CleanupKind {
    PackageCache,
    OrphanPackages,
    Trash,
    SystemLog,
    ApplicationCache,
    AbandonedData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupAction {
    CleanPackageCache(PackageManagerKind),
    RemovePackage {
        manager: PackageManagerKind,
        name: String,
    },
    EmptyTrash,
    ShrinkSystemLog,
    /// Can be recreated, so it is deleted for good.
    DeletePath(PathBuf),
    /// May hold something of value, so it goes to the trash.
    TrashPath(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupItem {
    pub kind: CleanupKind,
    pub action: CleanupAction,
    /// Folder name or package names.
    pub title: String,
    pub path: Option<PathBuf>,
    pub bytes: u64,
    pub age_in_days: Option<u64>,
    /// Nothing is lost when this is deleted.
    pub is_safe: bool,
}

/// Looks for everything that can be cleaned. Changes nothing.
pub fn scan(environment: &Environment, catalog: &Catalog) -> Vec<CleanupItem> {
    let known_names = KnownNames::collect(environment, catalog);
    let mut items = scan_packages(environment, catalog);
    items.extend(scan_trash(environment));
    items.extend(scan_system_log());
    items.extend(scan_application_caches(environment, &known_names));
    items.extend(leftovers::find_abandoned(environment, &known_names, ABANDONED_AFTER_DAYS).into_iter().map(
        |leftover| CleanupItem {
            kind: CleanupKind::AbandonedData,
            title: file_name(&leftover.path),
            bytes: leftover.usage.bytes,
            age_in_days: Some(leftover.usage.age_in_days()),
            path: Some(leftover.path.clone()),
            action: CleanupAction::TrashPath(leftover.path),
            is_safe: false,
        },
    ));
    items.extend(scan_abandoned_games(environment));
    items
}

fn scan_abandoned_games(environment: &Environment) -> Vec<CleanupItem> {
    let folders: Vec<PathBuf> = steam::abandoned_game_folders(environment)
        .into_iter()
        // On other disks the trash of the home directory cannot be used.
        .filter(|path| trash::ensure_deletable(environment, path).is_ok())
        .collect();
    DiskUsage::of_all(&folders)
        .into_iter()
        .zip(folders)
        // A folder that just changed may belong to a download that has not finished.
        .filter(|(usage, _)| usage.bytes >= MINIMUM_CACHE_BYTES && usage.age_in_days() >= 7)
        .map(|(usage, path)| CleanupItem {
            kind: CleanupKind::AbandonedData,
            title: format!("Steam · {}", file_name(&path)),
            bytes: usage.bytes,
            age_in_days: Some(usage.age_in_days()),
            path: Some(path.clone()),
            action: CleanupAction::TrashPath(path),
            is_safe: false,
        })
        .collect()
}

/// The result of [`clean`]: failures do not stop the remaining items.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CleanupReport {
    pub freed_bytes: u64,
    pub trashed_bytes: u64,
    pub errors: Vec<Error>,
}

pub fn clean(environment: &Environment, items: &[CleanupItem]) -> CleanupReport {
    let mut report = CleanupReport::default();
    let mut root_actions = Vec::new();
    let mut root_bytes = 0;

    for item in items {
        let result = match &item.action {
            CleanupAction::EmptyTrash => trash::empty_trash(environment),
            CleanupAction::DeletePath(path) => trash::delete_permanently(environment, path),
            CleanupAction::TrashPath(path) => trash::move_to_trash(environment, path),
            CleanupAction::ShrinkSystemLog
            | CleanupAction::CleanPackageCache(_)
            | CleanupAction::RemovePackage { .. } => {
                root_actions.push(&item.action);
                root_bytes += item.bytes;
                continue;
            }
        };
        match result {
            Ok(()) if matches!(item.action, CleanupAction::TrashPath(_)) => {
                report.trashed_bytes += item.bytes
            }
            Ok(()) => report.freed_bytes += item.bytes,
            Err(error) => report.errors.push(error),
        }
    }

    // One password dialog for everything that needs root.
    let result = root_invocations(environment, &root_actions)
        .and_then(|invocations| command::run_all_as_root(&invocations));
    match result {
        Ok(_) => report.freed_bytes += root_bytes,
        Err(error) => report.errors.push(error),
    }
    report
}

fn root_invocations(environment: &Environment, actions: &[&CleanupAction]) -> Result<Vec<Invocation>> {
    let mut invocations = Vec::new();
    // Packages of one manager are removed together: they may depend on each other.
    let mut packages_to_remove: BTreeMap<PackageManagerKind, Vec<String>> = BTreeMap::new();
    for action in actions {
        match action {
            CleanupAction::CleanPackageCache(kind) => {
                invocations.extend(packages::find(environment, *kind)?.cache_cleanup());
            }
            CleanupAction::RemovePackage { manager, name } => {
                command::validate_name(name)?;
                packages_to_remove.entry(*manager).or_default().push(name.clone());
            }
            CleanupAction::ShrinkSystemLog => {
                invocations
                    .push(Invocation::new("journalctl", [format!("--vacuum-size={JOURNAL_KEPT_BYTES}")]));
            }
            CleanupAction::EmptyTrash | CleanupAction::DeletePath(_) | CleanupAction::TrashPath(_) => {}
        }
    }
    for (kind, names) in packages_to_remove {
        packages::ensure_not_essential(&names)?;
        invocations.push(packages::find(environment, kind)?.removal(&names));
    }
    Ok(invocations)
}

fn scan_packages(environment: &Environment, catalog: &Catalog) -> Vec<CleanupItem> {
    let mut items = Vec::new();
    for manager in packages::detect(environment) {
        if let Some(cache) = manager.cache().filter(|cache| cache.reclaimable_bytes >= MINIMUM_CACHE_BYTES) {
            items.push(CleanupItem {
                kind: CleanupKind::PackageCache,
                action: CleanupAction::CleanPackageCache(manager.kind()),
                title: file_name(&cache.directory),
                path: Some(cache.directory),
                bytes: cache.reclaimable_bytes,
                age_in_days: None,
                is_safe: true,
            });
        }

        for name in manager.orphans().unwrap_or_default() {
            if packages::is_essential(&name) {
                continue;
            }
            let bytes = catalog
                .software
                .iter()
                .find(|software| software.package() == Some((manager.kind(), name.as_str())))
                .and_then(|software| software.installed_bytes);
            items.push(CleanupItem {
                kind: CleanupKind::OrphanPackages,
                action: CleanupAction::RemovePackage { manager: manager.kind(), name: name.clone() },
                title: name,
                path: None,
                bytes: bytes.unwrap_or(0),
                age_in_days: None,
                // The user may still use a tool that came along as a dependency.
                is_safe: false,
            });
        }
    }
    items.sort_by_key(|item| (item.kind, std::cmp::Reverse(item.bytes)));
    items
}

fn scan_trash(environment: &Environment) -> Option<CleanupItem> {
    let path = environment.data_home.join("Trash");
    let bytes = DiskUsage::of(&path.join("files")).bytes;
    (bytes >= MINIMUM_CACHE_BYTES).then(|| CleanupItem {
        kind: CleanupKind::Trash,
        action: CleanupAction::EmptyTrash,
        title: file_name(&path),
        path: Some(path),
        bytes,
        age_in_days: None,
        is_safe: false,
    })
}

fn scan_system_log() -> Option<CleanupItem> {
    let path = PathBuf::from(JOURNAL_DIRECTORY);
    let bytes = DiskUsage::of(&path).bytes.saturating_sub(JOURNAL_KEPT_BYTES);
    (bytes >= MINIMUM_CACHE_BYTES).then(|| CleanupItem {
        kind: CleanupKind::SystemLog,
        action: CleanupAction::ShrinkSystemLog,
        title: file_name(&path),
        path: Some(path),
        bytes,
        age_in_days: None,
        is_safe: true,
    })
}

fn scan_application_caches(environment: &Environment, known_names: &KnownNames) -> Vec<CleanupItem> {
    /// Technically caches, but downloading them again takes hours.
    const EXPENSIVE: [&str; 7] =
        ["huggingface", "torch", "whisper", "lm-studio", "ollama", "winetricks", "lutris"];

    let Ok(children) = std::fs::read_dir(&environment.cache_home) else { return Vec::new() };
    let paths: Vec<PathBuf> = children
        .flatten()
        .map(|child| child.path())
        .filter(|path| !is_protected_name(&file_name(path)))
        .collect();
    let mut items: Vec<CleanupItem> = DiskUsage::of_all(&paths)
        .into_iter()
        .zip(paths)
        .filter(|(usage, _)| usage.bytes >= MINIMUM_CACHE_BYTES)
        .map(|(usage, path)| {
            let title = file_name(&path);
            CleanupItem {
                kind: CleanupKind::ApplicationCache,
                is_safe: known_names.contains(&title) && !EXPENSIVE.contains(&title.to_lowercase().as_str()),
                title,
                action: CleanupAction::DeletePath(path.clone()),
                path: Some(path),
                bytes: usage.bytes,
                age_in_days: Some(usage.age_in_days()),
            }
        })
        .collect();
    items.sort_by_key(|item| std::cmp::Reverse(item.bytes));
    items
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

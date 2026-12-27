//! Snapshots of the system made with snapper: the way back after an update went wrong.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::command::{self, Invocation};
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::launcher;

/// The configuration for `/`; other ones may exist for data that is not the system.
const CONFIGURATION: &str = "root";
/// The program that makes a started snapshot permanent on systems with Limine.
const RESTORE_PROGRAM: &str = "limine-snapper-restore";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotKind {
    Single,
    /// Before a change; belongs to the `After` with the next number.
    Before,
    After,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub number: u32,
    pub kind: SnapshotKind,
    /// `2026-12-26 17:40:12`, local time.
    pub date: String,
    pub description: String,
    pub used_bytes: Option<u64>,
    /// Deleted automatically when newer ones exist.
    pub is_temporary: bool,
}

pub fn is_available() -> bool {
    command::is_installed("snapper") && Path::new("/etc/snapper/configs").join(CONFIGURATION).exists()
}

/// `snap-pac` and its relatives make snapshots around every transaction already.
pub fn is_made_by_package_manager() -> bool {
    let has_hook = |directory: &str| {
        fs::read_dir(directory).is_ok_and(|files| {
            files.flatten().any(|file| file.file_name().to_string_lossy().contains("snap-pac"))
        })
    };
    has_hook("/usr/share/libalpm/hooks") || Path::new("/etc/apt/apt.conf.d/80snapper").exists()
}

/// Whether the boot menu offers the snapshots.
pub fn is_in_boot_menu() -> bool {
    ["limine-snapper-sync", "grub-btrfsd"].iter().any(|program| command::is_installed(program))
}

/// Whether the computer was started from a snapshot, so changes would be lost.
pub fn is_running_from_snapshot() -> bool {
    fs::read_to_string("/proc/cmdline").is_ok_and(|line| line.contains("/.snapshots/"))
}

pub fn can_make_permanent() -> bool {
    is_running_from_snapshot() && command::is_installed(RESTORE_PROGRAM)
}

/// Replaces the damaged system with the running snapshot. The tool asks before it does so.
pub fn make_permanent(environment: &Environment, closing_text: &str) -> Result<()> {
    launcher::run_in_terminal(environment, &Invocation::new("sudo", [RESTORE_PROGRAM]), closing_text)
}

/// Normal users may only list snapshots when the configuration says so; then no password
/// is needed.
pub fn list(may_ask_password: bool) -> Result<Vec<Snapshot>> {
    let arguments = ["--jsonout", "--config", CONFIGURATION, "list"];
    match command::run("snapper", &arguments) {
        Ok(output) => parse_snapshots(&output),
        Err(_) if may_ask_password => {
            parse_snapshots(&command::run_as_root(&Invocation::new("snapper", arguments))?)
        }
        Err(error) => Err(error),
    }
}

/// The command that makes a snapshot, for use together with other steps.
pub fn creation(description: &str) -> Invocation {
    Invocation::new(
        "snapper",
        ["--config", CONFIGURATION, "create", "--cleanup-algorithm", "number", "--description", description],
    )
}

pub fn create(description: &str) -> Result<()> {
    if description.trim().is_empty() {
        return Err(Error::Refused(Refusal::EmptyName));
    }
    command::run_as_root(&creation(description.trim())).map(|_| ())
}

pub fn delete(numbers: &[u32]) -> Result<()> {
    // Number 0 is the running system.
    if numbers.is_empty() || numbers.contains(&0) {
        return Err(Error::Refused(Refusal::EmptyName));
    }
    let options = ["--config", CONFIGURATION, "delete"].map(str::to_owned);
    let numbers = numbers.iter().map(u32::to_string);
    command::run_as_root(&Invocation::new("snapper", options.into_iter().chain(numbers))).map(|_| ())
}

/// Newest first, without the entry snapper keeps for the running system.
pub fn parse_snapshots(json: &str) -> Result<Vec<Snapshot>> {
    let answer: Value = serde_json::from_str(json)
        .map_err(|error| Error::CommandFailed { program: "snapper".to_owned(), detail: error.to_string() })?;
    let entries = answer[CONFIGURATION].as_array().cloned().unwrap_or_default();
    let text = |entry: &Value, key: &str| entry[key].as_str().unwrap_or_default().trim().to_owned();
    let mut snapshots: Vec<Snapshot> = entries
        .iter()
        .filter_map(|entry| {
            let number = u32::try_from(entry["number"].as_u64()?).ok().filter(|number| *number > 0)?;
            Some(Snapshot {
                number,
                kind: match entry["type"].as_str() {
                    Some("pre") => SnapshotKind::Before,
                    Some("post") => SnapshotKind::After,
                    _ => SnapshotKind::Single,
                },
                date: text(entry, "date"),
                description: text(entry, "description"),
                used_bytes: entry["used-space"].as_u64(),
                is_temporary: !text(entry, "cleanup").is_empty(),
            })
        })
        .collect();
    snapshots.sort_by_key(|snapshot| std::cmp::Reverse(snapshot.number));
    Ok(snapshots)
}

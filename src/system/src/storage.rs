//! Mounted file systems and the health of disks.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::command;
use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSystem {
    pub device: String,
    pub mount_point: PathBuf,
    pub kind: String,
    pub total_bytes: u64,
    /// What programs of the user can still write.
    pub available_bytes: u64,
}

impl FileSystem {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.available_bytes)
    }
}

/// Health of a physical disk, as reported by udisks (which needs no root password).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Disk {
    pub model: String,
    pub serial: String,
    pub size_bytes: u64,
    pub is_removable: bool,
    pub temperature: Option<f32>,
    pub power_on_hours: Option<u64>,
    /// How much of the rated life of an SSD is used up, in percent; can exceed 100.
    pub wear_percent: Option<u32>,
    pub written_bytes: Option<u64>,
    pub read_bytes: Option<u64>,
    pub media_errors: Option<u64>,
    /// `None` when the disk does not report its health.
    pub is_healthy: Option<bool>,
}

pub fn file_systems() -> Vec<FileSystem> {
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    parse_mounts(&mounts)
        .into_iter()
        .filter_map(|(device, mount_point, kind)| {
            let statistics = rustix::fs::statvfs(&mount_point).ok()?;
            (statistics.f_blocks > 0).then(|| FileSystem {
                total_bytes: statistics.f_blocks * statistics.f_frsize,
                available_bytes: statistics.f_bavail * statistics.f_frsize,
                device,
                mount_point,
                kind,
            })
        })
        .collect()
}

/// Device, folder and type of real file systems. A device that is mounted several times
/// (btrfs subvolumes) is listed once, with its shortest folder.
pub fn parse_mounts(text: &str) -> Vec<(String, PathBuf, String)> {
    let mut mounts: Vec<(String, String, String)> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let device = fields.next().filter(|device| device.starts_with("/dev/"))?;
            let mount_point = unescape_octal(fields.next()?);
            let kind = fields.next()?;
            // Loop devices are mostly snap packages: read only and always full.
            (!device.starts_with("/dev/loop")).then(|| (device.to_owned(), mount_point, kind.to_owned()))
        })
        .collect();
    mounts.sort_by_key(|(_, mount_point, _)| mount_point.len());
    let mut known_devices = HashSet::new();
    mounts.retain(|(device, _, _)| known_devices.insert(device.clone()));
    mounts.into_iter().map(|(device, mount_point, kind)| (device, PathBuf::from(mount_point), kind)).collect()
}

/// Spaces in folder names are written as `\040`.
fn unescape_octal(text: &str) -> String {
    [("\\040", " "), ("\\011", "\t"), ("\\012", "\n"), ("\\134", "\\")]
        .iter()
        .fold(text.to_owned(), |text, (escaped, character)| text.replace(escaped, character))
}

pub fn disks() -> Result<Vec<Disk>> {
    const SERVICE: &str = "org.freedesktop.UDisks2";
    let objects = command::run(
        "busctl",
        &[
            "--json=short",
            "call",
            SERVICE,
            "/org/freedesktop/UDisks2",
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
        ],
    )?;
    let mut disks = Vec::new();
    for (object_path, mut disk) in parse_disks(&objects)? {
        // Only NVMe disks have this interface; for others the call fails quickly.
        let attributes = command::run(
            "busctl",
            &[
                "--json=short",
                "call",
                SERVICE,
                &object_path,
                "org.freedesktop.UDisks2.NVMe.Controller",
                "SmartGetAttributes",
                "a{sv}",
                "0",
            ],
        );
        if let Ok(attributes) = attributes {
            apply_nvme_attributes(&mut disk, &attributes);
        }
        disks.push(disk);
    }
    disks.sort_by(|left, right| (left.is_removable, &left.model).cmp(&(right.is_removable, &right.model)));
    Ok(disks)
}

/// Finds the drives in the answer of `GetManagedObjects`.
pub fn parse_disks(json: &str) -> Result<Vec<(String, Disk)>> {
    let answer: Value = serde_json::from_str(json)
        .map_err(|error| Error::CommandFailed { program: "udisks".to_owned(), detail: error.to_string() })?;
    let Some(objects) = answer["data"][0].as_object() else { return Ok(Vec::new()) };

    let mut disks = Vec::new();
    for (object_path, interfaces) in objects {
        let drive = &interfaces["org.freedesktop.UDisks2.Drive"];
        let size_bytes = drive["Size"]["data"].as_u64().unwrap_or(0);
        // Empty card readers and optical drives have no size.
        if size_bytes == 0 {
            continue;
        }
        let text = |key: &str| drive[key]["data"].as_str().unwrap_or_default().trim().to_owned();
        let mut disk = Disk {
            model: text("Model"),
            serial: text("Serial"),
            size_bytes,
            is_removable: drive["Removable"]["data"].as_bool().unwrap_or(false)
                || text("ConnectionBus") == "usb",
            ..Disk::default()
        };

        let nvme = &interfaces["org.freedesktop.UDisks2.NVMe.Controller"];
        if let Some(warnings) = nvme["SmartCriticalWarning"]["data"].as_array() {
            // Nothing was read from the disk yet while the time stamp is zero.
            let is_known = nvme["SmartUpdated"]["data"].as_u64().unwrap_or(0) > 0;
            disk.is_healthy = is_known.then_some(warnings.is_empty());
            disk.power_on_hours = nvme["SmartPowerOnHours"]["data"].as_u64().filter(|_| is_known);
            disk.temperature = kelvin_to_celsius(&nvme["SmartTemperature"]["data"]);
        }
        let ata = &interfaces["org.freedesktop.UDisks2.Drive.Ata"];
        if ata["SmartEnabled"]["data"].as_bool() == Some(true)
            && ata["SmartUpdated"]["data"].as_u64() > Some(0)
        {
            disk.is_healthy = ata["SmartFailing"]["data"].as_bool().map(|is_failing| !is_failing);
            disk.power_on_hours = ata["SmartPowerOnSeconds"]["data"].as_u64().map(|seconds| seconds / 3600);
            disk.temperature = kelvin_to_celsius(&ata["SmartTemperature"]["data"]);
            disk.media_errors = ata["SmartNumBadSectors"]["data"].as_u64();
        }
        disks.push((object_path.clone(), disk));
    }
    Ok(disks)
}

/// Adds the answer of `SmartGetAttributes`.
pub fn apply_nvme_attributes(disk: &mut Disk, json: &str) {
    let Ok(answer) = serde_json::from_str::<Value>(json) else { return };
    let attributes = &answer["data"][0];
    let number = |key: &str| attributes[key]["data"].as_u64();
    disk.wear_percent = number("percent_used").and_then(|percent| u32::try_from(percent).ok());
    disk.written_bytes = number("total_data_written");
    disk.read_bytes = number("total_data_read");
    disk.media_errors = number("media_errors");
}

/// Zero means unknown.
fn kelvin_to_celsius(value: &Value) -> Option<f32> {
    value.as_f64().filter(|kelvin| *kelvin > 0.0).map(|kelvin| (kelvin - 273.15) as f32)
}

/// The file system that holds a folder.
pub fn file_system_of<'a>(file_systems: &'a [FileSystem], path: &Path) -> Option<&'a FileSystem> {
    file_systems
        .iter()
        .filter(|file_system| path.starts_with(&file_system.mount_point))
        .max_by_key(|file_system| file_system.mount_point.as_os_str().len())
}

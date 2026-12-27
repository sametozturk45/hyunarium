//! Every disk and network adapter on its own.

use std::fs;
use std::path::{Path, PathBuf};

use super::{DiskCounters, IoTotals, Traffic};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiskActivity {
    /// Kernel name, e.g. `nvme0n1`.
    pub name: String,
    pub model: String,
    pub size_bytes: u64,
    /// A hard disk with moving parts.
    pub is_rotational: bool,
    pub is_removable: bool,
    /// Share of time with something to do, 0 to 100.
    pub active_percent: f32,
    /// Read / written bytes per second.
    pub traffic: Traffic,
    /// Mean time a read or write took; `None` while idle.
    pub response_milliseconds: Option<f32>,
    pub temperature: Option<f32>,
    /// Since the computer started.
    pub totals: IoTotals,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkKind {
    Wired,
    Wireless,
    /// Connects containers or virtual machines.
    Bridge,
    /// VPNs and other software adapters.
    #[default]
    Virtual,
}

impl NetworkKind {
    pub fn is_hardware(self) -> bool {
        matches!(self, Self::Wired | Self::Wireless)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkActivity {
    /// Kernel name, e.g. `enp17s0`.
    pub name: String,
    pub kind: NetworkKind,
    pub is_connected: bool,
    pub link_megabits: Option<u32>,
    pub hardware_address: String,
    /// Received / sent bytes per second.
    pub traffic: Traffic,
    /// Since the computer started.
    pub totals: IoTotals,
}

/// Memory the kernel compressed instead of writing it to a disk (zram).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompressedSwap {
    pub original_bytes: u64,
    /// Memory it takes now.
    pub used_bytes: u64,
}

pub(super) fn disk_activities(
    before: &[(String, DiskCounters)],
    now: &[(String, DiskCounters)],
    seconds: f64,
) -> Vec<DiskActivity> {
    let mut disks: Vec<DiskActivity> = now
        .iter()
        .filter_map(|(name, counters)| {
            let directory = Path::new("/sys/block").join(name);
            // Partitions are not listed there; zram and loop devices have no `device`.
            let device = directory.join("device");
            let sectors: u64 = read(&directory.join("size"))?.parse().ok()?;
            if sectors == 0 || !device.exists() {
                return None;
            }
            // A disk that was just connected has no earlier reading.
            let previous = before.iter().find(|(other, _)| other == name).map_or(counters, |(_, old)| old);
            let operations = counters.operations.saturating_sub(previous.operations);
            let waiting_time = counters.waiting_time.saturating_sub(previous.waiting_time);
            let busy_time = counters.busy_time.saturating_sub(previous.busy_time);
            Some(DiskActivity {
                model: read(&device.join("model")).unwrap_or_else(|| name.clone()),
                name: name.clone(),
                size_bytes: sectors * 512,
                is_rotational: read(&directory.join("queue/rotational")).as_deref() == Some("1"),
                is_removable: is_usb(&directory),
                active_percent: (busy_time as f64 / (seconds * 1000.0) * 100.0).clamp(0.0, 100.0) as f32,
                traffic: Traffic::between(previous.transferred, counters.transferred, seconds),
                response_milliseconds: (operations > 0).then(|| waiting_time as f32 / operations as f32),
                temperature: temperature(&device),
                totals: counters.transferred,
            })
        })
        .collect();
    disks.sort_by(|left, right| (left.is_removable, &left.name).cmp(&(right.is_removable, &right.name)));
    disks
}

fn is_usb(directory: &Path) -> bool {
    fs::canonicalize(directory)
        .is_ok_and(|path| path.iter().any(|part| part.to_string_lossy().starts_with("usb")))
}

/// NVMe disks have the sensor directly in the device, others below `hwmon`.
fn temperature(device: &Path) -> Option<f32> {
    let candidates = [device.to_owned(), device.join("hwmon")];
    let sensor = candidates.iter().flat_map(|directory| children(directory)).find(|path| {
        path.file_name().is_some_and(|name| {
            name.to_string_lossy().strip_prefix("hwmon").is_some_and(|number| number.parse::<u32>().is_ok())
        })
    })?;
    Some(read(&sensor.join("temp1_input"))?.parse::<f32>().ok()? / 1000.0)
}

pub(super) fn network_activities(
    before: &[(String, IoTotals)],
    now: &[(String, IoTotals)],
    seconds: f64,
) -> Vec<NetworkActivity> {
    let mut networks: Vec<NetworkActivity> = now
        .iter()
        // `lo` never leaves the computer; `veth` is the inner end of a container's bridge.
        .filter(|(name, _)| name != "lo" && !name.starts_with("veth"))
        .map(|(name, totals)| {
            let directory = Path::new("/sys/class/net").join(name);
            let previous = before.iter().find(|(other, _)| other == name).map_or(totals, |(_, old)| old);
            NetworkActivity {
                name: name.clone(),
                kind: if directory.join("wireless").exists() {
                    NetworkKind::Wireless
                } else if directory.join("device").exists() {
                    NetworkKind::Wired
                } else if directory.join("bridge").exists() {
                    NetworkKind::Bridge
                } else {
                    NetworkKind::Virtual
                },
                // Reading the carrier of a disabled adapter fails.
                is_connected: read(&directory.join("carrier")).as_deref() == Some("1"),
                link_megabits: read(&directory.join("speed"))
                    .and_then(|speed| speed.parse::<i64>().ok())
                    .and_then(|speed| u32::try_from(speed).ok())
                    .filter(|speed| *speed > 0),
                hardware_address: read(&directory.join("address")).unwrap_or_default(),
                traffic: Traffic::between(*previous, *totals, seconds),
                totals: *totals,
            }
        })
        .collect();
    networks.sort_by(|left, right| {
        let rank = |network: &NetworkActivity| (!network.kind.is_hardware(), !network.is_connected);
        (rank(left), &left.name).cmp(&(rank(right), &right.name))
    });
    networks
}

pub(super) fn read_compressed_swap() -> Option<CompressedSwap> {
    let devices = children(Path::new("/sys/block"));
    let statistics = devices.iter().filter_map(|path| parse_compressed_swap(&read(&path.join("mm_stat"))?));
    statistics.reduce(|sum, item| CompressedSwap {
        original_bytes: sum.original_bytes + item.original_bytes,
        used_bytes: sum.used_bytes + item.used_bytes,
    })
}

/// `mm_stat`: original size, compressed size, memory used in total, …
pub fn parse_compressed_swap(text: &str) -> Option<CompressedSwap> {
    let numbers: Vec<u64> = text.split_whitespace().filter_map(|number| number.parse().ok()).collect();
    Some(CompressedSwap { original_bytes: *numbers.first()?, used_bytes: *numbers.get(2)? })
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn children(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

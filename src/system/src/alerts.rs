//! Decides when something is worth interrupting the user for.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::monitor::Snapshot;
use crate::settings::Settings;
use crate::storage::{Disk, FileSystem};

/// A short peak is normal; only lasting heat is a problem.
const HOT_FOR: Duration = Duration::from_secs(20);
/// The same problem is not repeated before this time.
const SILENCE: Duration = Duration::from_secs(6 * 60 * 60);
/// Graphics memory fills up again and again during a day, so it is reported more often.
const GRAPHICS_MEMORY_SILENCE: Duration = Duration::from_secs(10 * 60);
/// How far the memory has to empty before filling up counts as new, in percent.
const GRAPHICS_MEMORY_RELIEF: f32 = 10.0;
/// Graphics inside the processor reserve little memory of their own and fill it on purpose.
const LARGEST_SHARED_GRAPHICS_MEMORY: u64 = 2 * 1024 * 1024 * 1024;
/// Used up life of an SSD in percent.
const WORN_PERCENT: u32 = 90;

#[derive(Debug, Clone, PartialEq)]
pub enum Alert {
    HotProcessor { celsius: f32 },
    HotGraphicsCard { name: String, celsius: f32 },
    FullGraphicsMemory { name: String, used_bytes: u64, total_bytes: u64 },
    FullDisk { mount_point: PathBuf, available_bytes: u64, percent: f32 },
    WornDisk { model: String, percent: u32 },
    DamagedDisk { model: String },
    FailedService { name: String },
    Crash { program: String },
}

impl Alert {
    /// Equal for the same problem, whatever its current value.
    fn key(&self) -> String {
        match self {
            Self::HotProcessor { .. } => "processor".to_owned(),
            Self::HotGraphicsCard { name, .. } => format!("graphics:{name}"),
            Self::FullGraphicsMemory { name, .. } => format!("graphics-memory:{name}"),
            Self::FullDisk { mount_point, .. } => format!("full:{}", mount_point.display()),
            Self::WornDisk { model, .. } => format!("worn:{model}"),
            Self::DamagedDisk { model } => format!("damaged:{model}"),
            Self::FailedService { name } => format!("service:{name}"),
            Self::Crash { program } => format!("crash:{program}"),
        }
    }

    pub fn is_urgent(&self) -> bool {
        !matches!(self, Self::WornDisk { .. } | Self::Crash { .. })
    }
}

/// Remembers what was already reported.
#[derive(Debug, Default)]
pub struct AlertWatcher {
    hot_since: HashMap<String, Instant>,
    reported: HashMap<String, Instant>,
    /// Cards whose memory is full, with the time of the report.
    full_graphics: HashMap<String, Instant>,
}

impl AlertWatcher {
    pub fn check_temperatures(
        &mut self,
        snapshot: &Snapshot,
        settings: &Settings,
        now: Instant,
    ) -> Vec<Alert> {
        let processor = snapshot.processor.temperature.map(|celsius| Alert::HotProcessor { celsius });
        let cards = snapshot.graphics.iter().filter_map(|card| {
            Some(Alert::HotGraphicsCard { name: card.name.clone(), celsius: card.temperature? })
        });
        let mut alerts = Vec::new();
        for alert in processor.into_iter().chain(cards) {
            let (Alert::HotProcessor { celsius } | Alert::HotGraphicsCard { celsius, .. }) = &alert else {
                continue;
            };
            let key = alert.key();
            if *celsius < settings.hot_temperature {
                self.hot_since.remove(&key);
            } else if now.duration_since(*self.hot_since.entry(key).or_insert(now)) >= HOT_FOR {
                alerts.push(alert);
            }
        }
        self.unreported(alerts, now)
    }

    /// Reports at once: programs that get no more memory may crash within seconds.
    pub fn check_graphics_memory(
        &mut self,
        snapshot: &Snapshot,
        settings: &Settings,
        now: Instant,
    ) -> Vec<Alert> {
        let mut alerts = Vec::new();
        for card in &snapshot.graphics {
            let (Some(used_bytes), Some(total_bytes)) = (card.memory_used, card.memory_total) else {
                continue;
            };
            if total_bytes <= LARGEST_SHARED_GRAPHICS_MEMORY {
                continue;
            }
            let percent = used_bytes as f32 / total_bytes as f32 * 100.0;
            let limit = settings.full_graphics_memory_percent;
            if percent >= limit {
                if let Entry::Vacant(entry) = self.full_graphics.entry(card.name.clone()) {
                    entry.insert(now);
                    let name = card.name.clone();
                    alerts.push(Alert::FullGraphicsMemory { name, used_bytes, total_bytes });
                }
            } else if percent < limit - GRAPHICS_MEMORY_RELIEF
                && self
                    .full_graphics
                    .get(&card.name)
                    .is_some_and(|reported_at| now.duration_since(*reported_at) >= GRAPHICS_MEMORY_SILENCE)
            {
                self.full_graphics.remove(&card.name);
            }
        }
        alerts
    }

    pub fn check_disks(
        &mut self,
        file_systems: &[FileSystem],
        disks: &[Disk],
        settings: &Settings,
        now: Instant,
    ) -> Vec<Alert> {
        let full = file_systems.iter().filter_map(|file_system| {
            let percent = file_system.used_bytes() as f32 / file_system.total_bytes.max(1) as f32 * 100.0;
            (percent >= settings.full_disk_percent).then(|| Alert::FullDisk {
                mount_point: file_system.mount_point.clone(),
                available_bytes: file_system.available_bytes,
                percent,
            })
        });
        let worn = disks.iter().filter_map(|disk| {
            let percent = disk.wear_percent.filter(|percent| *percent >= WORN_PERCENT)?;
            Some(Alert::WornDisk { model: disk.model.clone(), percent })
        });
        let damaged = disks
            .iter()
            .filter(|disk| disk.media_errors.is_some_and(|count| count > 0))
            .map(|disk| Alert::DamagedDisk { model: disk.model.clone() });
        let alerts = full.chain(worn).chain(damaged).collect();
        self.unreported(alerts, now)
    }

    /// Leaves out what was reported a short time ago.
    pub fn unreported(&mut self, alerts: Vec<Alert>, now: Instant) -> Vec<Alert> {
        self.reported.retain(|_, reported_at| now.duration_since(*reported_at) < SILENCE);
        let mut new = Vec::new();
        for alert in alerts {
            if let Entry::Vacant(entry) = self.reported.entry(alert.key()) {
                entry.insert(now);
                new.push(alert);
            }
        }
        new
    }
}

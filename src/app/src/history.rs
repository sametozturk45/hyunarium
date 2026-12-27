//! The latest live values and how they developed.

use std::collections::{HashMap, VecDeque};

use hyunarium_system::monitor::Snapshot;

/// Seconds between two snapshots.
pub const SAMPLE_SECONDS: f32 = 1.5;
/// Number of values that are remembered and shown.
pub const CAPACITY: usize = 80;

/// The last values of one measurement, oldest first.
#[derive(Debug, Clone, Default)]
pub struct Series(VecDeque<f32>);

impl Series {
    fn push(&mut self, value: f32) {
        if self.0.len() == CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    pub fn values(&self) -> Vec<f32> {
        self.0.iter().copied().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub lowest: f32,
    pub highest: f32,
}

#[derive(Debug, Default)]
pub struct DiskHistory {
    pub active: Series,
    pub read: Series,
    pub written: Series,
}

#[derive(Debug, Default)]
pub struct NetworkHistory {
    pub received: Series,
    pub sent: Series,
}

#[derive(Debug, Default)]
pub struct GraphicsHistory {
    pub usage: Series,
    pub memory: Series,
}

#[derive(Debug, Default)]
pub struct History {
    pub latest: Option<Snapshot>,
    pub processor: Series,
    /// Part of the load the kernel caused.
    pub kernel: Series,
    pub threads: Vec<Series>,
    pub memory: Series,
    pub swap: Series,
    /// In the order of `Snapshot::graphics`.
    pub graphics: Vec<GraphicsHistory>,
    /// By name of the device.
    pub disks: HashMap<String, DiskHistory>,
    pub networks: HashMap<String, NetworkHistory>,
    /// All disks and all real network adapters together.
    pub all_disks: DiskHistory,
    pub all_networks: NetworkHistory,
    /// Lowest and highest value of every sensor since the start of Hyunarium.
    ranges: HashMap<(String, String), Range>,
}

impl History {
    pub fn record(&mut self, snapshot: Snapshot) {
        self.processor.push(snapshot.processor.usage);
        self.kernel.push(snapshot.processor.kernel_usage);
        self.threads.resize_with(snapshot.processor.usage_per_thread.len(), Series::default);
        for (series, usage) in self.threads.iter_mut().zip(&snapshot.processor.usage_per_thread) {
            series.push(*usage);
        }
        let memory = &snapshot.memory;
        self.memory.push(share(memory.used(), memory.total));
        self.swap.push(share(memory.swap_used(), memory.swap_total));
        self.graphics.resize_with(snapshot.graphics.len(), GraphicsHistory::default);
        for (history, card) in self.graphics.iter_mut().zip(&snapshot.graphics) {
            history.usage.push(card.usage.unwrap_or(0.0));
            history.memory.push(share(card.memory_used.unwrap_or(0), card.memory_total.unwrap_or(0)));
        }

        for disk in &snapshot.disks {
            let history = self.disks.entry(disk.name.clone()).or_default();
            history.active.push(disk.active_percent);
            history.read.push(disk.traffic.incoming as f32);
            history.written.push(disk.traffic.outgoing as f32);
        }
        self.disks.retain(|name, _| snapshot.disks.iter().any(|disk| disk.name == *name));
        for network in &snapshot.networks {
            let history = self.networks.entry(network.name.clone()).or_default();
            history.received.push(network.traffic.incoming as f32);
            history.sent.push(network.traffic.outgoing as f32);
        }
        self.networks.retain(|name, _| snapshot.networks.iter().any(|network| network.name == *name));
        self.all_disks.read.push(snapshot.disk().incoming as f32);
        self.all_disks.written.push(snapshot.disk().outgoing as f32);
        self.all_networks.received.push(snapshot.network().incoming as f32);
        self.all_networks.sent.push(snapshot.network().outgoing as f32);

        for device in &snapshot.sensors {
            for reading in &device.readings {
                let range = self
                    .ranges
                    .entry((device.id.clone(), reading.label.clone()))
                    .or_insert(Range { lowest: reading.value, highest: reading.value });
                range.lowest = range.lowest.min(reading.value);
                range.highest = range.highest.max(reading.value);
            }
        }
        self.latest = Some(snapshot);
    }

    pub fn range(&self, device_id: &str, label: &str) -> Option<Range> {
        self.ranges.get(&(device_id.to_owned(), label.to_owned())).copied()
    }
}

/// `part` of `whole` in percent.
pub fn share(part: u64, whole: u64) -> f32 {
    if whole == 0 { 0.0 } else { (part as f64 / whole as f64 * 100.0) as f32 }
}

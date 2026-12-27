//! Live values: load, memory, traffic, temperatures and fans.

mod counters;
mod devices;
mod graphics;
mod sensors;

use std::time::{Duration, Instant};

pub use counters::{
    CpuTimes, DiskCounters, IoTotals, Memory, parse_cpu_times, parse_disk_counters, parse_memory,
    parse_network_counters,
};
pub use devices::{CompressedSwap, DiskActivity, NetworkActivity, NetworkKind, parse_compressed_swap};
pub use graphics::{GraphicsCard, GraphicsReading, graphics_cards};
pub use sensors::{
    FanDriver, Reading, SensorDevice, SensorKind, load_fan_driver, read_sensor_devices,
    read_sensor_devices_in, suggested_fan_driver,
};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Processor {
    /// Load of the whole processor, 0 to 100.
    pub usage: f32,
    /// Part of `usage` the kernel itself caused.
    pub kernel_usage: f32,
    pub usage_per_thread: Vec<f32>,
    /// Fastest thread right now.
    pub frequency_mhz: Option<u32>,
    pub temperature: Option<f32>,
}

/// Bytes per second since the previous snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Traffic {
    pub incoming: f64,
    pub outgoing: f64,
}

impl Traffic {
    fn between(before: IoTotals, now: IoTotals, seconds: f64) -> Self {
        Self {
            incoming: now.incoming.saturating_sub(before.incoming) as f64 / seconds,
            outgoing: now.outgoing.saturating_sub(before.outgoing) as f64 / seconds,
        }
    }
}

impl std::iter::Sum for Traffic {
    fn sum<Iter: Iterator<Item = Self>>(items: Iter) -> Self {
        items.fold(Self::default(), |sum, item| Self {
            incoming: sum.incoming + item.incoming,
            outgoing: sum.outgoing + item.outgoing,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub processor: Processor,
    pub memory: Memory,
    pub compressed_swap: Option<CompressedSwap>,
    pub networks: Vec<NetworkActivity>,
    pub disks: Vec<DiskActivity>,
    pub graphics: Vec<GraphicsReading>,
    pub sensors: Vec<SensorDevice>,
    pub uptime: Duration,
    pub load_average: f32,
    pub process_count: usize,
    pub thread_count: usize,
}

impl Snapshot {
    /// Received / sent on real network adapters. Virtual ones repeat the same data.
    pub fn network(&self) -> Traffic {
        let real = self.networks.iter().filter(|network| network.kind.is_hardware());
        real.map(|network| network.traffic).sum()
    }

    /// Read / written on all disks.
    pub fn disk(&self) -> Traffic {
        self.disks.iter().map(|disk| disk.traffic).sum()
    }
}

struct Counters {
    taken_at: Instant,
    cpu_times: Vec<CpuTimes>,
    networks: Vec<(String, IoTotals)>,
    disks: Vec<(String, DiskCounters)>,
}

/// Turns the ever growing counters of the kernel into rates, so it has to live as long as
/// values are shown.
pub struct Monitor {
    previous: Counters,
    graphics_cards: Vec<GraphicsCard>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

impl Monitor {
    pub fn new() -> Self {
        Self { previous: read_counters(), graphics_cards: graphics_cards() }
    }

    pub fn sample(&mut self) -> Snapshot {
        let counters = read_counters();
        let elapsed = counters.taken_at.duration_since(self.previous.taken_at).as_secs_f64().max(0.001);
        // The first line of `/proc/stat` is the sum of all threads.
        let mut usages = counters
            .cpu_times
            .iter()
            .zip(&self.previous.cpu_times)
            .map(|(now, before)| now.usage_since(before));
        let kernel_usage = counters
            .cpu_times
            .first()
            .zip(self.previous.cpu_times.first())
            .map_or(0.0, |(now, before)| now.kernel_usage_since(before));
        let sensors = read_sensor_devices();
        let load = read("/proc/loadavg");
        let snapshot = Snapshot {
            processor: Processor {
                kernel_usage,
                usage: usages.next().unwrap_or(0.0),
                usage_per_thread: usages.collect(),
                frequency_mhz: read_highest_frequency(),
                temperature: sensors.iter().find_map(SensorDevice::processor_temperature),
            },
            memory: parse_memory(&read("/proc/meminfo")),
            compressed_swap: devices::read_compressed_swap(),
            networks: devices::network_activities(&self.previous.networks, &counters.networks, elapsed),
            disks: devices::disk_activities(&self.previous.disks, &counters.disks, elapsed),
            graphics: self.graphics_cards.iter().map(GraphicsCard::read).collect(),
            sensors,
            uptime: first_number(&read("/proc/uptime")).map(Duration::from_secs_f64).unwrap_or_default(),
            load_average: first_number(&load).unwrap_or(0.0) as f32,
            process_count: count_processes(),
            // The fourth field is `<running>/<all threads>`.
            thread_count: load
                .split('/')
                .nth(1)
                .and_then(|text| text.split_whitespace().next()?.parse().ok())
                .unwrap_or(0),
        };
        self.previous = counters;
        snapshot
    }
}

fn read_counters() -> Counters {
    Counters {
        taken_at: Instant::now(),
        cpu_times: parse_cpu_times(&read("/proc/stat")),
        networks: parse_network_counters(&read("/proc/net/dev")),
        disks: parse_disk_counters(&read("/proc/diskstats")),
    }
}

fn read_highest_frequency() -> Option<u32> {
    let policies = std::fs::read_dir("/sys/devices/system/cpu/cpufreq").ok()?;
    policies
        .flatten()
        .filter_map(|policy| std::fs::read_to_string(policy.path().join("scaling_cur_freq")).ok())
        .filter_map(|text| text.trim().parse::<u32>().ok())
        .max()
        .map(|kilohertz| kilohertz / 1000)
}

fn count_processes() -> usize {
    let is_process =
        |name: std::ffi::OsString| name.to_string_lossy().starts_with(|digit: char| digit.is_ascii_digit());
    std::fs::read_dir("/proc")
        .map(|entries| entries.flatten().filter(|entry| is_process(entry.file_name())).count())
        .unwrap_or(0)
}

fn first_number(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

/// Missing files give empty text; parsers then report nothing.
fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

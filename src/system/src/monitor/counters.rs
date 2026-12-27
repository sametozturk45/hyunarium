//! Parsers for the counters in `/proc`.

/// Time a processor spent working and in total, in clock ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpuTimes {
    pub busy: u64,
    /// Part of `busy` spent inside the kernel.
    pub kernel: u64,
    pub total: u64,
}

impl CpuTimes {
    /// Load between two readings, 0 to 100.
    pub fn usage_since(&self, previous: &Self) -> f32 {
        self.share_since(previous, |times| times.busy)
    }

    pub fn kernel_usage_since(&self, previous: &Self) -> f32 {
        self.share_since(previous, |times| times.kernel)
    }

    fn share_since(&self, previous: &Self, part: fn(&Self) -> u64) -> f32 {
        let total = self.total.saturating_sub(previous.total);
        if total == 0 {
            return 0.0;
        }
        (part(self).saturating_sub(part(previous)) as f32 / total as f32 * 100.0).clamp(0.0, 100.0)
    }
}

/// Reads the `cpu` lines of `/proc/stat`: the sum first, then every thread.
pub fn parse_cpu_times(text: &str) -> Vec<CpuTimes> {
    text.lines()
        .take_while(|line| line.starts_with("cpu"))
        .map(|line| {
            // user nice system idle iowait irq softirq steal; guest time is part of user.
            let times: Vec<u64> =
                line.split_whitespace().skip(1).take(8).filter_map(|number| number.parse().ok()).collect();
            let total: u64 = times.iter().sum();
            let idle: u64 = times.iter().skip(3).take(2).sum();
            let kernel = [2, 5, 6].iter().filter_map(|index| times.get(*index)).sum();
            CpuTimes { busy: total - idle, kernel, total }
        })
        .collect()
}

/// All values in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
    /// Not used for anything at all.
    pub free: u64,
    /// Files kept in memory; given back when programs need it.
    pub cached: u64,
    /// What programs have reserved, whether they use it or not.
    pub committed: u64,
}

impl Memory {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

pub fn parse_memory(text: &str) -> Memory {
    let bytes = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|value| value.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    Memory {
        total: bytes("MemTotal"),
        available: bytes("MemAvailable"),
        swap_total: bytes("SwapTotal"),
        swap_free: bytes("SwapFree"),
        free: bytes("MemFree"),
        cached: bytes("Cached") + bytes("Buffers") + bytes("SReclaimable"),
        committed: bytes("Committed_AS"),
    }
}

/// Bytes since the computer started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IoTotals {
    pub incoming: u64,
    pub outgoing: u64,
}

/// Name and traffic of every adapter in `/proc/net/dev`.
pub fn parse_network_counters(text: &str) -> Vec<(String, IoTotals)> {
    text.lines()
        .filter_map(|line| {
            let (name, values) = line.split_once(':')?;
            let values: Vec<u64> =
                values.split_whitespace().filter_map(|number| number.parse().ok()).collect();
            let totals = IoTotals { incoming: *values.first()?, outgoing: *values.get(8)? };
            Some((name.trim().to_owned(), totals))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskCounters {
    pub transferred: IoTotals,
    /// Finished reads and writes.
    pub operations: u64,
    /// Milliseconds all of them together waited.
    pub waiting_time: u64,
    /// Milliseconds with at least one read or write under way.
    pub busy_time: u64,
}

/// Name and counters of every disk and partition in `/proc/diskstats`.
pub fn parse_disk_counters(text: &str) -> Vec<(String, DiskCounters)> {
    /// The kernel always counts in units of 512 bytes here.
    const SECTOR_BYTES: u64 = 512;
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(2);
            let name = fields.next()?.to_owned();
            // reads, merged, sectors, time; the same for writes; running, busy time
            let numbers: Vec<u64> = fields.map_while(|number| number.parse().ok()).collect();
            let [reads, _, read, read_time, writes, _, written, write_time, _, busy_time, ..] = numbers[..]
            else {
                return None;
            };
            let transferred = IoTotals { incoming: read * SECTOR_BYTES, outgoing: written * SECTOR_BYTES };
            let waiting_time = read_time + write_time;
            Some((name, DiskCounters { transferred, operations: reads + writes, waiting_time, busy_time }))
        })
        .collect()
}

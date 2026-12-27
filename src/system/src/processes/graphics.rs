//! What a process uses of the graphics cards, from the files it keeps open (`fdinfo`).
//! Works with amdgpu, Intel and nouveau; the driver of NVIDIA does not report it.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GraphicsCounters {
    /// Nanoseconds each engine of each card worked for the process.
    pub engine_times: HashMap<(String, String), u64>,
    pub memory_bytes: u64,
}

impl GraphicsCounters {
    /// Load of the busiest engine since the previous reading, 0 to 100.
    pub fn usage_since(&self, previous: &Self, elapsed_seconds: f64) -> f32 {
        let busiest = self
            .engine_times
            .iter()
            .filter_map(|(engine, time)| Some(time.saturating_sub(*previous.engine_times.get(engine)?)))
            .max()
            .unwrap_or(0);
        (busiest as f64 / 1e9 / elapsed_seconds * 100.0).clamp(0.0, 100.0) as f32
    }
}

/// One connection between a program and a card.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GraphicsClient {
    pub card: String,
    pub id: String,
    pub engine_times: Vec<(String, u64)>,
    pub memory_bytes: u64,
}

/// Adds up all connections. Processes inherit open files, so `known_clients` makes sure that
/// every connection counts only once.
pub fn read_counters(process: &Path, known_clients: &mut HashSet<(String, String)>) -> GraphicsCounters {
    let mut counters = GraphicsCounters::default();
    let Ok(files) = fs::read_dir(process.join("fd")) else { return counters };
    for file in files.flatten() {
        let is_card = fs::read_link(file.path()).is_ok_and(|target| target.starts_with("/dev/dri"));
        if !is_card {
            continue;
        }
        let Some(client) = fs::read_to_string(process.join("fdinfo").join(file.file_name()))
            .ok()
            .and_then(|text| parse_graphics_client(&text))
        else {
            continue;
        };
        if !known_clients.insert((client.card.clone(), client.id)) {
            continue;
        }
        counters.memory_bytes += client.memory_bytes;
        for (engine, time) in client.engine_times {
            *counters.engine_times.entry((client.card.clone(), engine)).or_default() += time;
        }
    }
    counters
}

pub fn parse_graphics_client(text: &str) -> Option<GraphicsClient> {
    let mut client = GraphicsClient::default();
    for (key, value) in text.lines().filter_map(|line| line.split_once(':')) {
        let value = value.trim();
        if key == "drm-pdev" {
            value.clone_into(&mut client.card);
        } else if key == "drm-client-id" {
            value.clone_into(&mut client.id);
        } else if let Some(engine) = key.strip_prefix("drm-engine-")
            && let Some(time) = value.strip_suffix(" ns").and_then(|time| time.parse().ok())
        {
            client.engine_times.push((engine.to_owned(), time));
        } else if ["drm-resident-vram", "drm-resident-vram0", "drm-resident-local0"].contains(&key) {
            client.memory_bytes += parse_size(value);
        }
    }
    (!client.id.is_empty()).then_some(client)
}

/// `5032396 KiB`, `60 MiB` or `0`.
fn parse_size(text: &str) -> u64 {
    let mut words = text.split_whitespace();
    let number: u64 = words.next().and_then(|number| number.parse().ok()).unwrap_or(0);
    match words.next() {
        Some("KiB") => number << 10,
        Some("MiB") => number << 20,
        _ => number,
    }
}

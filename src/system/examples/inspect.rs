//! Prints what the crate finds on this computer. Read only; useful on a new distribution.

use hyunarium_system::applications::{Catalog, MenuState};
use hyunarium_system::icons::IconFinder;
use hyunarium_system::monitor::Monitor;
use hyunarium_system::processes::ProcessSampler;
use hyunarium_system::programs::{ProcessNode, ProgramResolver};
use hyunarium_system::services::{ServiceScope, boot_times, list};
use hyunarium_system::{Environment, autostart, cleanup, hardware, leftovers, storage, wine};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let environment = Environment::from_host();
    println!("{:#?}", hardware::ComputerInformation::read(&environment));

    let mut monitor = Monitor::new();
    let mut processes = ProcessSampler::new();
    std::thread::sleep(Duration::from_secs(1));
    timed("snapshot", || println!("{:#?}", monitor.sample()));
    let processes = timed("processes", || processes.sample());
    timed("storage", || println!("{:#?} {:#?}", storage::file_systems(), storage::disks()));

    let catalog = timed("catalog", || Catalog::load(&environment, "tr"));
    println!("warnings: {:?}", catalog.warnings);
    let wine = timed("wine", || wine::scan(&environment, &catalog));
    println!("{wine:#?}");
    let catalog = Arc::new(catalog);
    let icons = IconFinder::from_host(&environment);
    let mut resolver = ProgramResolver::new(&environment, Arc::clone(&catalog), icons);
    timed("group programs", || resolver.group(&processes));
    let mut groups = timed("group programs again", || resolver.group(&processes));
    groups.sort_by_key(|group| std::cmp::Reverse(group.total.memory_bytes));
    for group in &groups {
        println!(
            "{:?} {} [{}] icon {} {:?}",
            group.program.kind,
            group.program.name,
            group.program.key,
            group.program.icon.is_some(),
            group.total
        );
        group.roots.iter().for_each(|node| print_node(node, 1));
    }
    let known_names = leftovers::KnownNames::collect(&environment, &catalog);
    for software in catalog.software.iter().filter(|software| software.menu_state == MenuState::Visible) {
        println!(
            "{} | {:?} | icon {:?} | {:?} bytes",
            software.name, software.origin, software.icon, software.installed_bytes
        );
        for leftover in leftovers::find_for(&environment, software, &known_names) {
            println!(
                "    {:?} {} MiB {}",
                leftover.kind,
                leftover.usage.bytes >> 20,
                leftover.path.display()
            );
        }
    }

    for item in timed("cleanup", || cleanup::scan(&environment, &catalog)) {
        println!(
            "{:?} safe={} {} MiB {:?} days {}",
            item.kind,
            item.is_safe,
            item.bytes >> 20,
            item.age_in_days,
            item.title
        );
    }
    println!("{:?}", boot_times());
    println!(
        "system services: {:?}",
        timed("services", || list(ServiceScope::System)).map(|services| services.len())
    );
    println!("user services: {:?}", list(ServiceScope::User).map(|services| services.len()));
    for entry in autostart::list(&environment, "tr") {
        println!(
            "autostart {} enabled={} system={}",
            entry.entry.name, entry.is_enabled, entry.is_system_entry
        );
    }
    println!("autostart supported: {}", autostart::is_supported(&environment));
}

fn print_node(node: &ProcessNode, depth: usize) {
    println!("{}{} {}", "    ".repeat(depth), node.process.pid, node.process.name);
    node.children.iter().for_each(|child| print_node(child, depth + 1));
}

fn timed<Output>(name: &str, action: impl FnOnce() -> Output) -> Output {
    let start = Instant::now();
    let output = action();
    println!("--- {name}: {:?}", start.elapsed());
    output
}

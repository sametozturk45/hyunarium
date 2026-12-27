//! Prints what the newer modules read from this computer. Changes nothing.

use std::time::Instant;

use hyunarium_system::store::{self, Store};
use hyunarium_system::{Environment, containers, network, power, problems, snapshots, space, updates};

fn main() {
    let environment = Environment::from_host();
    let start = Instant::now();
    let store = Store::load(&environment, "tr");
    println!("store: {} applications, {:?}, {:?}", store.applications.len(), store.warning, start.elapsed());
    for application in store.search("obs").into_iter().take(4) {
        println!(
            "  {} — {} {:?} {:?}",
            application.name,
            application.summary,
            application.offers,
            application.screenshots.len()
        );
    }
    let start = Instant::now();
    println!("packages: {}, {:?}", store::search_packages(&environment, "fastfetch").len(), start.elapsed());

    let start = Instant::now();
    let report = updates::check(&environment);
    println!("updates: {} {:?} {:?}", report.updates.len(), report.errors, start.elapsed());
    println!("  restart {}, waiting files {}", report.needs_restart_now, report.pending_configuration.len());
    println!(
        "snapshots: {} {} {:?}",
        snapshots::is_available(),
        snapshots::is_made_by_package_manager(),
        snapshots::list(false).err()
    );

    let start = Instant::now();
    let found = problems::find();
    println!("problems: {:?}", start.elapsed());
    for crash in &found.crashes {
        println!("  crash {} ×{} signal {}", crash.program, crash.count, crash.signal);
    }
    for error in found.errors.iter().take(15) {
        println!("  {} ×{}: {}", error.source, error.count, error.message);
    }
    println!("  logins {:?}, services {}", found.refused_logins.len(), found.failed_services.len());

    let ports = network::open_ports().unwrap_or_default();
    for port in ports.iter().filter(|port| port.exposure != network::Exposure::ThisComputer) {
        println!(
            "  {}/{} {:?} {:?} {:?}",
            port.number, port.protocol, port.exposure, port.program, port.container_address
        );
    }
    println!("firewall {:?}, power {:?}", network::firewall(), power::read());
    if let Some(engine) = containers::engine() {
        match containers::read(engine) {
            Ok(all) => println!(
                "{engine:?}: {} containers, {} images, {} volumes, cache {} / {}",
                all.containers.len(),
                all.images.len(),
                all.volumes.len(),
                all.unused_build_cache_bytes,
                all.build_cache_bytes
            ),
            Err(error) => println!("{error}"),
        }
    }
    let start = Instant::now();
    if let Ok(tree) = space::scan(&environment.home, &space::Progress::default()) {
        println!("space: {} bytes, {} files, {:?}", tree.bytes, tree.file_count, start.elapsed());
        for folder in tree.folders.iter().take(6) {
            println!("  {} {}", folder.name, folder.bytes);
        }
    }
}

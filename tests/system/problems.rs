use std::time::{Duration, Instant};

use hyunarium_system::alerts::{Alert, AlertWatcher};
use hyunarium_system::containers::{Engine, parse_containers, parse_size};
use hyunarium_system::monitor::{GraphicsReading, Snapshot};
use hyunarium_system::power::{PowerProfile, parse_power_profiles};
use hyunarium_system::problems::{parse_crashes, parse_journal};
use hyunarium_system::settings::{Appearance, Settings};
use hyunarium_tests::TemporaryHome;

#[test]
fn groups_crashes_by_program() {
    let crashes = parse_crashes(
        r#"[{"time":1000000,"exe":"/usr/bin/a","sig":6},{"time":3000000,"exe":"/usr/bin/b","sig":11},
            {"time":5000000,"exe":"/usr/bin/a","sig":11},{"time":9000000,"exe":null}]"#,
    );
    assert_eq!(crashes.len(), 2);
    assert_eq!(
        (crashes[0].program.as_str(), crashes[0].count, crashes[0].signal, crashes[0].last_at),
        ("a", 2, 11, 5)
    );
    assert!(parse_crashes("").is_empty());
}

#[test]
fn groups_messages_that_only_differ_in_numbers() {
    let errors = parse_journal(
        "{\"MESSAGE\":\"usb 1-2: error -71\",\"SYSLOG_IDENTIFIER\":\"kernel\",\"__REALTIME_TIMESTAMP\":\"1000000\"}\n\
         {\"MESSAGE\":\"usb 3-4: error -32\",\"SYSLOG_IDENTIFIER\":\"kernel\",\"__REALTIME_TIMESTAMP\":\"2000000\"}\n\
         {\"MESSAGE\":[104,105],\"_COMM\":\"tool\"}\nnot json\n",
    );
    assert_eq!(errors.len(), 2);
    assert_eq!((errors[0].count, errors[0].message.as_str()), (2, "usb 3-4: error -32"));
    assert_eq!((errors[1].source.as_str(), errors[1].message.as_str()), ("tool", "hi"));
}

#[test]
fn leaves_out_memory_dumps_of_the_kernel() {
    let entry = |source: &str, message: &str| {
        format!("{{\"MESSAGE\":\"{message}\",\"SYSLOG_IDENTIFIER\":\"{source}\"}}\n")
    };
    let journal = [
        entry("kernel", "RAX: 0000000000000000 RBX: ffff8881"),
        entry("kernel", "do_syscall_64+0x5f/0x90"),
        entry("kernel", "Free swap  = 20680416kB"),
        entry("kernel", "BUG: unable to handle page fault"),
        entry("tool", "Tainted: but not from the kernel"),
    ];
    let mut messages: Vec<String> =
        parse_journal(&journal.concat()).into_iter().map(|error| error.message).collect();
    messages.sort();
    assert_eq!(messages, ["BUG: unable to handle page fault", "Tainted: but not from the kernel"]);
}

#[test]
fn warns_about_lasting_heat_only_once() {
    let settings = Settings { hot_temperature: 80.0, ..Settings::default() };
    let mut snapshot = Snapshot::default();
    let mut watcher = AlertWatcher::default();
    let start = Instant::now();
    let mut check = |celsius: f32, seconds: u64| {
        snapshot.processor.temperature = Some(celsius);
        watcher.check_temperatures(&snapshot, &settings, start + Duration::from_secs(seconds))
    };
    assert!(check(95.0, 0).is_empty());
    assert!(check(70.0, 10).is_empty());
    assert!(check(95.0, 15).is_empty());
    assert!(check(95.0, 30).is_empty());
    assert_eq!(check(95.0, 40), [Alert::HotProcessor { celsius: 95.0 }]);
    assert!(check(95.0, 60).is_empty());
    assert_eq!(check(95.0, 7 * 60 * 60).len(), 1);
}

#[test]
fn warns_again_when_graphics_memory_fills_up_again() {
    const GIGABYTE: u64 = 1024 * 1024 * 1024;
    let settings = Settings::default();
    let mut watcher = AlertWatcher::default();
    let start = Instant::now();
    let mut check = |used: u64, total: u64, minutes: u64| {
        let card = GraphicsReading {
            memory_used: Some(used * GIGABYTE),
            memory_total: Some(total * GIGABYTE),
            ..GraphicsReading::default()
        };
        let snapshot = Snapshot { graphics: vec![card], ..Snapshot::default() };
        watcher.check_graphics_memory(&snapshot, &settings, start + Duration::from_secs(minutes * 60)).len()
    };
    // Graphics inside the processor.
    assert_eq!(check(2, 2, 0), 0);
    assert_eq!(check(10, 16, 0), 0);
    assert_eq!(check(16, 16, 0), 1);
    assert_eq!(check(16, 16, 1), 0);
    // Emptied for a moment only.
    assert_eq!(check(4, 16, 2), 0);
    assert_eq!(check(16, 16, 3), 0);
    assert_eq!(check(4, 16, 11), 0);
    assert_eq!(check(16, 16, 12), 1);
}

#[test]
fn keeps_settings_and_ignores_damaged_ones() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    assert_eq!(Settings::load(&environment), Settings::default());
    let settings = Settings {
        appearance: Appearance::Light,
        stays_in_tray: true,
        hot_temperature: 75.0,
        ..Settings::default()
    };
    settings.save(&environment).expect("saved");
    assert_eq!(Settings::load(&environment), settings);
    assert_eq!(Settings::parse(r#"{"hot_temperature":5000,"appearance":7"#), Settings::default());
    assert_eq!(Settings::parse(r#"{"hot_temperature":5000}"#).hot_temperature, 90.0);
}

#[test]
fn reads_power_profiles() {
    let profiles =
        parse_power_profiles("  performance:\n    CpuDriver:\tamd\n\n* balanced:\n\n  power-saver:\n");
    assert_eq!(profiles.active, Some(PowerProfile::Balanced));
    assert_eq!(profiles.available, [PowerProfile::Saver, PowerProfile::Balanced, PowerProfile::Performance]);
}

#[test]
fn reads_containers_and_their_space() {
    let containers = parse_containers(
        Engine::Docker,
        r#"{"ID":"a1","Names":"shop-db-1","Image":"mariadb","Labels":"x=y,com.docker.compose.project=shop","State":"running","Status":"Up 2 hours","Ports":"0.0.0.0:3306->3306/tcp, [::]:3306->3306/tcp"}"#,
        r#"{"Images":[{"ID":"i","Repository":"mariadb","Tag":"<none>","Size":"15.04MB","UniqueSize":"1MB","Containers":"1"}],
            "Volumes":[{"Name":"v","Links":"0","Size":"2GB","Labels":"com.docker.volume.anonymous="}],
            "BuildCache":[{"Size":"1GB","InUse":"false","Shared":"false"},{"Size":"2GB","InUse":"false","Shared":"true"}]}"#,
    )
    .expect("containers");
    assert_eq!(containers.containers[0].project.as_deref(), Some("shop"));
    assert_eq!(containers.containers[0].ports, ["3306"]);
    assert_eq!((containers.images[0].name.as_str(), containers.images[0].bytes), ("mariadb", 15_040_000));
    assert!(containers.volumes[0].is_anonymous && !containers.volumes[0].is_used);
    assert_eq!(
        (containers.build_cache_bytes, containers.unused_build_cache_bytes),
        (3_000_000_000, 1_000_000_000)
    );
    assert_eq!(parse_size("8.192kB"), 8192);
}

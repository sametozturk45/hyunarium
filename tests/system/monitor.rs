use hyunarium_system::hardware::{count_cores, find_pci_name, parse_distribution_name};
use hyunarium_system::monitor::{
    SensorKind, parse_compressed_swap, parse_cpu_times, parse_disk_counters, parse_memory,
    parse_network_counters, read_sensor_devices_in,
};
use hyunarium_tests::TemporaryHome;

#[test]
fn processor_load_is_the_busy_share_between_two_readings() {
    let before = parse_cpu_times("cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 100 0 100 800 0 0 0 0 0 0\nintr 1\n");
    let after = parse_cpu_times("cpu  125 0 100 875 0 0 0 0 0 0\ncpu0 200 0 100 800 0 0 0 0 0 0\nintr 1\n");
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].usage_since(&before[0]), 25.0);
    assert_eq!(after[1].usage_since(&before[1]), 100.0);
    assert_eq!(after[1].usage_since(&after[1]), 0.0);
}

#[test]
fn memory_is_reported_in_bytes() {
    let memory = parse_memory(
        "MemTotal: 1000 kB\nMemFree: 1 kB\nMemAvailable: 400 kB\nSwapTotal: 10 kB\nSwapFree: 4 kB\n",
    );
    assert_eq!(memory.used(), 600 * 1024);
    assert_eq!(memory.swap_used(), 6 * 1024);
}

#[test]
fn every_device_has_its_own_counters() {
    let network =
        "Inter-| Receive\n face |bytes\n    lo: 5 0 0 0 0 0 0 0 5 0\n  eth0: 70 1 0 0 0 0 0 0 30 1\n";
    let networks = parse_network_counters(network);
    assert_eq!(networks.len(), 2);
    assert_eq!((networks[1].0.as_str(), networks[1].1.incoming, networks[1].1.outgoing), ("eth0", 70, 30));

    let disks = parse_disk_counters(" 259 0 nvme0n1 10 0 2 30 20 0 4 60 0 45 90 0 0 0 0 1 2\n");
    let (name, counters) = &disks[0];
    assert_eq!(name, "nvme0n1");
    assert_eq!((counters.transferred.incoming, counters.transferred.outgoing), (1024, 2048));
    assert_eq!((counters.operations, counters.waiting_time, counters.busy_time), (30, 90, 45));
}

#[test]
fn compressed_swap_is_the_memory_it_really_takes() {
    let swap = parse_compressed_swap("6073401344 2484007276 2610442240 0 3354525696").expect("numbers");
    assert_eq!((swap.original_bytes, swap.used_bytes), (6_073_401_344, 2_610_442_240));
    assert_eq!(parse_compressed_swap(""), None);
}

#[test]
fn sensors_skip_impossible_values_and_calculate_the_fan_duty() {
    let home = TemporaryHome::new();
    for (name, content) in [
        ("name", "nct6799\n"),
        ("temp1_input", "45500\n"),
        ("temp1_label", "CPUTIN\n"),
        ("temp1_crit", "95000\n"),
        ("temp2_input", "-128000\n"),
        ("fan2_input", "1200\n"),
        ("pwm2", "51\n"),
    ] {
        home.write(&format!("hwmon0/{name}"), content);
    }
    home.write("hwmon1/name", "empty\n");

    let devices = read_sensor_devices_in(&home.path);
    assert_eq!(devices.len(), 1);
    let readings = &devices[0].readings;
    assert_eq!(readings.len(), 2);
    assert_eq!(
        (readings[0].label.as_str(), readings[0].value, readings[0].limit),
        ("CPUTIN", 45.5, Some(95.0))
    );
    assert_eq!(
        (readings[1].kind, readings[1].value, readings[1].duty),
        (SensorKind::Fan, 1200.0, Some(20.0))
    );
}

#[test]
fn finds_device_names_below_the_right_vendor() {
    let database = "1001  Other\n\t7550  Wrong\n1002  AMD\n# note\n\t1234  Old\n\t7550  Navi 48 [Radeon RX 9070]\n\t\t1da2 e490  Card\n8086  Intel\n\t0001  Chip\n";
    assert_eq!(find_pci_name(database, "1002", "7550").as_deref(), Some("Radeon RX 9070"));
    assert_eq!(find_pci_name(database, "8086", "0001").as_deref(), Some("Chip"));
    assert_eq!(find_pci_name(database, "1002", "0001"), None);
}

#[test]
fn reads_distribution_and_cores() {
    assert_eq!(parse_distribution_name("NAME=x\nPRETTY_NAME=\"Arch Linux\"\n"), "Arch Linux");
    let block = |core: u32| format!("physical id\t: 0\ncore id\t\t: {core}\n");
    assert_eq!(count_cores(&[block(0), block(1), block(0), block(1)].join("\n")), 2);
}

#[test]
fn memory_modules_come_from_filled_slots_only() {
    let modules = hyunarium_system::hardware::parse_memory_modules(
        "MEMORY_ARRAY_NUM_DEVICES=2\nMEMORY_DEVICE_0_PRESENT=0\nMEMORY_DEVICE_0_TYPE=Unknown\n\
         MEMORY_DEVICE_1_SIZE=17179869184\nMEMORY_DEVICE_1_TYPE=DDR5\nMEMORY_DEVICE_1_TYPE_DETAIL=Synchronous\n\
         MEMORY_DEVICE_1_SPEED_MTS=5600\nMEMORY_DEVICE_1_CONFIGURED_SPEED_MTS=4800\n\
         MEMORY_DEVICE_1_MANUFACTURER=Unknown\n",
    );
    assert_eq!(modules.len(), 1);
    assert_eq!((modules[0].kind.as_str(), modules[0].speed), ("DDR5", Some(4800)));
    assert_eq!(modules[0].manufacturer, "");
}

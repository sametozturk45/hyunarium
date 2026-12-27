use hyunarium_system::storage::{apply_nvme_attributes, parse_disks, parse_mounts};

#[test]
fn a_device_is_listed_once_with_its_shortest_folder() {
    let mounts = parse_mounts(
        "proc /proc proc rw 0 0\n/dev/sda2 /home btrfs rw 0 0\n/dev/sda2 / btrfs rw 0 0\n/dev/sdb1 /run/media/My\\040Disk ext4 rw 0 0\n/dev/loop0 /snap/x squashfs ro 0 0\n",
    );
    let folders: Vec<String> = mounts.iter().map(|(_, folder, _)| folder.display().to_string()).collect();
    assert_eq!(folders, ["/", "/run/media/My Disk"]);
}

#[test]
fn reads_disk_health_from_udisks() {
    let objects = r#"{"type":"a{oa{sa{sv}}}","data":[{
        "/drives/fast":{
            "org.freedesktop.UDisks2.Drive":{"Model":{"type":"s","data":"SSD"},"Size":{"type":"t","data":1000}},
            "org.freedesktop.UDisks2.NVMe.Controller":{
                "SmartCriticalWarning":{"type":"as","data":[]},"SmartUpdated":{"type":"t","data":5},
                "SmartPowerOnHours":{"type":"t","data":42},"SmartTemperature":{"type":"q","data":313}}},
        "/drives/usb":{"org.freedesktop.UDisks2.Drive":{"Model":{"type":"s","data":"Stick"},
            "Size":{"type":"t","data":5},"ConnectionBus":{"type":"s","data":"usb"}}},
        "/drives/empty":{"org.freedesktop.UDisks2.Drive":{"Size":{"type":"t","data":0}}},
        "/block":{"org.freedesktop.UDisks2.Block":{}}}]}"#;
    let mut disks = parse_disks(objects).expect("disks");
    assert_eq!(disks.len(), 2);
    let disk = &mut disks[0].1;
    assert_eq!((disk.is_healthy, disk.power_on_hours), (Some(true), Some(42)));
    assert_eq!(disk.temperature.map(f32::round), Some(40.0));

    apply_nvme_attributes(
        disk,
        r#"{"data":[{"percent_used":{"type":"y","data":3},"total_data_written":{"type":"t","data":9}}]}"#,
    );
    assert_eq!((disk.wear_percent, disk.written_bytes, disk.read_bytes), (Some(3), Some(9), None));

    let stick = &disks[1].1;
    assert!(stick.is_removable && stick.is_healthy.is_none());
}

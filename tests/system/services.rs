use hyunarium_system::Error;
use hyunarium_system::autostart;
use hyunarium_system::services::{
    ServiceChange, ServiceScope, StartMode, change, parse_boot_times, parse_duration, parse_services,
};
use hyunarium_tests::TemporaryHome;

#[test]
fn joins_unit_files_with_running_units() {
    let services = parse_services(
        ServiceScope::System,
        r#"[{"unit_file":"sshd.service","state":"enabled"},{"unit_file":"getty@.service","state":"enabled"},
            {"unit_file":"cups.service","state":"disabled"},{"unit_file":"old.service","state":"alias"}]"#,
        r#"[{"unit":"sshd.service","load":"loaded","active":"active","sub":"running","description":"SSH"},
            {"unit":"gone.service","load":"not-found","active":"inactive","sub":"dead","description":"gone"},
            {"unit":"broken.service","load":"loaded","active":"failed","sub":"failed","description":"Broken"}]"#,
        "1.500s sshd.service\n 20ms cups.service\n",
    )
    .expect("services");
    let names: Vec<&str> = services.iter().map(|service| service.name.as_str()).collect();
    assert_eq!(names, ["broken", "cups", "sshd"]);
    assert!(services[0].has_failed);
    assert_eq!((services[1].start_mode, services[1].is_running), (StartMode::Disabled, false));
    assert_eq!((services[2].start_mode, services[2].is_running), (StartMode::Enabled, true));
    assert_eq!(services[2].startup_milliseconds, Some(1500));
}

#[test]
fn parses_durations_and_boot_times() {
    assert_eq!(parse_duration("2min 12.936s"), Some(132_936));
    assert_eq!(parse_duration("850ms"), Some(850));
    assert_eq!(parse_duration("soon"), None);
    let times = parse_boot_times(
        "Startup finished in 31.131s (firmware) + 2.847s (kernel) + 10.082s (userspace) = 44.060s \nx",
    )
    .expect("times");
    assert_eq!(
        (times.firmware, times.loader, times.kernel, times.total),
        (Some(31_131), None, Some(2847), 44_060)
    );
}

#[test]
fn essential_services_are_never_stopped() {
    for name in ["dbus-broker", "sddm", "systemd-logind", "user@1000"] {
        assert!(matches!(change(ServiceScope::System, name, ServiceChange::Stop), Err(Error::Refused(_))));
    }
}

#[test]
fn system_autostart_entries_are_switched_off_by_an_own_copy() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let system_path =
        home.write("system/xdg/autostart/tool.desktop", "[Desktop Entry]\nName=Tool\nExec=true\n");
    home.write(".config/autostart/mine.desktop", "[Desktop Entry]\nName=Mine\nExec=true\nHidden=true\n");

    let entries = autostart::list(&environment, "tr");
    assert_eq!(entries.len(), 2);
    assert!(!entries[0].is_enabled);
    assert!(entries[1].is_enabled && entries[1].is_system_entry);

    autostart::set_enabled(&environment, &entries[1], false).expect("switch off");
    autostart::set_enabled(&environment, &entries[0], true).expect("switch on");
    let entries = autostart::list(&environment, "tr");
    assert!(entries[0].is_enabled);
    assert!(!entries[1].is_enabled && !entries[1].is_system_entry);
    assert!(system_path.exists());

    autostart::remove(&environment, &entries[0]).expect("remove");
    assert_eq!(autostart::list(&environment, "tr").len(), 1);
    assert!(home.path.join(".local/share/Trash/files/mine.desktop").exists());
}

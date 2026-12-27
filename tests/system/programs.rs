use std::path::PathBuf;
use std::sync::Arc;

use hyunarium_system::applications::Catalog;
use hyunarium_system::icons::IconFinder;
use hyunarium_system::processes::{Process, ProcessOrigin, program_name};
use hyunarium_system::programs::{ProgramGroup, ProgramResolver, unit_application_names};
use hyunarium_system::steam::SteamApplication;
use hyunarium_tests::TemporaryHome;

fn process(pid: u32, parent_pid: u32, origin: ProcessOrigin) -> Process {
    Process {
        pid,
        parent_pid,
        name: program_name("thread", &origin),
        command: origin.arguments.join(" "),
        user: "me".to_owned(),
        is_own: true,
        cpu_usage: 1.0,
        graphics_usage: None,
        graphics_memory_bytes: 0,
        memory_bytes: 10,
        disk_rate: None,
        thread_count: 1,
        origin: Arc::new(origin),
        started_at: u64::from(pid),
    }
}

fn running(program: &str) -> ProcessOrigin {
    ProcessOrigin {
        arguments: vec![program.to_owned()],
        executable: Some(PathBuf::from(program)),
        ..ProcessOrigin::default()
    }
}

fn names(groups: &[ProgramGroup]) -> Vec<(String, usize)> {
    let mut names: Vec<(String, usize)> =
        groups.iter().map(|group| (group.program.name.clone(), group.processes().len())).collect();
    names.sort();
    names
}

#[test]
fn processes_are_joined_into_the_programs_people_know() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    for (id, name) in [("brave", "Brave"), ("brave-origin", "Brave Origin")] {
        home.write(
            &format!("system/share/applications/{id}.desktop"),
            &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={id}\n"),
        );
    }
    let icons = IconFinder::new(&environment, "");
    let mut catalog = Catalog::load_with(&environment, "tr", &[], &icons);
    catalog.steam = vec![SteamApplication { id: "7".into(), name: "Palworld".into(), ..Default::default() }];

    let game = |program: &str| ProcessOrigin {
        steam_application_id: Some("7".to_owned()),
        wine_prefix: Some(home.path.join("compatdata/7/pfx")),
        ..running(program)
    };
    let metin = |program: &str| ProcessOrigin {
        wine_prefix: Some(home.path.join("Games/Aspar2/pfx")),
        ..running(program)
    };
    let processes = [
        process(1, 0, running("/usr/lib/systemd/systemd")),
        process(2, 1, running("Hyprland")),
        // Same file name, told apart by the folder.
        process(10, 2, running("/opt/brave-origin-bin/brave")),
        process(11, 10, running("/opt/brave-origin-bin/brave")),
        process(12, 11, running("/usr/bin/cat")),
        process(20, 2, running("/opt/brave-bin/brave")),
        process(30, 2, game("/steam/reaper")),
        process(31, 30, game(r"S:\Palworld-Win64-Shipping.exe")),
        process(40, 1, metin(r"C:\Aspar2 Launcher.exe")),
        process(41, 1, metin("/proton/wineserver")),
        process(50, 1, running("/usr/bin/dockerd")),
        process(51, 1, running("/usr/bin/containerd-shim-runc-v2")),
        process(52, 51, running("mariadbd")),
    ];
    let mut resolver = ProgramResolver::new(&environment, Arc::new(catalog), icons);
    let groups = resolver.group(&processes);
    let expected = [
        ("Aspar2", 2),
        ("Brave", 1),
        ("Brave Origin", 3),
        ("Docker", 3),
        ("Hyprland", 1),
        ("Palworld", 2),
        ("systemd", 1),
    ];
    assert_eq!(names(&groups), expected.map(|(name, count)| (name.to_owned(), count)));

    let browser = groups.iter().find(|group| group.program.name == "Brave Origin").expect("group");
    assert_eq!(browser.roots.len(), 1);
    assert_eq!(browser.roots[0].children[0].children[0].process.pid, 12);
    assert_eq!((browser.total.memory_bytes, browser.total.cpu), (30, 3.0));
    assert_eq!(resolver.group(&processes).len(), groups.len(), "remembered answers are the same");
}

#[test]
fn units_name_the_application_they_were_started_for() {
    assert!(unit_application_names("app-discord-27185.scope").contains(&"discord".to_owned()));
    let flatpak = unit_application_names("app-flatpak-org.vinegarhq.Sober-123.scope");
    assert!(flatpak.contains(&"org.vinegarhq.Sober".to_owned()));
    assert!(
        unit_application_names(r"app-brave\x2dorigin@autostart.service").contains(&"brave-origin".to_owned())
    );
    assert!(unit_application_names("docker.service").is_empty());
}

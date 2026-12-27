use std::fs;
use std::os::unix::fs::symlink;
use std::time::{Duration, SystemTime};

use hyunarium_system::cleanup::{CleanupAction, CleanupItem, CleanupKind, clean};
use hyunarium_system::disk_usage::DiskUsage;
use hyunarium_system::leftovers::{KnownNames, find_abandoned};
use hyunarium_system::trash::{delete_permanently, empty_trash, ensure_deletable, move_to_trash};
use hyunarium_tests::{TemporaryHome, read};

#[test]
fn only_data_of_single_applications_can_be_deleted() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    for folder in
        [".config/app/x", ".cache/app", ".local/share/applications", ".local/share/app", ".config/autostart"]
    {
        fs::create_dir_all(home.path.join(folder)).expect("folder");
    }
    for allowed in [
        ".config/app",
        ".cache/app",
        ".local/share/app",
        ".config/app/x",
        ".oldtool",
        ".local/share/applications/x.desktop",
        ".config/autostart/x.desktop",
    ] {
        assert!(ensure_deletable(&environment, &home.path.join(allowed)).is_ok(), "{allowed}");
    }
    for refused in [
        "",
        ".config",
        ".local",
        ".local/share",
        ".cache",
        ".ssh",
        ".gnupg",
        "Documents",
        "Documents/x",
        ".local/share/applications",
        ".local/share/keyrings",
        ".config/systemd/user",
        ".config/hypr",
        ".config/../Documents",
        ".oldtool/inner",
        ".local/share/applications/mimeapps.list",
    ] {
        assert!(ensure_deletable(&environment, &home.path.join(refused)).is_err(), "{refused}");
    }
    for refused in ["/", "/etc", "/usr/share", "relative"] {
        assert!(ensure_deletable(&environment, refused.as_ref()).is_err(), "{refused}");
    }
}

#[test]
fn links_never_lead_a_deletion_outside() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let document = home.write("Documents/important", "x");
    home.write(".cache/app/file", "x");
    symlink(home.path.join("Documents"), home.path.join(".cache/link")).expect("link");
    symlink(home.path.join("Documents"), home.path.join(".cache/app/inner")).expect("link");

    // Through the link: refused. The link itself and folders with links: only the link goes.
    assert!(delete_permanently(&environment, &home.path.join(".cache/link/important")).is_err());
    delete_permanently(&environment, &home.path.join(".cache/link")).expect("link itself");
    delete_permanently(&environment, &home.path.join(".cache/app")).expect("folder");
    assert!(document.exists());
}

#[test]
fn trash_keeps_the_original_path_and_avoids_name_clashes() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    for _ in 0..2 {
        home.write(".config/Eski Uygulama/ayar", "x");
        move_to_trash(&environment, &home.path.join(".config/Eski Uygulama")).expect("trash");
    }
    let trash = home.path.join(".local/share/Trash");
    assert!(trash.join("files/Eski Uygulama/ayar").exists());
    assert!(trash.join("files/Eski Uygulama.2/ayar").exists());
    assert!(read(trash.join("info/Eski Uygulama.trashinfo")).contains("/.config/Eski%20Uygulama\n"));

    empty_trash(&environment).expect("empty");
    assert_eq!(fs::read_dir(trash.join("files")).expect("files").count(), 0);
    assert_eq!(fs::read_dir(trash.join("info")).expect("info").count(), 0);
}

#[test]
fn abandoned_data_is_old_and_resembles_nothing_installed() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let long_ago = SystemTime::now() - Duration::from_secs(100 * 24 * 60 * 60);
    for (name, is_old) in
        [("gone-game", true), ("fresh-tool", false), ("vlc", true), ("spotify-client", true), ("dconf", true)]
    {
        let file = home.write(&format!(".config/{name}/file"), "x");
        if is_old {
            for path in [file.as_path(), file.parent().expect("folder")] {
                fs::File::open(path).and_then(|file| file.set_modified(long_ago)).expect("time");
            }
        }
    }
    let known_names = KnownNames::from_names(["vlc", "spotify"].map(str::to_owned));
    let found = find_abandoned(&environment, &known_names, 60);
    let names: Vec<_> = found.iter().filter_map(|leftover| leftover.path.file_name()).collect();
    assert_eq!(names, ["gone-game"]);
}

#[test]
fn cleaning_continues_after_a_failure() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let cache = home.write(".cache/app/file", "x");
    let item = |path: &str| CleanupItem {
        kind: CleanupKind::ApplicationCache,
        action: CleanupAction::DeletePath(home.path.join(path)),
        title: String::new(),
        path: None,
        bytes: 10,
        age_in_days: None,
        is_safe: true,
    };
    let report = clean(&environment, &[item("Documents"), item(".cache/app")]);
    assert_eq!((report.freed_bytes, report.errors.len()), (10, 1));
    assert!(!cache.exists());
}

#[test]
fn sizes_do_not_follow_links() {
    let home = TemporaryHome::new();
    home.write("big/file", &"x".repeat(1 << 20));
    fs::create_dir(home.path.join("small")).expect("folder");
    symlink(home.path.join("big"), home.path.join("small/link")).expect("link");
    assert!(DiskUsage::of(&home.path.join("big")).bytes >= 1 << 20);
    assert!(DiskUsage::of(&home.path.join("small")).bytes < 1 << 16);
}

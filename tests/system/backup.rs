use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicU64;

use hyunarium_system::Environment;
use hyunarium_system::backup::{
    self, Backup, BackupItem, BackupPart, Content, MissingPackages, is_portable_system_file,
};
use hyunarium_tests::{TemporaryHome, read};

fn write_settings(home: &TemporaryHome) {
    home.write(".config/hypr/hyprland.conf", "gaps = 5");
    home.write(".config/hypr/Cache/big", "again");
    home.write(".zshrc", "alias l=ls");
    home.write(".local/bin/my-script", "#!/bin/sh");
    home.write(".config/chat/Local State", "{}");
    home.write(".config/chat/settings.json", "{\"theme\":\"dark\"}");
    home.write(".config/chat/Local Storage/data", "session");
    let key = home.write(".ssh/id", "secret");
    fs::set_permissions(key, fs::Permissions::from_mode(0o600)).expect("mode");
    symlink("hypr/hyprland.conf", home.path.join(".config/link")).expect("link");
}

/// Only the files of the fake home; the system files are those of the real computer.
fn items(environment: &Environment, parts: &[BackupPart]) -> Vec<BackupItem> {
    let items = backup::collect(environment).items;
    items.into_iter().filter(|item| parts.contains(&item.part)).collect()
}

fn create(home: &TemporaryHome, parts: &[BackupPart]) -> Backup {
    let environment = home.environment();
    let content = Content {
        items: items(&environment, parts),
        user_repository_packages: vec!["some-package".to_owned(), "--evil".to_owned()],
        ..Content::default()
    };
    backup::create(&environment, &content, &home.path, 1000, &AtomicU64::new(0)).expect("backup")
}

fn restore(home: &TemporaryHome, backup: &Backup, parts: &[BackupPart]) -> backup::RestoreOutcome {
    let items: Vec<BackupItem> =
        backup.content.items.iter().filter(|item| parts.contains(&item.part)).cloned().collect();
    backup::restore(&home.environment(), &backup.archive, &items, &MissingPackages::default(), &mut |_| {})
        .expect("restored")
}

const PERSONAL: [BackupPart; 3] = [BackupPart::Settings, BackupPart::ApplicationData, BackupPart::Keys];

#[test]
fn saves_settings_and_restores_them_elsewhere() {
    let (old, new) = (TemporaryHome::new(), TemporaryHome::new());
    write_settings(&old);
    let backup = create(&old, &PERSONAL);
    assert_eq!(backup.created_at, 1000);
    // A name that is an option for the package manager is dropped.
    assert_eq!(backup.content.user_repository_packages, ["some-package"]);
    assert_eq!(backup::find(&old.environment()), std::slice::from_ref(&backup));
    let mode = |path: &Path| fs::metadata(path).expect("file").permissions().mode() & 0o777;
    assert_eq!(mode(&backup.archive), 0o600);

    let outcome = restore(&new, &backup, &PERSONAL);
    assert_eq!(outcome.replaced_directory, None);
    assert_eq!(read(new.path.join(".config/hypr/hyprland.conf")), "gaps = 5");
    assert_eq!(read(new.path.join(".config/link")), "gaps = 5");
    assert_eq!(read(new.path.join(".zshrc")), "alias l=ls");
    assert_eq!(read(new.path.join(".local/bin/my-script")), "#!/bin/sh");
    assert_eq!(read(new.path.join(".config/chat/Local Storage/data")), "session");
    assert_eq!(mode(&new.path.join(".ssh/id")), 0o600);
    assert!(!new.path.join(".config/hypr/Cache").exists());
    // Nothing of the work in between is left.
    for (home, name) in [(&old, ".hyunarium-backup"), (&new, ".hyunarium-restore")] {
        assert!(!home.path.join(name).exists());
    }
}

#[test]
fn keeps_what_a_restore_replaces() {
    let home = TemporaryHome::new();
    write_settings(&home);
    let backup = create(&home, &PERSONAL);
    home.write(".config/hypr/hyprland.conf", "gaps = 99");
    home.write(".config/hypr/new.conf", "newer than the backup");
    fs::remove_file(home.path.join(".zshrc")).expect("removed");

    let outcome = restore(&home, &backup, &PERSONAL);
    assert_eq!(outcome.changed_file_count, 2);
    assert_eq!(read(home.path.join(".config/hypr/hyprland.conf")), "gaps = 5");
    assert_eq!(read(home.path.join(".config/hypr/new.conf")), "newer than the backup");
    assert_eq!(read(home.path.join(".zshrc")), "alias l=ls");
    let replaced = outcome.replaced_directory.expect("replaced files");
    assert_eq!(read(replaced.join(".config/hypr/hyprland.conf")), "gaps = 99");
    // The same again changes nothing.
    assert_eq!(restore(&home, &backup, &PERSONAL), backup::RestoreOutcome::default());
}

#[test]
fn private_data_only_returns_when_chosen() {
    let (old, new) = (TemporaryHome::new(), TemporaryHome::new());
    write_settings(&old);
    let suggested = |item: &BackupItem| item.is_suggested();
    assert!(items(&old.environment(), &[BackupPart::Settings]).iter().all(suggested));
    let private = [BackupPart::ApplicationData, BackupPart::Keys];
    assert!(!items(&old.environment(), &private).iter().any(suggested));

    let backup = create(&old, &PERSONAL);
    restore(&new, &backup, &[BackupPart::Settings]);
    assert!(new.path.join(".config/chat/settings.json").exists());
    assert!(!new.path.join(".config/chat/Local Storage").exists());
    assert!(!new.path.join(".ssh").exists());
}

#[test]
fn a_manipulated_backup_reaches_nothing_else() {
    let home = TemporaryHome::new();
    home.write(
        "work/hyunarium.json",
        r#"{"format":1,"created_at":1,"packages":{"pacman":["good","-U","a b"]},"services":["x.service;rm"],"items":[
            {"part":"settings","path":"../outside","bytes":1,"file_count":1},
            {"part":"settings","path":"/absolute","bytes":1,"file_count":1},
            {"part":"system","path":"etc/shadow","bytes":1,"file_count":1},
            {"part":"system","path":"etc/udev/rules.d/../../fstab","bytes":1,"file_count":1},
            {"part":"settings","path":".zshrc","bytes":1,"file_count":1}]}"#,
    );
    let archive = home.path.join("x.hyunarium.tar.zst");
    let status = Command::new("tar")
        .args(["--create", "--zstd", "--file"])
        .arg(&archive)
        .arg("--directory")
        .arg(home.path.join("work"))
        .arg("hyunarium.json")
        .status();
    assert!(status.expect("tar").success());
    let content = backup::read(&archive).expect("readable").content;
    let paths: Vec<&Path> = content.items.iter().map(|item| item.path.as_path()).collect();
    assert_eq!(paths, [Path::new(".zshrc")]);
    assert_eq!(content.packages[0].names, ["good"]);
    assert!(content.services.is_empty());

    let unknown = BackupItem { part: BackupPart::Settings, path: ".bashrc".into(), bytes: 1, file_count: 1 };
    let missing = MissingPackages::default();
    assert!(backup::restore(&home.environment(), &archive, &[unknown], &missing, &mut |_| {}).is_err());
    fs::write(&archive, "broken").expect("written");
    assert!(backup::read(&archive).is_err());
}

#[test]
fn only_settings_that_fit_other_computers_are_restored() {
    for path in ["etc/hosts", "etc/udev/rules.d/99-x.rules", "etc/systemd/system/my.service"] {
        assert!(is_portable_system_file(Path::new(path)), "{path}");
    }
    for path in [
        "etc/fstab",
        "etc/shadow",
        "etc/mkinitcpio.conf",
        "etc/systemd/system/multi-user.target.wants/a.service",
        "etc/conf.d/snapper",
        "etc/hosts/../fstab",
        "usr/bin/sh",
    ] {
        assert!(!is_portable_system_file(Path::new(path)), "{path}");
    }
}

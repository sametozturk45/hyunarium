use hyunarium_system::packages::{
    PackageManager, Pacman, ensure_not_essential, is_essential, parse_dpkg_packages,
    parse_flatpak_applications, parse_rpm_packages, parse_simulated_removals, parse_zypper_unneeded,
};
use hyunarium_tests::TemporaryHome;

#[test]
fn reads_the_pacman_database() {
    let home = TemporaryHome::new();
    home.write(
        "db/my-app-1.0-2/desc",
        "%NAME%\nmy-app\n\n%VERSION%\n1.0-2\n\n%DESC%\nAn app\n\n%SIZE%\n2048\n\n%INSTALLDATE%\n77\n",
    );
    home.write("db/my-app-1.0-2/files", "%FILES%\nusr/\nusr/share/applications/my.desktop\nusr/bin/my\n");
    home.write("db/lib-1-1/desc", "%NAME%\nlib\n\n%VERSION%\n1-1\n\n%REASON%\n1\n");
    home.write("db/ALPM_DB_VERSION", "9\n");
    let pacman = Pacman::new(home.path.join("db"), home.path.join("cache"));

    let mut packages = pacman.installed().expect("packages");
    packages.sort_by(|left, right| left.name.cmp(&right.name));
    assert_eq!(packages.len(), 2);
    assert!(!packages[0].is_explicit);
    assert!(packages[1].is_explicit);
    assert_eq!((packages[1].installed_bytes, packages[1].installed_at), (2048, Some(77)));

    let owners = pacman.desktop_file_owners(&packages).expect("owners");
    assert_eq!(owners[std::path::Path::new("/usr/share/applications/my.desktop")], "my-app");
}

#[test]
fn reads_dpkg_output() {
    let packages = parse_dpkg_packages(
        "ii \tvlc\t3.0\t10\tPlayer\nrc \told\t1\t5\tRemoved\nii \tlibx\t1\t1\tLibrary\n",
        "vlc\n",
    );
    assert_eq!(packages.len(), 2);
    assert_eq!((packages[0].installed_bytes, packages[0].is_explicit), (10240, true));
    assert!(!packages[1].is_explicit);
    let simulation = "Reading...\nRemv vlc [3.0]\nPurg vlc:amd64 [3.0]\nPurg libx [1]\nConf x\n";
    assert_eq!(parse_simulated_removals(simulation), ["vlc", "libx"]);
}

#[test]
fn reads_rpm_zypper_and_flatpak_output() {
    let packages = parse_rpm_packages(
        "vim\t9-1\t5\t10\tEditor\ngpg-pubkey\t1\t0\t1\tkey\nlib\t1\t1\t1\tx\n",
        Some("vim\n"),
    );
    assert_eq!(packages.iter().map(|package| package.is_explicit).collect::<Vec<_>>(), [true, false]);

    assert_eq!(parse_zypper_unneeded("S | Repo | Name | V\n--+--\ni | main | libold | 1\n"), ["libold"]);

    let packages = parse_flatpak_applications("org.x.App\tApp\t1.7\t18.5\u{a0}MB\tflathub\tText\n");
    assert_eq!(packages[0].title.as_deref(), Some("App"));
    assert_eq!(packages[0].installed_bytes, 18_500_000);
}

#[test]
fn essential_packages_are_protected() {
    for name in ["linux", "linux-cachyos-lts", "linux-image-6.1", "systemd", "glibc", "sudo", "pacman"] {
        assert!(is_essential(name), "{name}");
    }
    for name in ["vlc", "linux-cachyos-headers", "linux-mod-organizer", "systemd-ui"] {
        assert!(!is_essential(name), "{name}");
    }
    assert!(ensure_not_essential(&["vlc".to_owned(), "glibc".to_owned()]).is_err());
}

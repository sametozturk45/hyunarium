use hyunarium_system::packages::{
    parse_apt_updates, parse_dnf_updates, parse_flatpak_updates, parse_pacman_search, parse_pacman_updates,
    parse_zypper_updates,
};
use hyunarium_system::snapshots::{SnapshotKind, parse_snapshots};
use hyunarium_system::updates::{pending_configuration, takes_effect_after_restart};
use hyunarium_tests::TemporaryHome;

#[test]
fn reads_updates_of_every_package_manager() {
    let pacman =
        parse_pacman_updates("zstd 1.6.0-2 -> 1.6.0-3\nanydesk-bin 8.1.1-2 -> 8.1.1-3 [1d18h]\n:: note\n");
    assert_eq!(pacman.len(), 2);
    assert_eq!((pacman[1].name.as_str(), pacman[1].new_version.as_str()), ("anydesk-bin", "8.1.1-3"));

    let apt = parse_apt_updates(
        "Listing...\nvim/jammy-updates,jammy-security 2:8.2-2 amd64 [upgradable from: 2:8.2-1]\n",
    );
    assert_eq!(apt.len(), 1);
    assert_eq!((apt[0].name.as_str(), apt[0].installed_version.as_str()), ("vim", "2:8.2-1"));

    let dnf = parse_dnf_updates(
        "\nvim-minimal.x86_64   2:9.1.1-1.fc41   updates\nObsoleting Packages\nold.noarch 1 updates\n",
    );
    assert_eq!(dnf.len(), 1);
    assert_eq!(dnf[0].name, "vim-minimal");

    let zypper = parse_zypper_updates(
        "S | Repository | Name | Current Version | Available Version | Arch\n--+---\nv | oss | bash | 5.2-1 | 5.3-1 | x86_64\n",
    );
    assert_eq!((zypper[0].name.as_str(), zypper[0].new_version.as_str()), ("bash", "5.3-1"));

    let flatpak =
        parse_flatpak_updates("org.a.B\tB\t2.0\t15.1 MB\norg.gl.x\tx\t\t10 MB\norg.gl.x\tx\t\t5 MB\n\n");
    assert_eq!(flatpak.len(), 2);
    assert_eq!(flatpak[1].download_bytes, Some(15_000_000));
}

#[test]
fn reads_search_results_once_per_package() {
    let found = parse_pacman_search(
        "cachyos/vlc 3-2 [installed]\n    Player\nextra/vlc 3-1 [installed: 3-2]\n    Older\nextra/vlc-cli 3-1\n    Command line\n",
    );
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].repository.as_str(), found[0].description.as_str()), ("cachyos", "Player"));
    assert!(found[0].is_installed && !found[1].is_installed);
}

#[test]
fn knows_what_needs_a_restart() {
    for name in ["linux-cachyos", "systemd", "nvidia-utils", "amd-ucode"] {
        assert!(takes_effect_after_restart(name), "{name}");
    }
    for name in ["firefox", "linux-api-headers", "util-linux"] {
        assert!(!takes_effect_after_restart(name), "{name}");
    }
}

#[test]
fn finds_configuration_that_waits_for_the_user() {
    let home = TemporaryHome::new();
    home.write("etc/pacman.conf", "");
    let waiting = home.write("etc/pacman.d/mirrorlist.pacnew", "");
    assert_eq!(pending_configuration(&home.path.join("etc")), [waiting]);
}

#[test]
fn reads_snapshots_newest_first() {
    let json = r#"{"root":[
        {"number":0,"type":"single","date":"","description":"current","cleanup":""},
        {"number":7,"type":"pre","date":"2026-12-26 01:58:00","description":"pacman -Syu","cleanup":"number","used-space":4096},
        {"number":8,"type":"post","date":"2026-12-26 01:59:00","description":"","cleanup":"number","used-space":null}]}"#;
    let snapshots = parse_snapshots(json).expect("snapshots");
    assert_eq!(snapshots.iter().map(|snapshot| snapshot.number).collect::<Vec<_>>(), [8, 7]);
    assert_eq!((snapshots[1].kind, snapshots[1].used_bytes), (SnapshotKind::Before, Some(4096)));
}

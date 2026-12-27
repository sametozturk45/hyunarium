use std::fs;

use hyunarium_system::applications::Catalog;
use hyunarium_system::error::{Error, Refusal};
use hyunarium_system::wine::{self, PrefixOwner, is_same_runner, parse_installed_programs};
use hyunarium_tests::TemporaryHome;

fn make_prefix(home: &TemporaryHome, path: &str) {
    home.write(&format!("{path}/system.reg"), "WINE REGISTRY Version 2\n");
    home.write(&format!("{path}/drive_c/windows/system.ini"), "x");
}

#[test]
fn finds_prefixes_wherever_they_are_and_names_them() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    make_prefix(&home, ".wine");
    make_prefix(&home, "Games/Aspar2/pfx");
    make_prefix(&home, "Games/Aspar2/pfx2");
    home.write("Games/Aspar2/client/game.pak", &"x".repeat(2 << 20));
    make_prefix(&home, "Games/need-for-speed");
    home.write("Games/need-for-speed/lutris.json", "{}");
    make_prefix(&home, ".local/share/Steam/steamapps/compatdata/42/pfx");
    // Neither the trash nor the template of Proton is an installation.
    make_prefix(&home, ".local/share/Trash/files/old");
    make_prefix(&home, ".local/share/Steam/compatibilitytools.d/GE-1/files/share/default_pfx");

    let found = wine::scan(&environment, &Catalog::default());
    let mut names: Vec<&str> = found.prefixes.iter().map(|prefix| prefix.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["42", "Aspar2 (pfx)", "Aspar2 (pfx2)", "Need For Speed", "Wine"]);

    let game = found.prefixes.iter().find(|prefix| prefix.name == "Aspar2 (pfx)").expect("prefix");
    let folder = game.game_folder.as_ref().expect("game folder");
    assert_eq!(folder.path, home.path.join("Games/Aspar2"));
    assert!((2 << 20..3 << 20).contains(&folder.bytes), "both prefixes are not part of the game");
    let steam = found.prefixes.iter().find(|prefix| prefix.name == "42").expect("prefix");
    assert!(
        matches!(&steam.owner, PrefixOwner::Steam { application_id, is_installed: false } if application_id == "42")
    );
    assert!(steam.path.ends_with("compatdata/42"));
}

#[test]
fn a_runner_is_used_when_the_prefix_names_its_folder() {
    let home = TemporaryHome::new();
    let runners = ".local/share/Steam/compatibilitytools.d";
    home.write(&format!("{runners}/GE-Proton2-x86_64/version"), "1 GE-Proton2");
    home.write(&format!("{runners}/GE-Proton1/version"), "1 GE-Proton1");
    fs::create_dir_all(home.path.join(".local/share/Steam/steamapps")).expect("folder");
    make_prefix(&home, "Games/A/pfx");
    let runner_path = home.path.join(runners).join("GE-Proton2-x86_64");
    // Every version from Valve writes the same number in the first line.
    home.write("Games/A/pfx/config_info", &format!("11.0-100\n{}/files/lib/\n", runner_path.display()));

    let found = wine::scan(&home.environment(), &Catalog::default());
    let used_by =
        |name: &str| &found.runners.iter().find(|runner| runner.name == name).expect("runner").used_by;
    assert_eq!(used_by("GE-Proton2-x86_64"), &["A"]);
    assert!(used_by("GE-Proton1").is_empty());
    assert!(is_same_runner("GE-Proton2", "GE-Proton2-x86_64"));
}

#[test]
fn only_wine_folders_inside_the_home_directory_go_to_the_trash() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    make_prefix(&home, "Games/A/pfx");
    home.write("Games/A/save.dat", "x");
    make_prefix(&home, ".local/share");
    let refused = |path: &str| {
        let path = home.path.join(path);
        assert_eq!(
            wine::move_to_trash(&environment, &path),
            Err(Error::Refused(Refusal::ProtectedPath(path.clone())))
        );
    };
    refused("Games/A");
    refused("Games");
    refused("");
    refused("Games/../Games/A/pfx");
    // Looks like a prefix, but holds the data of everything else.
    refused(".local/share");
    std::os::unix::fs::symlink(home.path.join("Games"), home.path.join("Link")).expect("link");
    refused("Link/A/pfx");

    wine::move_to_trash(&environment, &home.path.join("Games/A/pfx")).expect("trash");
    assert!(!home.path.join("Games/A/pfx").exists());
    assert!(home.path.join("Games/A/save.dat").exists());
    assert!(home.path.join(".local/share/Trash/files/pfx/system.reg").exists());
}

#[test]
fn lists_programs_without_runtimes() {
    let registry = r#"
[Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{1}] 1790893070
"DisplayName"="Microsoft Visual C++ 2019 X64"
[Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Game] 1790893070
"DisplayName"="Wolfteam T\x00fcrkiye"
[Software\\Other] 1
"DisplayName"="Something"
"#;
    assert_eq!(parse_installed_programs(registry), ["Wolfteam Türkiye"]);
}

#[test]
fn steam_shortcuts_start_with_their_long_number() {
    use hyunarium_system::steam::start_address;
    assert_eq!(start_address("1623730"), "steam://rungameid/1623730");
    // 4263046634 << 32 | 0x02000000
    assert_eq!(
        start_address("4263046634"),
        format!("steam://rungameid/{}", 4_263_046_634_u64 * 4_294_967_296 + 33_554_432)
    );
}

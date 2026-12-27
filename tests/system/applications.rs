use std::path::Path;

use hyunarium_system::Environment;
use hyunarium_system::applications::{Catalog, MenuState, Origin, Software, steam_application_id};
use hyunarium_system::icons::IconFinder;
use hyunarium_system::leftovers::{self, KnownNames};
use hyunarium_system::packages::{PackageManager, Pacman};
use hyunarium_system::shortcuts::{self, Shortcut};
use hyunarium_system::steam::{parse_manifest, parse_shortcuts};
use hyunarium_tests::{TemporaryHome, read};

fn load(environment: &Environment) -> Vec<Software> {
    let icons = IconFinder::new(environment, "");
    let managers: Vec<Box<dyn PackageManager>> = Vec::new();
    Catalog::load_with(environment, "tr", &managers, &icons).software
}

const PACKAGED_ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Tool\nExec=true %U\n";

#[test]
fn a_new_shortcut_appears_in_the_catalog() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let program = home.write("Apps/My Game.AppImage", "x");
    let shortcut = Shortcut {
        name: "My Game".to_owned(),
        command: program.display().to_string(),
        category: "Game".to_owned(),
        ..Shortcut::default()
    };

    let first_path = shortcuts::create(&environment, &shortcut).expect("shortcut");
    let second_path = shortcuts::create(&environment, &shortcut).expect("second shortcut");
    assert!(first_path.ends_with("my-game.desktop"));
    assert!(second_path.ends_with("my-game-2.desktop"));

    let software = load(&environment);
    assert_eq!(software.len(), 2);
    let entry = software[0].entry.as_ref().expect("entry");
    assert_eq!(entry.command(), [program.display().to_string()]);
    assert_eq!(entry.categories, ["Game"]);
    assert_eq!((software[0].menu_state, &software[0].origin), (MenuState::Visible, &Origin::Local));
    // Downloaded AppImages get the missing permission.
    assert!(hyunarium_system::environment::is_executable(&program));

    shortcuts::remove(&environment, &software[0]).expect("remove");
    assert_eq!(load(&environment).len(), 1);
}

#[test]
fn shortcuts_need_a_name_and_a_working_command() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let create = |name: &str, command: &str| {
        shortcuts::create(
            &environment,
            &Shortcut { name: name.to_owned(), command: command.to_owned(), ..Shortcut::default() },
        )
    };
    assert!(create("", "true").is_err());
    assert!(create("Name", " ").is_err());
    assert!(create("Name", "no-such-program-here --x").is_err());
    assert!(create("Name", "true --x").is_ok());
}

#[test]
fn hiding_never_changes_the_package_and_showing_undoes_it() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let system_path = home.write("system/share/applications/tool.desktop", PACKAGED_ENTRY);
    let user_path = home.path.join(".local/share/applications/tool.desktop");

    let software = load(&environment).remove(0);
    assert!(!software.has_user_entry());
    shortcuts::set_visible(&environment, &software, false).expect("hide");
    assert_eq!(read(&system_path), PACKAGED_ENTRY);

    let software = load(&environment).remove(0);
    assert_eq!(software.menu_state, MenuState::Hidden);
    assert!(software.has_user_entry());
    shortcuts::set_visible(&environment, &software, true).expect("show");
    assert!(!user_path.exists());
    assert_eq!(load(&environment)[0].menu_state, MenuState::Visible);
}

#[test]
fn showing_a_hidden_shortcut_keeps_its_edits() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    home.write("system/share/applications/tool.desktop", PACKAGED_ENTRY);
    let software = load(&environment).remove(0);
    let edited = Shortcut { name: "Renamed".to_owned(), ..Shortcut::from_software(&software) };
    shortcuts::edit(&environment, &software, &edited).expect("edit");

    for is_visible in [false, true] {
        let software = load(&environment).remove(0);
        assert_eq!(software.name, "Renamed");
        shortcuts::set_visible(&environment, &software, is_visible).expect("change");
    }
    let software = load(&environment).remove(0);
    assert_eq!((software.name.as_str(), software.menu_state), ("Renamed", MenuState::Visible));
    assert_eq!(software.entry.expect("entry").exec, "true %U");
}

#[test]
fn joins_menu_entries_with_packages() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    // The owner is found through the absolute path, so the folder has to be the real one.
    home.write("db/cli-1-1/desc", "%NAME%\ncli\n\n%VERSION%\n1-1\n");
    let managers: Vec<Box<dyn PackageManager>> = vec![Box::new(Pacman::new(home.path.join("db"), "/none"))];
    let icons = IconFinder::new(&environment, "");
    let software = Catalog::load_with(&environment, "tr", &managers, &icons).software;
    assert_eq!(software.len(), 1);
    assert_eq!((software[0].name.as_str(), software[0].menu_state), ("cli", MenuState::Missing));
}

#[test]
fn web_applications_do_not_claim_the_data_of_their_browser() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    home.write(
        ".local/share/applications/brave-abc.desktop",
        "[Desktop Entry]\nType=Application\nName=WhatsApp Web\nExec=/opt/brave/brave --app-id=abc\n",
    );
    home.write(".config/brave/Preferences", "x");
    home.write(".config/WhatsApp-Web/data", "x");
    let software = load(&environment).remove(0);
    let found: Vec<_> = leftovers::find_for(&environment, &software, &KnownNames::default())
        .into_iter()
        .map(|leftover| leftover.path)
        .collect();
    assert_eq!(found, [home.path.join(".config/WhatsApp-Web")]);
}

#[test]
fn finds_data_in_vendor_folders_and_dot_files() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    home.write(
        "system/share/applications/com.vendor.PhotoTool.desktop",
        "[Desktop Entry]\nType=Application\nName=Photo Tool\nExec=true\n",
    );
    for path in [
        ".config/Vendor/photo-tool/a",
        ".cache/phototool/a",
        ".phototool/a",
        ".var/app/com.vendor.PhotoTool/a",
    ] {
        home.write(path, "x");
    }
    home.write(".config/phototool-other/a", "x");
    let software = load(&environment).remove(0);
    assert_eq!(leftovers::find_for(&environment, &software, &KnownNames::default()).len(), 4);
}

#[test]
fn reads_steam_games() {
    assert_eq!(steam_application_id("steam steam://rungameid/3527290").as_deref(), Some("3527290"));
    assert_eq!(steam_application_id("steam"), None);
    let manifest = "\"AppState\"\n{\n\"appid\"\t\"730\"\n\"name\"\t\"Counter-Strike 2\"\n\"installdir\"\t\"CS\"\n\
                    \"SizeOnDisk\"\t\"71\"\n\"UserConfig\"\n{\n\"name\"\t\"other\"\n}\n}\n";
    let game = parse_manifest(manifest, Path::new("/library/steamapps")).expect("manifest");
    assert_eq!((game.name.as_str(), game.installed_bytes), ("Counter-Strike 2", 71));
    assert_eq!(game.install_directory.as_deref(), Some(Path::new("/library/steamapps/common/CS")));
    let shortcuts =
        b"\0shortcuts\0\x000\0\x02appid\0\x0a\0\0\xfe\x01AppName\0Mod Tool\0\x01Exe\0/x\0\x08\x08";
    assert_eq!(parse_shortcuts(shortcuts), [("4261412874".to_owned(), "Mod Tool".to_owned())]);
}

#[test]
fn never_claims_folders_inside_the_data_of_another_application() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    for (file_name, name) in
        [("com.obsproject.Studio", "OBS Studio"), ("unsloth", "Unsloth"), ("cmake", "CMake")]
    {
        home.write(
            &format!("system/share/applications/{file_name}.desktop"),
            &format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n"),
        );
    }
    home.write(".unsloth/studio/models", "x");
    home.write(".unsloth/cmake/x", "x");
    home.write(".config/Vendor/studio/x", "x");
    let icons = IconFinder::new(&environment, "");
    let catalog = Catalog::load_with(&environment, "tr", &[], &icons);
    let known_names = KnownNames::collect(&environment, &catalog);

    for name in ["OBS Studio", "CMake"] {
        let software = catalog.software.iter().find(|software| software.name == name).expect("software");
        assert_eq!(leftovers::find_for(&environment, software, &known_names), [], "{name}");
    }
}

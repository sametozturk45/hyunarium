use hyunarium_system::wine_tools::{
    back_up, backups, duplicate, restore, script_runner, set_script_runner, with_script_runner,
};
use hyunarium_tests::{TemporaryHome, read};

const SCRIPT: &str =
    "#!/bin/sh\nexport PROTONPATH=\"$HOME/tools/GE-1\" # version\n\"$PROTONPATH/files/bin/wineserver\" -k\n";

fn write_prefix(home: &TemporaryHome) -> std::path::PathBuf {
    home.write("Games/Mt2/pfx/system.reg", "WINE REGISTRY Version 2\n");
    home.write("Games/Mt2/pfx/drive_c/save.dat", "level 10");
    home.path.join("Games/Mt2/pfx")
}

#[test]
fn saves_and_restores_an_installation() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let prefix = write_prefix(&home);
    back_up(&environment, &prefix, "Mt2 / test", 1_700_000_000).expect("backup");
    let backups = backups(&environment);
    assert_eq!((backups.len(), backups[0].name.as_str()), (1, "Mt2 / test"));

    home.write("Games/Mt2/pfx/drive_c/save.dat", "broken");
    restore(&environment, &backups[0]).expect("restored");
    assert_eq!(read(prefix.join("drive_c/save.dat")), "level 10");
    // The broken state can still be recovered.
    assert_eq!(read(home.path.join(".local/share/Trash/files/pfx/drive_c/save.dat")), "broken");
}

#[test]
fn copies_an_installation() {
    let home = TemporaryHome::new();
    let prefix = write_prefix(&home);
    let copy = duplicate(&home.environment(), &prefix).expect("copy");
    assert_eq!(copy, home.path.join("Games/Mt2/pfx-kopya2"));
    assert_eq!(read(copy.join("drive_c/save.dat")), "level 10");
    assert!(duplicate(&home.environment(), &home.path.join("Games")).is_err());
}

#[test]
fn changes_the_version_in_a_start_script() {
    assert_eq!(script_runner(SCRIPT), Some("$HOME/tools/GE-1"));
    let changed = with_script_runner(SCRIPT, "/opt/GE-2").expect("changed");
    assert_eq!(changed, SCRIPT.replace("$HOME/tools/GE-1", "/opt/GE-2"));
    assert_eq!(with_script_runner("PROTONPATH=a\nPROTONPATH=b\n", "/x"), None);
    assert_eq!(with_script_runner("PROTONPATH=a\n", "/with space"), None);

    let home = TemporaryHome::new();
    let script = home.write("Games/Mt2/start.sh", SCRIPT);
    home.write("tools/GE-2/proton", "");
    set_script_runner(&home.environment(), &script, &home.path.join("tools/GE-2")).expect("changed");
    assert!(read(&script).contains("tools/GE-2\" # version"));
    assert_eq!(read(home.path.join("Games/Mt2/start.sh.yedek")), SCRIPT);
}

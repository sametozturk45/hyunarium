use std::os::unix::fs::symlink;
use std::path::Path;

use hyunarium_system::space::{Progress, ensure_removable, move_to_trash, scan};
use hyunarium_tests::TemporaryHome;

#[test]
fn measures_a_tree_and_counts_linked_files_once() {
    let home = TemporaryHome::new();
    let large = home.write("Games/one/data.pck", &"x".repeat(3 << 20));
    std::fs::hard_link(&large, home.path.join("Games/one/same.pck")).expect("link");
    home.write("Games/two/small.txt", "hello");
    symlink("/usr", home.path.join("Games/system")).expect("link");

    let mut tree = scan(&home.path, &Progress::default()).expect("tree");
    let games = tree.descend(&["Games".to_owned()]).expect("folder");
    assert_eq!(games.folders[0].name, "one");
    assert!((3 << 20..4 << 20).contains(&games.bytes), "{}", games.bytes);
    assert_eq!(tree.largest_files(5).len(), 1);

    let before = tree.bytes;
    let freed = tree.remove(Path::new("Games/one")).expect("size");
    assert_eq!(tree.bytes, before - freed);
    assert!(tree.descend(&["Games".to_owned(), "one".to_owned()]).is_none());
}

#[test]
fn only_lets_go_of_files_inside_the_home_directory() {
    let home = TemporaryHome::new();
    let environment = home.environment();
    let video = home.write("Videos/film.mkv", "x");
    home.write(".config/some-app/settings", "x");
    home.write(".ssh/id", "x");
    symlink("/usr", home.path.join("Videos/link")).expect("link");
    assert!(ensure_removable(&environment, &video).is_ok());
    assert!(ensure_removable(&environment, &home.path.join(".config/some-app")).is_ok());
    for refused in ["", "Videos", ".config", ".ssh", "Videos/../Videos/film.mkv", "Videos/link/bin"] {
        assert!(ensure_removable(&environment, &home.path.join(refused)).is_err(), "{refused}");
    }
    assert!(ensure_removable(&environment, Path::new("/etc/passwd")).is_err());

    move_to_trash(&environment, &video).expect("trashed");
    assert!(home.path.join(".local/share/Trash/files/film.mkv").exists());
}

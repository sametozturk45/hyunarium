use hyunarium_system::desktop_entry::{DesktopEntry, quote_argument, split_command, with_values};

const ENTRY: &str = "# comment
[Desktop Entry]
Type=Application
Name=Files
Name[tr]=Dosyalar
Exec=\"/opt/My App/run\" --name \"a b\" %U
Categories=System;Utility;
Terminal=false

[Desktop Action new]
Name=New window
Exec=other
";

#[test]
fn reads_only_the_main_group_and_prefers_translations() {
    let entry = DesktopEntry::parse(ENTRY, "tr");
    assert_eq!(entry.name, "Dosyalar");
    assert_eq!(entry.categories, ["System", "Utility"]);
    assert_eq!(entry.command(), ["/opt/My App/run", "--name", "a b"]);
    assert_eq!(DesktopEntry::parse(ENTRY, "de").name, "Files");
}

#[test]
fn a_translation_before_the_plain_name_still_wins() {
    assert_eq!(DesktopEntry::parse("[Desktop Entry]\nName[tr]=Bir\nName=One\n", "tr").name, "Bir");
}

#[test]
fn changes_values_only_in_the_main_group() {
    let changed = with_values(ENTRY, &[("Name", "Renamed"), ("NoDisplay", "true")]);
    assert!(changed.contains("Name=Renamed\n"));
    assert!(changed.contains("Name[tr]=Dosyalar\n"));
    assert!(changed.contains("Name=New window\n"));
    assert!(changed.starts_with("# comment\n"));
    assert!(DesktopEntry::parse(&changed, "").no_display);
}

#[test]
fn quoted_arguments_survive_the_round_trip() {
    for argument in ["plain", "with space", "quo\"te", "back\\slash", "$HOME", "100%", "a'b"] {
        let text = with_values("", &[("Exec", &quote_argument(argument))]);
        assert_eq!(DesktopEntry::parse(&text, "").command(), [argument], "{text}");
    }
}

#[test]
fn splits_commands_like_a_launcher() {
    assert_eq!(split_command("a  \"b c\" d\\ e \"\""), ["a", "b c", "d e", ""]);
}

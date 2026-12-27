use hyunarium_system::packages::PackageManagerKind;
use hyunarium_system::store::{Store, StoreSource, merge, parse_catalog};

const NATIVE: &str = r#"<?xml version="1.0"?>
<components version="1.0" origin="arch-extra">
<component type="desktop-application"><id>vlc.desktop</id><name>VLC</name><summary>Player</summary>
  <pkgname>vlc</pkgname><icon type="cached" width="64" height="64">vlc.jxl</icon><icon type="stock">vlc</icon></component>
<component type="addon"><id>x</id><name>Addon</name><pkgname>x</pkgname></component>
</components>"#;

const FLATHUB: &str = r#"<components origin="flatpak">
<component type="desktop-application"><id>org.videolan.VLC</id>
  <name>VLC</name><name xml:lang="de">VLC DE</name>
  <summary>Plays &amp; streams</summary><summary xml:lang="tr">Oynatıcı</summary>
  <developer id="v"><name>VideoLAN</name></developer>
  <description><p>First</p><p>Second</p><p xml:lang="tr">Birinci</p><ul><li xml:lang="tr">Madde</li></ul></description>
  <releases><release version="1"><description><p>Old news</p></description></release></releases>
  <categories><category>AudioVideo</category></categories>
  <icon type="remote" width="64">https://example.org/64.png</icon><icon type="remote" width="128">https://example.org/128.png</icon>
  <screenshots><screenshot><image type="source" width="1920">https://example.org/a.png</image>
    <image type="thumbnail" width="752">https://example.org/a-752.png</image><image type="thumbnail" width="224">https://example.org/a-224.png</image></screenshot>
    <screenshot><image type="source" width="600">https://example.org/b.png</image></screenshot></screenshots>
  <bundle type="flatpak">app/org.videolan.VLC/x86_64/stable</bundle></component>
</components>"#;

const FLATPAK: StoreSource = StoreSource::Packages(PackageManagerKind::Flatpak);
const PACMAN: StoreSource = StoreSource::Packages(PackageManagerKind::Pacman);

#[test]
fn reads_applications_in_the_wanted_language() {
    let applications = parse_catalog(FLATHUB.as_bytes(), FLATPAK, "tr");
    let [vlc] = &applications[..] else { panic!("{applications:?}") };
    assert_eq!((vlc.name.as_str(), vlc.summary.as_str()), ("VLC", "Oynatıcı"));
    assert_eq!(vlc.description, "Birinci\n\nMadde");
    assert_eq!(vlc.developer, "VideoLAN");
    assert_eq!(vlc.icon_address.as_deref(), Some("https://example.org/128.png"));
    assert_eq!(vlc.screenshots, ["https://example.org/a-752.png", "https://example.org/b.png"]);
    assert_eq!(vlc.offers[0].package, "org.videolan.VLC");

    let english = parse_catalog(FLATHUB.as_bytes(), FLATPAK, "en");
    assert_eq!(english[0].summary, "Plays & streams");
    assert_eq!(english[0].description, "First\n\nSecond");
}

#[test]
fn joins_the_same_application_of_two_sources() {
    let native = parse_catalog(NATIVE.as_bytes(), PACMAN, "tr");
    assert_eq!(native.len(), 1);
    assert!(native[0].icon_file.as_ref().is_some_and(|path| path.ends_with("arch-extra/64x64/vlc.jxl")));
    let store = Store {
        applications: merge(native, parse_catalog(FLATHUB.as_bytes(), FLATPAK, "tr")),
        warning: None,
    };
    let found = store.search("vlc");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].offers.iter().map(|offer| offer.source).collect::<Vec<_>>(), [PACMAN, FLATPAK]);
    assert_eq!(found[0].icon_name.as_deref(), Some("vlc"));
    assert!(store.search("office").is_empty());
}

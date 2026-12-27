use std::time::Duration;

use hyunarium::format;
use hyunarium_system::{Error, Refusal};

#[test]
fn sizes_use_a_decimal_comma_and_short_numbers() {
    let sizes = [0, 999, 1000, 1024, 1536 * 1024, 10 * 1024 * 1024, 1023 * 1024 * 1024, 2_000_398_934_016];
    let expected = ["0 B", "999 B", "1 KB", "1 KB", "1,5 MB", "10,0 MB", "1,0 GB", "1,8 TB"];
    assert_eq!(sizes.map(format::bytes), expected);
    assert_eq!(format::rate(-5.0), "0 B/sn");
}

#[test]
fn dates_are_correct_around_leap_days_and_new_year() {
    // Checked with `date -u -d @<seconds>`.
    assert_eq!(format::date(0), "1 Oca 1970");
    assert_eq!(format::date(951_782_400), "29 Şub 2000");
    assert_eq!(format::date(951_868_800), "1 Mar 2000");
    assert_eq!(format::date(1_798_675_199), "30 Ara 2026");
    assert_eq!(format::date(1_798_761_600), "1 Oca 2027");
}

#[test]
fn durations_and_percentages_read_naturally() {
    assert_eq!(format::duration(Duration::from_secs(59 * 60)), "59 dk");
    assert_eq!(format::duration(Duration::from_secs(4 * 3600 + 120)), "4 sa 2 dk");
    assert_eq!(format::duration(Duration::from_secs(50 * 3600)), "2 gün 2 sa");
    assert_eq!(format::milliseconds(132_936), "2 dk 12 sn");
    assert_eq!(format::precise_percent(4.24), "%4,2");
    assert_eq!(format::precise_percent(9.96), "%10");
}

#[test]
fn errors_tell_the_user_what_to_do() {
    let required = Error::RequiredBy(vec!["vlc-luajit".to_owned()]);
    assert!(format::error(&required).contains("vlc-luajit"));
    let essential = Error::Refused(Refusal::EssentialPackage("glibc".to_owned()));
    assert!(format::error(&essential).contains("kaldırılamaz"));
}

#[test]
fn container_states_are_translated() {
    let states = [
        "Up 18 hours",
        "Up About a minute (healthy)",
        "Exited (137) 3 days ago",
        "Exited (0) 2 weeks ago",
        "Created",
        "Restarting (1) 5 seconds ago",
    ];
    let expected = [
        "18 saat önce başladı",
        "1 dakika önce başladı, sağlıklı",
        "3 gün önce durdu, hata kodu 137",
        "2 hafta önce durdu",
        "Hiç başlatılmadı",
        "Restarting (1) 5 seconds ago",
    ];
    assert_eq!(states.map(format::container_status), expected);
}

#[test]
fn common_log_messages_are_explained() {
    let explain = |message| format::log_explanation("kernel", message);
    assert!(explain("Out of memory: Killed process 5 (game)").is_some_and(|text| text.contains("Bellek")));
    assert!(
        explain("Bluetooth: hci1: Failed to load firmware file")
            .is_some_and(|text| text.contains("Bluetooth"))
    );
    assert_eq!(explain("something nobody knows"), None);
    assert_eq!(format::grouped(1_234_567), "1.234.567");
    assert_eq!(format::grouped(999), "999");
}

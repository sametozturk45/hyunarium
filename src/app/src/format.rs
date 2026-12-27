//! Turns values and errors into the Turkish text the user reads.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::history::share;
use hyunarium_system::alerts::Alert;
use hyunarium_system::applications::Origin;
use hyunarium_system::leftovers::LeftoverKind;
use hyunarium_system::monitor::SensorDevice;
use hyunarium_system::packages::PackageManagerKind;
use hyunarium_system::power::PowerProfile;
use hyunarium_system::wine::{PrefixOwner, WinePrefix};
use hyunarium_system::{Error, Refusal};

/// A number with a decimal comma.
pub fn number(value: f64, decimals: usize) -> String {
    format!("{value:.decimals$}").replace('.', ",")
}

pub fn bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit_index = 0;
    // 999,6 would be rounded to four digits.
    while value >= 999.5 && unit_index + 1 < UNITS.len() {
        value /= 1024.0;
        unit_index += 1;
    }
    let decimals = usize::from(unit_index >= 2 && value < 99.95);
    format!("{} {}", number(value, decimals), UNITS[unit_index])
}

/// A whole number with dots between the thousands.
pub fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push('.');
        }
        grouped.push(digit);
    }
    grouped
}

pub fn rate(bytes_per_second: f64) -> String {
    format!("{}/sn", bytes(bytes_per_second.max(0.0) as u64))
}

/// Turkish puts the sign in front: `%42`.
pub fn percent(value: f32) -> String {
    format!("%{}", number(f64::from(value), 0))
}

/// With one decimal below ten, for values that are mostly small.
pub fn precise_percent(value: f32) -> String {
    format!("%{}", number(f64::from(value), usize::from(value < 9.95)))
}

pub fn temperature(celsius: f32) -> String {
    format!("{} °C", number(f64::from(celsius), 0))
}

pub fn frequency(megahertz: u32) -> String {
    if megahertz >= 1000 {
        format!("{} GHz", number(f64::from(megahertz) / 1000.0, 2))
    } else {
        format!("{megahertz} MHz")
    }
}

pub fn duration(duration: Duration) -> String {
    let minutes = duration.as_secs() / 60;
    let (days, hours, minutes) = (minutes / (24 * 60), minutes / 60 % 24, minutes % 60);
    match (days, hours) {
        (0, 0) => format!("{minutes} dk"),
        (0, _) => format!("{hours} sa {minutes} dk"),
        _ => format!("{days} gün {hours} sa"),
    }
}

pub fn milliseconds(milliseconds: u64) -> String {
    match milliseconds {
        0..1000 => format!("{milliseconds} ms"),
        1000..60_000 => format!("{} sn", number(milliseconds as f64 / 1000.0, 1)),
        _ => format!("{} dk {} sn", milliseconds / 60_000, milliseconds / 1000 % 60),
    }
}

/// `26 Ara 2026`, from seconds since the epoch.
pub fn date(seconds: u64) -> String {
    const MONTHS: [&str; 12] =
        ["Oca", "Şub", "Mar", "Nis", "May", "Haz", "Tem", "Ağu", "Eyl", "Eki", "Kas", "Ara"];
    // Days to calendar date; the year starts in March so the leap day comes last.
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month_index = (shifted_month + 2) % 12;
    let year = year_of_era + era * 400 + u64::from(month_index < 2);
    format!("{day} {} {year}", MONTHS[month_index as usize])
}

/// The programs behind a full graphics memory.
pub fn graphics_users(users: &[(String, u64)]) -> String {
    let users: Vec<String> = users.iter().map(|(name, size)| format!("{name} {}", bytes(*size))).collect();
    format!("En çok kullananlar: {}.", users.join(", "))
}

/// How long ago something happened, from seconds since the epoch.
pub fn ago(seconds: u64) -> String {
    let minutes = now().saturating_sub(seconds) / 60;
    match minutes {
        0..2 => "az önce".to_owned(),
        2..60 => format!("{minutes} dk önce"),
        60..1440 => format!("{} sa önce", minutes / 60),
        1440..43_200 => format!("{} gün önce", minutes / 1440),
        _ => date(seconds),
    }
}

/// Seconds since the epoch.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

/// Why the system ended a program, from the number of the signal.
pub fn crash_reason(signal: u32) -> &'static str {
    match signal {
        4 => "İşlemcinin tanımadığı bir komut çalıştırdı",
        5 => "Kendi içinde bir hata yakalayıp durdu",
        6 => "Kendi içinde bir hata yakalayıp kendini kapattı",
        7 | 11 => "Kendisine ait olmayan belleğe erişti",
        8 => "Hatalı bir hesaplama yaptı",
        31 => "İzin verilmeyen bir sistem çağrısı yaptı",
        _ => "Beklenmedik şekilde kapandı",
    }
}

/// What a message of the system log means, for the ones that are common.
pub fn log_explanation(source: &str, message: &str) -> Option<&'static str> {
    let message = message.to_lowercase();
    let has = |words: &[&str]| words.iter().all(|word| message.contains(word));
    Some(if has(&["out of memory"]) {
        "Bellek doldu, sistem bir programı zorla kapattı."
    } else if has(&["bluetooth", "firmware"]) {
        "Bluetooth aygıtının sürücü dosyası bulunamıyor. linux-firmware paketi eksik ya da eski olabilir."
    } else if has(&["firmware", "fail"]) {
        "Bir aygıtın sürücü dosyası yüklenemedi."
    } else if has(&["i/o error"]) || has(&["ata", "failed command"]) {
        "Bir disk okunamadı ya da yazılamadı. Tekrarlanıyorsa verilerini yedekle."
    } else if has(&["btrfs", "error"]) || has(&["ext4-fs error"]) {
        "Dosya sisteminde hata var. Verilerini yedekle."
    } else if has(&["usb", "error"]) || has(&["usb", "descriptor"]) {
        "Bir USB aygıtıyla iletişim kurulamadı. Kablo ya da bağlantı noktası gevşek olabilir."
    } else if has(&["amdgpu"]) || has(&["nvrm"]) || has(&["gpu hang"]) {
        "Ekran kartı sürücüsü bir hata bildirdi."
    } else if has(&["mce:"]) || has(&["machine check"]) || has(&["hardware error"]) {
        "İşlemci ya da bellek bir donanım hatası bildirdi."
    } else if has(&["thermal"]) && has(&["thrott"]) {
        "Aşırı ısındığı için yavaşlatıldı."
    } else if has(&["failed to start"]) {
        "Bir servis başlayamadı."
    } else if has(&["ignoring duplicate name"]) {
        "İki program aynı görevi üstleniyor. Zararsız."
    } else if has(&["acpi"]) {
        "Anakartın yazılımından gelen bir uyarı. Çoğunlukla zararsız."
    } else if has(&["segfault"]) || has(&["dumped core"]) || source == "systemd-coredump" {
        "Bir program çöktü."
    } else if has(&["authentication failure"]) || has(&["failed password"]) {
        "Yanlış parola girildi."
    } else {
        return None;
    })
}

pub fn alert(alert: &Alert) -> (String, String) {
    match alert {
        Alert::HotProcessor { celsius } => (
            format!("İşlemci çok ısındı: {}", temperature(*celsius)),
            "Fanları ve havalandırmayı kontrol et.".to_owned(),
        ),
        Alert::HotGraphicsCard { name, celsius } => {
            (format!("Ekran kartı çok ısındı: {}", temperature(*celsius)), name.clone())
        }
        Alert::FullGraphicsMemory { used_bytes, total_bytes, .. } => (
            format!("Ekran kartı belleği doluyor: {}", self::percent(share(*used_bytes, *total_bytes))),
            format!(
                "{} / {} dolu. Programlar ya da masaüstü çökebilir; işin bitenleri kapat.",
                bytes(*used_bytes),
                bytes(*total_bytes)
            ),
        ),
        Alert::FullDisk { mount_point, available_bytes, percent } => (
            format!("Disk doluyor: {}", self::percent(*percent)),
            format!(
                "{} üzerinde {} yer kaldı. Temizlik sayfasına bak.",
                mount_point.display(),
                bytes(*available_bytes)
            ),
        ),
        Alert::WornDisk { model, percent } => (
            "Diskin ömrü azalıyor".to_owned(),
            format!("{model} ömrünün %{percent} kadarını kullandı. Verilerini yedekle."),
        ),
        Alert::DamagedDisk { model } => {
            ("Diskte hata var".to_owned(), format!("{model} okuma hatası bildiriyor. Verilerini yedekle."))
        }
        Alert::FailedService { name } => {
            ("Bir servis çalışmıyor".to_owned(), format!("{name} başlayamadı ya da durdu."))
        }
        Alert::Crash { program } => ("Bir program çöktü".to_owned(), program.clone()),
    }
}

/// Docker describes the state in English, such as "Up 3 hours (healthy)" or
/// "Exited (1) 2 days ago".
pub fn container_status(status: &str) -> String {
    let span = |words: &str| {
        let words =
            words.replace("About an", "1").replace("About a", "1").replace("Less than a second", "1 second");
        let (count, unit) = words.trim().split_once(' ')?;
        let unit = match unit.trim_end_matches('s') {
            "second" => "saniye",
            "minute" => "dakika",
            "hour" => "saat",
            "day" => "gün",
            "week" => "hafta",
            "month" => "ay",
            "year" => "yıl",
            _ => return None,
        };
        Some(format!("{count} {unit}"))
    };
    if let Some(rest) = status.strip_prefix("Up ") {
        let (words, state) = rest.split_once(" (").unwrap_or((rest, ""));
        let state = match state.trim_end_matches(')') {
            "healthy" => ", sağlıklı",
            "unhealthy" => ", sorunlu",
            "Paused" => ", duraklatılmış",
            _ => "",
        };
        return span(words).map_or_else(|| status.to_owned(), |span| format!("{span} önce başladı{state}"));
    }
    if let Some((code, rest)) = status.strip_prefix("Exited (").and_then(|rest| rest.split_once(") ")) {
        let reason = if code == "0" { String::new() } else { format!(", hata kodu {code}") };
        return span(rest.trim_end_matches(" ago"))
            .map_or_else(|| status.to_owned(), |span| format!("{span} önce durdu{reason}"));
    }
    if status == "Created" { "Hiç başlatılmadı".to_owned() } else { status.to_owned() }
}

pub fn power_profile(profile: PowerProfile) -> &'static str {
    match profile {
        PowerProfile::Saver => "Tasarruf",
        PowerProfile::Balanced => "Dengeli",
        PowerProfile::Performance => "Yüksek güç",
    }
}

pub fn age(days: u64) -> String {
    match days {
        0 => "bugün kullanıldı".to_owned(),
        1..60 => format!("{days} gün önce"),
        60..730 => format!("{} ay önce", days / 30),
        _ => format!("{} yıl önce", days / 365),
    }
}

pub fn package_manager(kind: PackageManagerKind) -> &'static str {
    match kind {
        PackageManagerKind::Pacman => "pacman",
        PackageManagerKind::Dpkg => "apt",
        PackageManagerKind::Rpm => "rpm",
        PackageManagerKind::Flatpak => "Flatpak",
    }
}

pub fn origin(origin: &Origin) -> &'static str {
    match origin {
        Origin::Package { manager, .. } => package_manager(*manager),
        Origin::Steam { .. } => "Steam",
        Origin::Local => "Kısayol",
    }
}

pub fn prefix_owner(owner: &PrefixOwner) -> &'static str {
    match owner {
        PrefixOwner::Steam { is_installed: true, .. } => "Steam",
        PrefixOwner::Steam { application_id, .. } if application_id == "0" => "Steam",
        PrefixOwner::Steam { is_installed: false, .. } => "Steam · oyun kurulu değil",
        PrefixOwner::Lutris => "Lutris",
        PrefixOwner::Bottles => "Bottles",
        PrefixOwner::Heroic => "Heroic",
        PrefixOwner::Default => "Varsayılan Wine",
        PrefixOwner::Other => "Ayrı kurulum",
    }
}

pub fn prefix_name(prefix: &WinePrefix) -> String {
    match &prefix.owner {
        PrefixOwner::Steam { .. } => steam_name(&prefix.name),
        _ => prefix.name.clone(),
    }
}

/// Uninstalled games are only known by their number.
pub fn steam_name(name: &str) -> String {
    match name {
        // Proton uses number zero for programs that are not from Steam.
        "0" => "Steam dışı programlar".to_owned(),
        number if number.chars().all(|character| character.is_ascii_digit()) => {
            format!("Steam oyunu {number}")
        }
        name => name.to_owned(),
    }
}

/// What a process does, for names only its developers understand.
pub fn process_explanation(name: &str, arguments: &[String]) -> Option<&'static str> {
    let option = |name: &str| {
        arguments.iter().flat_map(|word| word.split(' ')).find_map(|word| word.strip_prefix(name))
    };
    // Browsers and applications built on Chromium say it themselves.
    if let Some(kind) = option("--type=") {
        let explanation = match kind {
            "renderer" if arguments.iter().any(|word| word.contains("--extension-process")) => "Eklenti",
            "renderer" => "Sekme ya da pencere içeriği",
            "gpu-process" => "Ekrana çizim",
            "utility" => match option("--utility-sub-type=").unwrap_or_default() {
                kind if kind.contains("NetworkService") => "Ağ bağlantıları",
                kind if kind.contains("StorageService") => "Veri saklama",
                kind if kind.contains("AudioService") => "Ses",
                kind if kind.contains("VideoCapture") => "Kamera",
                _ => "Yardımcı işlem",
            },
            "zygote" => "Yeni sekmeleri hazırlar",
            "crashpad-handler" => "Çökme raporları",
            "broker" => "Yetki aracısı",
            _ => return None,
        };
        return Some(explanation);
    }
    Some(match name.to_lowercase().as_str() {
        "webkitwebprocess" => "Sekme ya da pencere içeriği",
        "webkitnetworkprocess" => "Ağ bağlantıları",
        "webkitgpuprocess" => "Ekrana çizim",
        "chrome_crashpad_handler" | "crashpad_handler" => "Çökme raporları",
        "steamwebhelper" => "Steam arayüzü",
        "gameoverlayui" => "Oyun içi Steam arayüzü",
        "reaper" => "Oyunu izler, kapanınca temizler",
        "srt-bwrap" | "bwrap" => "Yalıtılmış ortam",
        "pv-adverb"
        | "srt-logger"
        | "srt-client-container"
        | "steam-runtime-launch-client"
        | "steam-runtime-supervisor"
        | "x86_64-linux-gnu-srt-launcher-service" => "Steam çalışma ortamı",
        "proton" => "Windows uyumluluğunu başlatır",
        "umu-run" => "Proton başlatıcı",
        "wineserver" | "wineserver64" => "Wine çekirdeği",
        "winedevice.exe" => "Wine · aygıt sürücüleri",
        "services.exe" => "Wine · Windows servisleri",
        "svchost.exe" => "Wine · servis barındırıcı",
        "plugplay.exe" => "Wine · tak-çalıştır",
        "explorer.exe" => "Wine · masaüstü",
        "rpcss.exe" => "Wine · işlemler arası iletişim",
        "lsass.exe" => "Wine · oturum güvenliği",
        "tabtip.exe" => "Wine · dokunmatik klavye",
        "conhost.exe" => "Wine · konsol penceresi",
        "steam.exe" => "Oyun ile Steam arasındaki köprü",
        "xalia.exe" => "Oyun koluyla menü kullanımı",
        "epicwebhelper.exe" => "Epic arayüzü",
        "systemd" => "Sistemi ve servisleri yönetir",
        "(sd-pam)" => "Oturum açma",
        "systemd-journald" => "Sistem günlüğü",
        "systemd-logind" => "Oturum yönetimi",
        "systemd-udevd" | "(udev-worker)" => "Takılan aygıtları tanır",
        "systemd-resolved" => "İnternet adreslerini çözer",
        "systemd-timesyncd" | "chronyd" => "Saati eşitler",
        "systemd-userdbd" | "systemd-userwork" => "Kullanıcı bilgileri",
        "systemd-oomd" => "Bellek dolunca program kapatır",
        "systemd-networkd" | "networkmanager" => "Ağ bağlantıları",
        "systemd-rfkill" => "Kablosuz açma kapama",
        "wpa_supplicant" | "iwd" => "Wi-Fi bağlantısı",
        "modemmanager" => "Mobil bağlantı",
        "dbus-broker" | "dbus-broker-launch" | "dbus-daemon" => "Programlar arası iletişim",
        "pipewire" | "pipewire-pulse" | "wireplumber" | "pulseaudio" => "Ses ve görüntü akışı",
        "bluetoothd" | "bt-agent" | "mpris-proxy" => "Bluetooth",
        "polkitd" => "Yetki denetimi",
        "polkit-gnome-authentication-agent-1" | "hyprpolkitagent" | "polkit-kde-authentication-agent-1" => {
            "Parola penceresi"
        }
        "hyprland" | "start-hyprland" | "sway" | "niri" | "kwin_wayland" | "kwin_x11" | "gnome-shell"
        | "plasmashell" => "Masaüstü ve pencereler",
        "xwayland" => "Eski (X11) programların pencereleri",
        "xorg" => "Görüntü sunucusu",
        "qs" | "quickshell" | "waybar" => "Masaüstü paneli",
        "sddm" | "sddm-helper" | "gdm" | "lightdm" | "greetd" => "Giriş ekranı",
        "xdg-desktop-portal"
        | "xdg-desktop-portal-gtk"
        | "xdg-desktop-portal-hyprland"
        | "xdg-desktop-portal-gnome"
        | "xdg-desktop-portal-kde" => "Dosya seçme ve ekran paylaşma pencereleri",
        "xdg-document-portal" | "xdg-permission-store" | "fusermount3" => "Uygulama izinleri",
        "at-spi-bus-launcher" | "at-spi2-registryd" => "Erişilebilirlik",
        "gnome-keyring-daemon" | "kwalletd6" => "Parola kasası",
        "dconf-service" | "gvfsd" => "Masaüstü ayarları ve dosyaları",
        "wl-paste" | "wl-copy" | "cliphist" => "Pano",
        "udisksd" => "Diskler",
        "upowerd" => "Pil ve güç bilgisi",
        "power-profiles-daemon" | "tuned" => "Güç profili",
        "ananicy-cpp" => "Program önceliklerini ayarlar",
        "avahi-daemon" => "Ağdaki aygıtları bulur",
        "cupsd" => "Yazıcılar",
        "sshd" => "Uzaktan bağlantı",
        "cron" | "crond" => "Zamanlanmış görevler",
        "dockerd" | "containerd" => "Kapsayıcıları yönetir",
        "containerd-shim-runc-v2" => "Bir kapsayıcı",
        "docker-proxy" => "Kapsayıcının ağ bağlantısı",
        "mariadbd" | "mysqld" | "postgres" => "Veritabanı",
        "tailscaled" | "warp-svc" | "openvpn" => "VPN bağlantısı",
        "limine-snapper-watcher" | "snapperd" => "Sistem yedekleri",
        "trash-empty" => "Eski çöpü boşaltır",
        "lact" => "Ekran kartı ayarları",
        "lianli-daemon" | "lianli-session" => "Fan ve ışık denetimi",
        "bash" | "fish" | "zsh" | "sh" => "Komut satırı",
        _ => return None,
    })
}

pub fn leftover_kind(kind: LeftoverKind) -> &'static str {
    match kind {
        LeftoverKind::Configuration => "Ayarlar",
        LeftoverKind::Data => "Veriler",
        LeftoverKind::Cache => "Önbellek",
        LeftoverKind::State => "Durum",
        LeftoverKind::Sandbox => "Flatpak verisi",
    }
}

/// Menu categories of the desktop specification.
pub fn category(name: &str) -> &str {
    match name {
        "AudioVideo" => "Ses ve Video",
        "Development" => "Geliştirme",
        "Education" => "Eğitim",
        "Game" => "Oyun",
        "Graphics" => "Grafik",
        "Network" => "İnternet",
        "Office" => "Ofis",
        "Science" => "Bilim",
        "Settings" => "Ayarlar",
        "System" => "Sistem",
        "Utility" => "Araçlar",
        "" => "Kategorisiz",
        other => other,
    }
}

/// What a sensor device is, instead of the name of its driver.
pub fn sensor_device(device: &SensorDevice) -> String {
    let driver = device.driver.as_str();
    if device.is_processor() {
        return "İşlemci".to_owned();
    }
    if let Some(model) = &device.model {
        return format!("Disk · {model}");
    }
    let name = match driver {
        "amdgpu" | "nouveau" | "i915" | "xe" | "radeon" => "Ekran kartı",
        "nvme" | "drivetemp" => "Disk",
        "spd5118" | "jc42" => "Bellek modülü",
        "acpitz" => "Anakart (ACPI)",
        _ if ["r8169", "igc", "igb", "e1000", "atlantic"].iter().any(|name| driver.starts_with(name)) => {
            "Ağ kartı"
        }
        _ if ["iwlwifi", "mt7", "ath", "rtw"].iter().any(|name| driver.starts_with(name)) => "Wi-Fi",
        _ if driver.contains("xhci") => "USB denetleyicisi",
        _ if ["it8", "nct", "asus"].iter().any(|name| driver.starts_with(name)) => "Anakart",
        _ => driver,
    };
    name.to_owned()
}

/// Orders sensor devices by how often people look at them.
pub fn sensor_rank(device: &SensorDevice) -> usize {
    match device.driver.as_str() {
        _ if device.is_processor() => 0,
        "amdgpu" | "nouveau" | "i915" | "xe" | "radeon" => 1,
        "nvme" | "drivetemp" => 2,
        "spd5118" | "jc42" => 3,
        _ => 4,
    }
}

/// Explains the short labels of common sensors.
pub fn sensor_label(label: &str) -> String {
    let explanation = match label {
        "Tctl" | "Tdie" => "Genel",
        "Composite" => "Genel",
        "edge" => "Yonga",
        "junction" => "En sıcak nokta",
        "mem" => "Bellek",
        _ => {
            if let Some(number) = label.strip_prefix("Tccd") {
                return format!("Çekirdek grubu {number}");
            }
            if let Some(number) = label.strip_prefix("fan") {
                return format!("Fan {number}");
            }
            if let Some(number) = label.strip_prefix("temp") {
                return format!("Sıcaklık {number}");
            }
            label
        }
    };
    explanation.to_owned()
}

pub fn error(error: &Error) -> String {
    match error {
        Error::Io { path, detail } => format!("{}: {detail}", path.display()),
        Error::CommandFailed { program, detail } => format!("{program} başarısız oldu: {detail}"),
        Error::MissingProgram(program) => format!("“{program}” bu sistemde kurulu değil."),
        Error::RequiredBy(packages) => {
            format!("Önce buna ihtiyaç duyan paketleri kaldırmalısın: {}", packages.join(", "))
        }
        Error::AuthorizationCancelled => "Parola penceresi kapatıldı, işlem yapılmadı.".to_owned(),
        Error::NotAuthorized => {
            "Yetki alınamadı. Parola yanlış olabilir ya da oturumda bir polkit aracısı çalışmıyor.".to_owned()
        }
        Error::Refused(refusal) => self::refusal(refusal),
    }
}

fn refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::EssentialPackage(name) => {
            format!("“{name}” sistemin çalışması için gerekli, bu yüzden kaldırılamaz.")
        }
        Refusal::ProtectedPath(path) => format!("{} korunan bir konum, silinmedi.", path.display()),
        Refusal::InUse(path) => {
            format!("{} şu anda çalışan bir program tarafından kullanılıyor. Önce onu kapat.", path.display())
        }
        Refusal::EssentialService(name) => {
            format!("“{name}” kapatılırsa oturum ya da açılış bozulur, bu yüzden değiştirilmedi.")
        }
        Refusal::ProcessGone => "Bu işlem zaten kapanmış.".to_owned(),
        Refusal::ProtectedProcess => "Bu işlem kapatılamaz.".to_owned(),
        Refusal::EmptyName => "Bir ad yazmalısın.".to_owned(),
        Refusal::EmptyCommand => "Çalıştırılacak komutu yazmalısın.".to_owned(),
        Refusal::NotExecutable(program) => format!("“{program}” bulunamadı ya da çalıştırılabilir değil."),
        Refusal::DamagedBackup(path) => {
            format!(
                "{} okunamadı. Dosya eksik kopyalanmış ya da daha yeni bir Hyunarium'la alınmış olabilir.",
                path.display()
            )
        }
        Refusal::InvalidName(name) => format!("“{name}” geçerli bir ad değil."),
    }
}

//! Comparing names: does the folder `BraveSoftware/Brave-Browser` belong to an application?

/// Lower case letters and digits only, so `LM Studio`, `lm-studio` and `LM-Studio` are equal.
pub fn normalize(name: &str) -> String {
    name.chars().filter(|character| character.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Package name without the suffixes that only describe how it was built.
pub fn without_package_suffix(package_name: &str) -> &str {
    const SUFFIXES: [&str; 8] =
        ["-bin", "-git", "-appimage", "-desktop", "-stable", "-fresh", "-still", "-nightly"];
    SUFFIXES.iter().find_map(|suffix| package_name.strip_suffix(suffix)).unwrap_or(package_name)
}

/// The last part of a reverse DNS name: `com.ayangweb.BongoCat` gives `BongoCat`. Words
/// that many applications end with say nothing: `com.obsproject.Studio` gives `None`.
pub fn last_segment(identifier: &str) -> Option<&str> {
    const GENERIC: [&str; 22] = [
        "app",
        "application",
        "browser",
        "client",
        "daemon",
        "desktop",
        "editor",
        "files",
        "gui",
        "hub",
        "launcher",
        "linux",
        "main",
        "manager",
        "player",
        "service",
        "settings",
        "studio",
        "tool",
        "tools",
        "tray",
        "viewer",
    ];
    if identifier.matches('.').count() < 2 {
        return None;
    }
    identifier.rsplit('.').next().filter(|segment| !GENERIC.contains(&segment.to_lowercase().as_str()))
}

/// Folder and file names in the home directory that belong to the desktop, to credentials
/// or to many applications at once. They are neither suggested nor deleted.
pub fn is_protected_name(name: &str) -> bool {
    const PROTECTED: &[&str] = &[
        // Shared by many applications.
        "applications",
        "autostart",
        "dbus-1",
        "desktop-directories",
        "fontconfig",
        "fonts",
        "gtk-2.0",
        "gtk-3.0",
        "gtk-4.0",
        "gvfs-metadata",
        "icons",
        "ibus",
        "fcitx",
        "fcitx5",
        "locale",
        "man",
        "menus",
        "mime",
        "mimeapps.list",
        "recently-used.xbel",
        "sounds",
        "themes",
        "color-schemes",
        "trash",
        "user-dirs.dirs",
        "user-dirs.locale",
        "user-places.xbel",
        "wayland-sessions",
        "nautilus",
        "flatpak",
        "containers",
        "wine",
        "wineprefixes",
        "backgrounds",
        "wallpapers",
        // Session, desktop and shell settings.
        "dconf",
        "environment.d",
        "session",
        "systemd",
        "xsettingsd",
        "xdg-desktop-portal",
        "pulse",
        "pipewire",
        "wireplumber",
        "hypr",
        "hyprland",
        "sway",
        "i3",
        "kwinrc",
        "kdeglobals",
        "kwalletd",
        "plasma",
        "qt5ct",
        "qt6ct",
        "uwsm",
        "fish",
        "zsh",
        "bash",
        "nushell",
        "git",
        "networkmanagement",
        // Credentials and user data.
        "keyrings",
        "pki",
        "gnupg",
        "ssh",
        "password-store",
        "age",
        "sops",
        "aws",
        "kube",
        "docker",
        "1password",
        "bitwarden",
        "keepassxc",
        // Files and folders directly in the home directory.
        "local",
        "config",
        "cache",
        "var",
        "profile",
        "bashrc",
        "bash_profile",
        "bash_history",
        "bash_logout",
        "zshrc",
        "zshenv",
        "zprofile",
        "zsh_history",
        "gitconfig",
        "xinitrc",
        "xprofile",
        "xauthority",
        "netrc",
        "npmrc",
        "steampath",
        "steampid",
    ];
    let name = name.strip_prefix('.').unwrap_or(name).to_lowercase();
    PROTECTED.contains(&name.as_str())
}

#!/usr/bin/env bash
# Builds Hyunarium and installs it for the current user. Never needs root.
#
#   scripts/install-local.sh              build and install, or update
#   scripts/install-local.sh --uninstall  remove everything this script installed
set -euo pipefail

readonly repository_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
readonly resources_directory="$repository_root/src/app/resources"
readonly data_directory="${XDG_DATA_HOME:-$HOME/.local/share}"
readonly applications_directory="$data_directory/applications"

readonly installed_binary="${XDG_BIN_HOME:-$HOME/.local/bin}/hyunarium"
readonly installed_entry="$applications_directory/hyunarium.desktop"
readonly installed_icon="$data_directory/icons/hicolor/scalable/apps/hyunarium.svg"

refresh_menu() {
    if command -v update-desktop-database >/dev/null; then
        update-desktop-database -q "$applications_directory" || true
    fi
}

case "${1:-}" in
    "")
        cargo build --release --package hyunarium --manifest-path "$repository_root/Cargo.toml"
        # Copy and rename: writing over a running program fails.
        install -D -m 755 "$repository_root/target/release/hyunarium" "$installed_binary.new"
        mv -f "$installed_binary.new" "$installed_binary"
        install -D -m 644 "$resources_directory/hyunarium.svg" "$installed_icon"
        mkdir -p "$applications_directory"
        # An absolute path works even when ~/.local/bin is not in PATH of the launcher.
        sed "s|@EXECUTABLE_PATH@|$installed_binary|" "$resources_directory/hyunarium.desktop.in" >"$installed_entry"
        refresh_menu
        echo "Hyunarium installed: $installed_binary"
        ;;
    --uninstall)
        rm -f "$installed_binary" "$installed_entry" "$installed_icon"
        refresh_menu
        echo "Hyunarium removed."
        ;;
    *)
        echo "unknown argument: $1 (expected nothing or --uninstall)" >&2
        exit 2
        ;;
esac

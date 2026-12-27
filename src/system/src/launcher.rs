//! Starting applications and opening folders, detached from Hyunarium.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::command::{self, Invocation};
use crate::desktop_entry::DesktopEntry;
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::steam;

/// Terminals and the option that starts a program in them.
const TERMINALS: [(&str, Option<&str>); 9] = [
    ("xdg-terminal-exec", None),
    ("kitty", None),
    ("foot", None),
    ("alacritty", Some("-e")),
    ("ghostty", Some("-e")),
    ("wezterm", Some("-e")),
    ("konsole", Some("-e")),
    ("gnome-terminal", Some("--")),
    ("xterm", Some("-e")),
];

pub fn launch(environment: &Environment, entry: &DesktopEntry) -> Result<()> {
    let mut words = entry.command();
    if words.is_empty() {
        return Err(Error::Refused(Refusal::EmptyCommand));
    }
    if entry.terminal {
        words = in_terminal(environment, words)?;
    }
    spawn_detached(environment, &words)
}

fn in_terminal(environment: &Environment, words: Vec<String>) -> Result<Vec<String>> {
    let (terminal, option) = TERMINALS
        .iter()
        .find(|(terminal, _)| environment.find_executable(terminal).is_some())
        .ok_or_else(|| Error::MissingProgram("xterm".to_owned()))?;
    let prefix = std::iter::once((*terminal).to_owned()).chain(option.map(str::to_owned));
    Ok(prefix.chain(words).collect())
}

/// Runs a command in a terminal window that stays open afterwards, for tools that ask questions.
pub fn run_in_terminal(environment: &Environment, invocation: &Invocation, closing_text: &str) -> Result<()> {
    // The words are arguments of the script, never part of its text.
    const SCRIPT: &str = r#"text="$1"; shift; "$@"; printf '\n%s ' "$text"; read -r answer"#;
    let mut words: Vec<String> =
        ["sh", "-c", SCRIPT, "sh", closing_text, &invocation.program].map(str::to_owned).to_vec();
    words.extend(invocation.arguments.iter().cloned());
    spawn_detached(environment, &in_terminal(environment, words)?)
}

/// Opens an address in the browser.
pub fn open_address(environment: &Environment, address: &str) -> Result<()> {
    if !address.starts_with("https://") && !address.starts_with("http://") {
        return Err(Error::Refused(Refusal::InvalidName(address.to_owned())));
    }
    spawn_detached(environment, &["xdg-open".to_owned(), address.to_owned()])
}

/// Shows a message of the desktop.
pub fn notify(title: &str, body: &str, is_urgent: bool) -> Result<()> {
    let urgency = if is_urgent { "--urgency=critical" } else { "--urgency=normal" };
    command::run("notify-send", &["--app-name=Hyunarium", "--icon=hyunarium", urgency, "--", title, body])
        .map(|_| ())
}

/// Opens a folder in the file manager.
pub fn open_folder(environment: &Environment, folder: &Path) -> Result<()> {
    spawn_detached(environment, &["xdg-open".to_owned(), folder.to_string_lossy().into_owned()])
}

pub fn start_steam_game(environment: &Environment, application_id: &str) -> Result<()> {
    spawn_detached(environment, &["steam".to_owned(), steam::start_address(application_id)])
}

/// Starts a program or script by its path, in its own folder: scripts often rely on it.
pub fn run_file(environment: &Environment, path: &Path) -> Result<()> {
    let folder = path.parent().unwrap_or(&environment.home);
    spawn_detached_in(folder, &[path.to_string_lossy().into_owned()])
}

/// Hands a game to Steam, which shows its own uninstall dialog.
pub fn open_steam_uninstall(environment: &Environment, application_id: &str) -> Result<()> {
    spawn_detached(environment, &["steam".to_owned(), format!("steam://uninstall/{application_id}")])
}

/// Lets the user pick a file with zenity or kdialog. `None` when the dialog was closed.
pub fn pick_file(environment: &Environment) -> Option<String> {
    let home = environment.home.to_string_lossy().into_owned();
    let output = if environment.find_executable("zenity").is_some() {
        Command::new("zenity").args(["--file-selection", &format!("--filename={home}/")]).output()
    } else {
        Command::new("kdialog").args(["--getopenfilename", &home]).output()
    };
    let output = output.ok().filter(|output| output.status.success())?;
    let path = String::from_utf8_lossy(&output.stdout).trim_end_matches('\n').to_owned();
    (!path.is_empty()).then_some(path)
}

pub fn can_pick_file(environment: &Environment) -> bool {
    ["zenity", "kdialog"].iter().any(|program| environment.find_executable(program).is_some())
}

fn spawn_detached(environment: &Environment, words: &[String]) -> Result<()> {
    spawn_detached_in(&environment.home, words)
}

fn spawn_detached_in(folder: &Path, words: &[String]) -> Result<()> {
    let (program, arguments) = words.split_first().ok_or(Error::Refused(Refusal::EmptyCommand))?;
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Own process group: closing Hyunarium does not close the application.
        .process_group(0)
        .spawn()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Error::MissingProgram(program.clone()),
            _ => Error::io(Path::new(program), &error),
        })?;
    // Collect the exit status, otherwise the ended application stays as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

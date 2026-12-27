//! Reading and writing `.desktop` files (application menu and autostart entries).

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

const MAIN_GROUP: &str = "[Desktop Entry]";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DesktopEntry {
    pub path: PathBuf,
    pub entry_type: String,
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub try_exec: Option<String>,
    pub icon: Option<String>,
    pub categories: Vec<String>,
    pub window_class: Option<String>,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
    pub terminal: bool,
    /// Left out of application menus, but still usable (e.g. to open files).
    pub no_display: bool,
    /// Treated as if the file was deleted.
    pub hidden: bool,
    /// `X-GNOME-Autostart-enabled=false`.
    pub autostart_disabled: bool,
}

impl DesktopEntry {
    pub fn read(path: &Path, language: &str) -> Result<Self> {
        let text = fs::read(path).map_err(|error| Error::io(path, &error))?;
        let mut entry = Self::parse(&String::from_utf8_lossy(&text), language);
        entry.path = path.to_owned();
        Ok(entry)
    }

    /// Parses the main group; other groups (actions) are ignored.
    /// `language` picks translated names, e.g. `tr` for `Name[tr]`.
    pub fn parse(text: &str, language: &str) -> Self {
        let mut entry = Self::default();
        let localized_name = format!("Name[{language}]");
        let localized_comment = format!("Comment[{language}]");
        let mut has_localized_name = false;
        let mut has_localized_comment = false;

        for (key, raw_value) in main_group_pairs(text) {
            let value = unescape(raw_value);
            let is_true = value == "true";
            match key {
                "Type" => entry.entry_type = value,
                "Name" if !has_localized_name => entry.name = value,
                "Comment" if !has_localized_comment => entry.comment = value,
                "Exec" => entry.exec = value,
                "TryExec" => entry.try_exec = non_empty(value),
                "Icon" => entry.icon = non_empty(value),
                "Categories" => entry.categories = split_list(&value),
                "StartupWMClass" => entry.window_class = non_empty(value),
                "OnlyShowIn" => entry.only_show_in = split_list(&value),
                "NotShowIn" => entry.not_show_in = split_list(&value),
                "Terminal" => entry.terminal = is_true,
                "NoDisplay" => entry.no_display = is_true,
                "Hidden" => entry.hidden = is_true,
                "X-GNOME-Autostart-enabled" => entry.autostart_disabled = value == "false",
                _ if key == localized_name => {
                    entry.name = value;
                    has_localized_name = true;
                }
                _ if key == localized_comment => {
                    entry.comment = value;
                    has_localized_comment = true;
                }
                _ => {}
            }
        }
        entry
    }

    /// Whether `OnlyShowIn` / `NotShowIn` allow the entry on the running desktop.
    pub fn is_for_desktop(&self, desktops: &[String]) -> bool {
        let mentions = |names: &[String]| {
            names.iter().any(|name| desktops.iter().any(|desktop| desktop.eq_ignore_ascii_case(name)))
        };
        (self.only_show_in.is_empty() || mentions(&self.only_show_in)) && !mentions(&self.not_show_in)
    }

    /// The command as program and arguments, without `%f`-style field codes.
    pub fn command(&self) -> Vec<String> {
        split_command(&self.exec)
            .into_iter()
            .filter(|word| !(word.len() == 2 && word.starts_with('%') && word != "%%"))
            .map(|word| word.replace("%%", "%"))
            .collect()
    }
}

/// Returns `text` with the keys of the main group set to the given (unescaped) values.
/// Everything else, including comments and translations, stays as it is.
pub fn with_values(text: &str, values: &[(&str, &str)]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut pending: Vec<&(&str, &str)> = values.iter().collect();
    let mut is_in_main_group = false;
    let mut insertion_index = None;

    for line in text.lines() {
        let trimmed_line = line.trim();
        if trimmed_line.starts_with('[') {
            is_in_main_group = trimmed_line == MAIN_GROUP;
        }
        let key = line.split_once('=').map(|(key, _)| key.trim());
        let replacement =
            key.filter(|_| is_in_main_group).and_then(|key| values.iter().find(|(name, _)| *name == key));
        match replacement {
            Some((name, value)) => {
                // A repeated key is dropped, only the first position is kept.
                if let Some(index) = pending.iter().position(|(pending_name, _)| pending_name == name) {
                    pending.remove(index);
                    lines.push(format!("{name}={}", escape(value)));
                }
            }
            None => lines.push(line.to_owned()),
        }
        if is_in_main_group && !trimmed_line.is_empty() {
            insertion_index = Some(lines.len());
        }
    }

    let insertion_index = insertion_index.unwrap_or_else(|| {
        lines.insert(0, MAIN_GROUP.to_owned());
        1
    });
    for (offset, (name, value)) in pending.into_iter().enumerate() {
        lines.insert(insertion_index + offset, format!("{name}={}", escape(value)));
    }
    lines.join("\n") + "\n"
}

/// Splits an `Exec` value into words, honouring double quotes and backslashes.
pub fn split_command(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut is_in_word = false;
    let mut is_quoted = false;
    let mut characters = command.chars();

    while let Some(character) = characters.next() {
        match character {
            '"' => {
                is_quoted = !is_quoted;
                is_in_word = true;
            }
            '\\' => {
                word.extend(characters.next());
                is_in_word = true;
            }
            _ if character.is_whitespace() && !is_quoted => {
                if is_in_word {
                    words.push(std::mem::take(&mut word));
                    is_in_word = false;
                }
            }
            _ => {
                word.push(character);
                is_in_word = true;
            }
        }
    }
    if is_in_word {
        words.push(word);
    }
    words
}

/// Quotes one argument for an `Exec` value when it needs it.
pub fn quote_argument(argument: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    let escaped_percent = argument.replace('%', "%%");
    if !argument.is_empty() && !argument.chars().any(|character| RESERVED.contains(character)) {
        return escaped_percent;
    }
    let mut quoted = String::from('"');
    for character in escaped_percent.chars() {
        if "\"`$\\".contains(character) {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

fn main_group_pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .map(str::trim)
        .skip_while(|line| *line != MAIN_GROUP)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
}

fn split_list(value: &str) -> Vec<String> {
    value.split(';').map(str::trim).filter(|item| !item.is_empty()).map(str::to_owned).collect()
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn unescape(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            result.push(character);
            continue;
        }
        match characters.next() {
            Some('s') => result.push(' '),
            Some('n') => result.push('\n'),
            Some('t') => result.push('\t'),
            Some('r') => result.push('\r'),
            Some('\\') => result.push('\\'),
            Some(other) => result.extend(['\\', other]),
            None => result.push('\\'),
        }
    }
    result
}

fn escape(value: &str) -> String {
    value.replace('\\', r"\\").replace('\n', r"\n").replace('\t', r"\t").replace('\r', r"\r")
}

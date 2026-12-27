//! Errors shared by the whole crate. They are `Clone` so they can travel in UI messages.

use std::fmt;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A file system operation failed.
    Io { path: PathBuf, detail: String },
    /// A program ran but reported a failure.
    CommandFailed { program: String, detail: String },
    /// A program that is needed is not installed.
    MissingProgram(String),
    /// Other installed packages need the one that should be removed.
    RequiredBy(Vec<String>),
    /// The user closed the password dialog.
    AuthorizationCancelled,
    /// The system refused, or there is no polkit agent to ask for the password.
    NotAuthorized,
    /// Hyunarium itself refuses because the operation would be dangerous or invalid.
    Refused(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The removal would take away a package the system cannot live without.
    EssentialPackage(String),
    /// The path is outside the folders Hyunarium may delete from.
    ProtectedPath(PathBuf),
    /// A running program uses the folder.
    InUse(PathBuf),
    /// The service is required for the session or the boot.
    EssentialService(String),
    /// The process ended (or its id now belongs to another process).
    ProcessGone,
    /// Killing this process would take the system or Hyunarium itself down.
    ProtectedProcess,
    EmptyName,
    EmptyCommand,
    /// The first word of the command is not an executable program.
    NotExecutable(String),
    /// A package or unit name with characters that never occur in real names.
    InvalidName(String),
    /// Not a backup of Hyunarium, incomplete, or made by a newer version.
    DamagedBackup(PathBuf),
}

impl Error {
    pub fn io(path: &Path, error: &std::io::Error) -> Self {
        Self::Io { path: path.to_owned(), detail: error.to_string() }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, detail } => write!(formatter, "{}: {detail}", path.display()),
            Self::CommandFailed { program, detail } => write!(formatter, "{program}: {detail}"),
            Self::MissingProgram(program) => write!(formatter, "{program} is not installed"),
            Self::RequiredBy(packages) => write!(formatter, "required by {}", packages.join(", ")),
            Self::AuthorizationCancelled => formatter.write_str("authorization cancelled"),
            Self::NotAuthorized => formatter.write_str("not authorized"),
            Self::Refused(refusal) => write!(formatter, "refused: {refusal:?}"),
        }
    }
}

impl std::error::Error for Error {}

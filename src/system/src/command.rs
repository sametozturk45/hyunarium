//! Running other programs, as the user or as root through polkit.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use crate::error::{Error, Refusal, Result};

/// Directories root commands are taken from. `PATH` is not used on purpose: a program in
/// the home directory must never run as root.
const TRUSTED_DIRECTORIES: [&str; 4] = ["/usr/bin", "/usr/sbin", "/bin", "/sbin"];

/// Exit codes of `pkexec` itself.
const PKEXEC_DISMISSED: i32 = 126;
const PKEXEC_NOT_AUTHORIZED: i32 = 127;

/// One program with its arguments. Never goes through a shell as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub program: String,
    pub arguments: Vec<String>,
}

impl Invocation {
    pub fn new<Argument: Into<String>>(program: &str, arguments: impl IntoIterator<Item = Argument>) -> Self {
        Self { program: program.to_owned(), arguments: arguments.into_iter().map(Into::into).collect() }
    }
}

/// A program from the trusted system directories.
pub fn find_system_program(program: &str) -> Option<PathBuf> {
    TRUSTED_DIRECTORIES.iter().map(|directory| Path::new(directory).join(program)).find(|path| path.is_file())
}

pub fn is_installed(program: &str) -> bool {
    find_system_program(program).is_some()
}

/// Runs a program as the user and returns its standard output.
pub fn run(program: &str, arguments: &[&str]) -> Result<String> {
    let output = execute(program, arguments)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(failure(program, &output))
    }
}

/// Like [`run`], but returns the output even when the program exits with an error.
/// Some package tools report "nothing found" or partial results that way.
pub fn run_lenient(program: &str, arguments: &[&str]) -> Result<String> {
    execute(program, arguments).map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Like [`run`], for tools whose exit code says more than success or failure: the listed
/// codes count as success too.
pub fn run_accepting(program: &str, arguments: &[&str], accepted_codes: &[i32]) -> Result<String> {
    let output = execute(program, arguments)?;
    let is_accepted = output.status.code().is_some_and(|code| code == 0 || accepted_codes.contains(&code));
    if is_accepted {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(failure(program, &output))
    }
}

/// Runs a program that takes long and hands over every line it prints, on either stream.
pub fn run_reporting(invocation: &Invocation, report: &mut dyn FnMut(&str)) -> Result<()> {
    run_reporting_accepting(invocation, &[], report)
}

/// Like [`run_reporting`]; the listed exit codes count as success too.
pub fn run_reporting_accepting(
    invocation: &Invocation,
    accepted_codes: &[i32],
    report: &mut dyn FnMut(&str),
) -> Result<()> {
    let mut command = Command::new(&invocation.program);
    command.args(&invocation.arguments).env("LC_ALL", "C");
    let output = report_output(&invocation.program, command, report)?;
    let is_accepted = output.status.code().is_some_and(|code| code == 0 || accepted_codes.contains(&code));
    if is_accepted { Ok(()) } else { Err(failure(&invocation.program, &output)) }
}

/// Runs programs one after the other as root behind a single password dialog and stops at the
/// first failure. Every line they print is handed over.
pub fn run_steps_as_root(invocations: &[Invocation], report: &mut dyn FnMut(&str)) -> Result<()> {
    run_steps_as_root_with_optional(invocations, &[], report)
}

/// Like [`run_steps_as_root`], followed by programs that may fail without any consequence.
pub fn run_steps_as_root_with_optional(
    required: &[Invocation],
    optional: &[Invocation],
    report: &mut dyn FnMut(&str),
) -> Result<()> {
    let Some(first) = required.first().or(optional.first()) else { return Ok(()) };
    let mut script = root_steps_script(required)?;
    for invocation in optional {
        script.push_str(&format!("{} || true\n", root_line(invocation)?));
    }
    let mut command = Command::new(pkexec()?);
    command.args(["/bin/sh", "-c", &script]);
    let output = report_output(&first.program, command, report)?;
    root_result(&first.program, &output).map(|_| ())
}

/// The shell script behind [`run_steps_as_root`]. Every word is quoted.
pub fn root_steps_script(invocations: &[Invocation]) -> Result<String> {
    let lines = invocations.iter().map(|invocation| Ok(format!("{} || exit 1\n", root_line(invocation)?)));
    // pkexec starts with an empty environment; the tools should not translate their output.
    Ok(format!("export LC_ALL=C\n{}", lines.collect::<Result<String>>()?))
}

/// The program writes into an anonymous file and not into a pipe: a package manager must not
/// be stopped in the middle of its work because Hyunarium went away.
fn report_output(program: &str, mut command: Command, report: &mut dyn FnMut(&str)) -> Result<Output> {
    const POLL_INTERVAL: Duration = Duration::from_millis(120);
    /// Enough to explain a failure.
    const KEPT_LINES: usize = 40;
    let io_error = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound => Error::MissingProgram(program.to_owned()),
        _ => Error::io(Path::new(program), &error),
    };
    let file = rustix::fs::memfd_create("hyunarium-output", rustix::fs::MemfdFlags::CLOEXEC)
        .map(File::from)
        .map_err(|error| io_error(error.into()))?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(file.try_clone().map_err(io_error)?)
        .stderr(file.try_clone().map_err(io_error)?)
        .process_group(0)
        .spawn()
        .map_err(io_error)?;

    let mut kept_lines: Vec<String> = Vec::new();
    let mut unfinished = Vec::new();
    let mut offset = 0;
    let status = loop {
        // Asked before reading, so nothing written in between is lost.
        let status = child.try_wait().map_err(io_error)?;
        let mut buffer = [0; 16 * 1024];
        loop {
            let count = file.read_at(&mut buffer, offset).map_err(io_error)?;
            if count == 0 {
                break;
            }
            offset += count as u64;
            unfinished.extend_from_slice(&buffer[..count]);
        }
        if status.is_some() {
            unfinished.push(b'\n');
        }
        // Progress bars return to the start of the line.
        while let Some(end) = unfinished.iter().position(|byte| matches!(byte, b'\n' | b'\r')) {
            let line: Vec<u8> = unfinished.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line[..end]).trim_end().to_owned();
            if line.is_empty() {
                continue;
            }
            report(&line);
            kept_lines.push(line);
        }
        kept_lines.drain(..kept_lines.len().saturating_sub(KEPT_LINES));
        match status {
            Some(status) => break status,
            None => std::thread::sleep(POLL_INTERVAL),
        }
    };
    Ok(Output { status, stdout: kept_lines.join("\n").into_bytes(), stderr: Vec::new() })
}

/// Runs a program as root. The polkit agent of the desktop asks for the password.
pub fn run_as_root(invocation: &Invocation) -> Result<String> {
    let program_path = find_system_program(&invocation.program)
        .ok_or_else(|| Error::MissingProgram(invocation.program.clone()))?;
    let output = Command::new(pkexec()?)
        .arg(program_path)
        .args(&invocation.arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Error::io(Path::new("pkexec"), &error))?;
    root_result(&invocation.program, &output)
}

/// Runs several programs as root behind a single password dialog. All of them run even if
/// one fails; the result is an error when any of them failed.
pub fn run_all_as_root(invocations: &[Invocation]) -> Result<String> {
    match invocations {
        [] => return Ok(String::new()),
        [invocation] => return run_as_root(invocation),
        _ => {}
    }

    let output = Command::new(pkexec()?)
        .args(["/bin/sh", "-c", &root_script(invocations)?])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Error::io(Path::new("pkexec"), &error))?;
    root_result("sh", &output)
}

/// The shell script behind [`run_all_as_root`]. Every word is quoted.
pub fn root_script(invocations: &[Invocation]) -> Result<String> {
    let mut script = String::from("result=0\n");
    for invocation in invocations {
        script.push_str(&root_line(invocation)?);
        script.push_str(" || result=1\n");
    }
    script.push_str("exit $result\n");
    Ok(script)
}

fn root_line(invocation: &Invocation) -> Result<String> {
    let program_path = find_system_program(&invocation.program)
        .ok_or_else(|| Error::MissingProgram(invocation.program.clone()))?;
    let program = program_path.to_string_lossy();
    let words = std::iter::once(program.as_ref()).chain(invocation.arguments.iter().map(String::as_str));
    Ok(words.map(quote_for_shell).collect::<Vec<_>>().join(" "))
}

/// Refuses names that could be read as an option or smuggle in anything unexpected.
pub fn validate_name(name: &str) -> Result<()> {
    let is_valid = name.chars().next().is_some_and(|first| first.is_alphanumeric() || first == '_')
        && name.chars().all(|character| character.is_alphanumeric() || "+-._:@~\\".contains(character));
    if is_valid { Ok(()) } else { Err(Error::Refused(Refusal::InvalidName(name.to_owned()))) }
}

fn quote_for_shell(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn pkexec() -> Result<PathBuf> {
    find_system_program("pkexec").ok_or_else(|| Error::MissingProgram("pkexec".to_owned()))
}

fn execute(program: &str, arguments: &[&str]) -> Result<Output> {
    Command::new(program)
        .args(arguments)
        // Parsers rely on untranslated output.
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Error::MissingProgram(program.to_owned()),
            _ => Error::io(Path::new(program), &error),
        })
}

fn root_result(program: &str, output: &Output) -> Result<String> {
    match output.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        Some(PKEXEC_DISMISSED) => Err(Error::AuthorizationCancelled),
        Some(PKEXEC_NOT_AUTHORIZED) => Err(Error::NotAuthorized),
        _ => Err(failure(program, output)),
    }
}

/// The last lines of the output usually carry the reason. Some tools split it over both
/// streams, so errors come last but both are kept.
fn failure(program: &str, output: &Output) -> Error {
    const MAXIMUM_LINES: usize = 6;
    let text = [&output.stdout, &output.stderr].map(|stream| String::from_utf8_lossy(stream)).join("\n");
    let dependents = parse_dependents(&text);
    if !dependents.is_empty() {
        return Error::RequiredBy(dependents);
    }
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    let detail = lines[lines.len().saturating_sub(MAXIMUM_LINES)..].join("\n");
    Error::CommandFailed {
        program: program.to_owned(),
        detail: if detail.is_empty() { output.status.to_string() } else { detail },
    }
}

/// Packages that block a removal, from the messages of pacman and rpm:
/// `:: removing a breaks dependency 'a' required by b` and `a is needed by (installed) b-1.0`.
pub fn parse_dependents(output: &str) -> Vec<String> {
    let mut dependents: Vec<String> = Vec::new();
    for line in output.lines() {
        let dependent = match line.split_once("' required by ") {
            Some((_, name)) if line.contains("breaks dependency") => Some(name),
            _ => line.split_once(" is needed by (installed) ").map(|(_, name)| name),
        };
        if let Some(name) = dependent.map(str::trim)
            && !dependents.iter().any(|known_name| known_name == name)
        {
            dependents.push(name.to_owned());
        }
    }
    dependents
}

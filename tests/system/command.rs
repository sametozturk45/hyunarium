use std::process::Command;

use hyunarium_system::Error;
use hyunarium_system::command::{Invocation, parse_dependents, root_script, run, validate_name};

#[test]
fn root_scripts_quote_every_word_and_report_failures() {
    let script = root_script(&[
        Invocation::new("false", Vec::<String>::new()),
        Invocation::new("echo", ["it's; $(touch /tmp/never)"]),
    ])
    .expect("script");
    let output = Command::new("sh").args(["-c", &script]).output().expect("sh");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "it's; $(touch /tmp/never)\n");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn names_that_look_like_options_or_shell_text_are_refused() {
    for name in ["-Rdd", "", "a b", "a;b", "$(x)", "../x"] {
        assert!(validate_name(name).is_err(), "{name}");
    }
    for name in ["gtk+3", "lib32-glibc", "org.gimp.GIMP", "getty@tty1", "0ad", "app-x\\x2dy@autostart"] {
        assert!(validate_name(name).is_ok(), "{name}");
    }
}

#[test]
fn names_the_packages_that_block_a_removal() {
    let pacman = ":: removing vlc breaks dependency 'vlc' required by ark\n:: removing vlc breaks dependency 'libvlc' required by ark\nerror: failed";
    assert_eq!(parse_dependents(pacman), ["ark"]);
    assert_eq!(parse_dependents("\tzlib is needed by (installed) git-2.1\n"), ["git-2.1"]);
    assert!(parse_dependents("package x is required by you").is_empty());
}

#[test]
fn failures_carry_the_reason() {
    let Err(Error::CommandFailed { detail, .. }) = run("ls", &["/no/such/folder"]) else {
        panic!("must fail")
    };
    assert!(detail.contains("No such file"));
    assert_eq!(run("no-such-program", &[]), Err(Error::MissingProgram("no-such-program".to_owned())));
}

#[test]
fn reports_every_line_of_a_long_running_program() {
    let script = "printf 'one\\ntwo\\rthree\\n'; sleep 0.2; echo four >&2; printf five; exit 3";
    let mut lines = Vec::new();
    let result =
        hyunarium_system::command::run_reporting(&Invocation::new("sh", ["-c", script]), &mut |line| {
            lines.push(line.to_owned());
        });
    assert_eq!(lines, ["one", "two", "three", "four", "five"]);
    assert!(result.is_err_and(|error| error.to_string().contains("five")));
}

#[test]
fn steps_stop_at_the_first_failure() {
    let script =
        hyunarium_system::command::root_steps_script(&[Invocation::new("sh", ["it's"])]).expect("script");
    assert!(script.contains(r"'it'\''s' || exit 1"), "{script}");
}

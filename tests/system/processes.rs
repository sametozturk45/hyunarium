use std::process::Command;

use hyunarium_system::error::{Error, Refusal};
use hyunarium_system::processes::{
    ProcessOrigin, ProcessSampler, end_processes, parse_graphics_client, parse_process_status,
    parse_user_names, program_name, script_of, windows_program,
};

#[test]
fn process_names_may_contain_parentheses_and_spaces() {
    let status = parse_process_status("42 (a) b (c)) S 7 42 42 0 -1 0 1 0 0 0 30 12 0 0 20 0 1 0 9000 1 2")
        .expect("status");
    assert_eq!(status.name, "a) b (c)");
    assert_eq!((status.parent_pid, status.cpu_ticks, status.started_at), (7, 42, 9000));
}

fn name_of(thread_name: &str, arguments: &[&str]) -> String {
    let arguments = arguments.iter().map(|word| (*word).to_owned()).collect();
    program_name(thread_name, &ProcessOrigin { arguments, ..ProcessOrigin::default() })
}

#[test]
fn programs_are_named_by_their_file_and_not_by_their_thread() {
    let game = r"S:\steamapps\common\Palworld\Pal\Binaries\Win64\Palworld-Win64-Shipping.exe";
    assert_eq!(name_of("GameThread", &[game, "Pal"]), "Palworld-Win64-Shipping.exe");
    assert_eq!(name_of("CrGpuMain", &["S:/x/EpicWebHelper.exe", "--type=gpu-process"]), "EpicWebHelper.exe");
    assert_eq!(
        name_of("plasma-browser-", &["/usr/bin/plasma-browser-integration-host"]),
        "plasma-browser-integration-host"
    );
    assert_eq!(name_of("python3", &["/usr/bin/python3.13", "-u", "/opt/tool/proton", "run"]), "proton");
    assert_eq!(name_of("fish", &["-fish"]), "fish");
    assert_eq!(name_of("sshd-session", &["sshd-session: me [priv]"]), "sshd-session");
    assert_eq!(name_of("(udev-worker)", &["(udev-worker)"]), "(udev-worker)");
    assert_eq!(name_of("kworker", &[]), "kworker");
}

#[test]
fn text_after_a_command_option_is_not_a_script() {
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
    assert_eq!(script_of(&words(&["bash", "-c", "rm x"])), None);
    assert_eq!(script_of(&words(&["/usr/bin/bash", "/usr/bin/watcher"])), Some("/usr/bin/watcher"));
    assert_eq!(windows_program("/usr/bin/my.executor"), None);
    assert_eq!(windows_program(r"C:\Aspar2 Launcher.exe --x"), Some("Aspar2 Launcher.exe"));
}

#[test]
fn reads_what_a_process_uses_of_a_graphics_card() {
    let client = parse_graphics_client(
        "pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t7\ndrm-pdev:\t0000:03:00.0\n\
         drm-resident-vram:\t2 MiB\ndrm-memory-vram:\t9 KiB\ndrm-engine-gfx:\t50 ns\n",
    )
    .expect("client");
    assert_eq!((client.memory_bytes, client.engine_times), (2 << 20, vec![("gfx".to_owned(), 50)]));
    assert_eq!(parse_graphics_client("pos:\t0\n"), None);
}

#[test]
fn reads_user_names() {
    assert_eq!(parse_user_names("root:x:0:0::/root:/bin/sh\nhyuna:x:1000:1000::/:/bin/sh\n")[&1000], "hyuna");
}

#[test]
fn ends_exactly_the_listed_process() {
    let mut child = Command::new("sleep").arg("60").spawn().expect("sleep");
    let process = ProcessSampler::new()
        .sample()
        .into_iter()
        .find(|process| process.pid == child.id())
        .expect("own child is listed");
    assert_eq!(process.name, "sleep");
    assert!(process.is_own);

    // Same id, other start time: the id was reused.
    assert_eq!(
        end_processes(&[(process.pid, process.started_at + 1)], false),
        Err(Error::Refused(Refusal::ProcessGone))
    );
    end_processes(&[(process.pid, process.started_at)], false).expect("signal");
    assert!(!child.wait().expect("exit status").success());
}

#[test]
fn refuses_to_end_init_and_itself() {
    for pid in [0, 1, std::process::id()] {
        assert_eq!(end_processes(&[(pid, 0)], true), Err(Error::Refused(Refusal::ProtectedProcess)));
    }
}

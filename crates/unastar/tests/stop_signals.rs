//! The server binary stopped by the operating system saves and exits cleanly,
//! as it does for ctrl-c: SIGTERM and SIGHUP on Unix, ctrl-break on Windows
//! (the one console event another process can send; closing the console and
//! shutting the system down take the same path).

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A debug build takes a while to load its registries.
const DEADLINE: Duration = Duration::from_secs(120);

const CONFIG: &str = r#"
[server]
transport = "raknet"
bind_address = "127.0.0.1:0"
online_mode = false

[world.generator]
kind = "void_spawn_platform"
platform_radius_chunks = 1
"#;

/// The signals this process can send to a server it started.
#[cfg(unix)]
fn signals() -> Vec<&'static str> {
    if unastar::server::stop_signal::hangup_is_ignored() {
        println!("SKIPPED SIGHUP: this test runs with it ignored, and so would the server");
        return vec!["TERM"];
    }
    vec!["TERM", "HUP"]
}

#[cfg(unix)]
fn prepare(command: &mut Command) -> &mut Command {
    command
}

#[cfg(unix)]
fn ask_to_stop(server: &Child, signal: &str) {
    let sent = Command::new("kill")
        .args([&format!("-{signal}"), &server.id().to_string()])
        .status()
        .expect("kill runs");
    assert!(sent.success());
}

/// The signals this process can send to a server it started.
#[cfg(windows)]
fn signals() -> Vec<&'static str> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleCP() -> u32;
    }
    // SAFETY: the function takes nothing and touches no memory of ours.
    if unsafe { GetConsoleCP() } == 0 {
        println!(
            "SKIPPED a_stop_signal_saves_and_exits_cleanly: this process has no console, and \
             ctrl-break reaches a server only through a console both share"
        );
        return Vec::new();
    }
    vec!["ctrl-break"]
}

/// Its own process group, so the event reaches the server and not this test.
#[cfg(windows)]
fn prepare(command: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP)
}

#[cfg(windows)]
fn ask_to_stop(server: &Child, _: &str) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GenerateConsoleCtrlEvent(event: u32, process_group: u32) -> i32;
    }
    const CTRL_BREAK_EVENT: u32 = 1;
    // SAFETY: the function takes two integers and touches no memory of ours.
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, server.id()) };
    assert_ne!(
        sent,
        0,
        "ctrl-break was not sent: {}",
        std::io::Error::last_os_error()
    );
}

/// Ends the server when the test fails before it stopped.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_stop_signal_saves_and_exits_cleanly() {
    for signal in signals() {
        stops_cleanly_on(signal);
    }
}

fn stops_cleanly_on(signal: &str) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("unastar.toml"), CONFIG).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_unastar"));
    command
        .current_dir(directory.path())
        .env_remove("UNASTAR_CONFIG")
        .env("RUST_LOG", "info")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut server = Running(prepare(&mut command).spawn().expect("the server starts"));

    let stdout = server.0.stdout.take().unwrap();
    let (lines, output) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            println!("{line}");
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let left = || DEADLINE.saturating_sub(started.elapsed());
    while !output
        .recv_timeout(left())
        .expect("the server becomes ready")
        .contains("Server ready")
    {}
    let level_dat = directory.path().join("worlds/default/level.dat");
    assert!(!level_dat.exists(), "a new world is not saved yet");

    ask_to_stop(&server.0, signal);
    let mut saves = 0;
    while let Ok(line) = output.recv_timeout(left()) {
        saves += usize::from(line.contains("Player and chunk data saved"));
    }
    let status = loop {
        if let Some(status) = server.0.try_wait().expect("the server's status") {
            break status;
        }
        assert!(!left().is_zero(), "{signal}: the server never exits");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{signal}: {status}");
    assert_eq!(saves, 1, "everything is saved once");
    assert!(level_dat.exists(), "the level data is saved");
}

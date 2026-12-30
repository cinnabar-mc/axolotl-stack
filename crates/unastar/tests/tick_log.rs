//! The benchmark options of the server binary: `--bench-out` writes a line per tick, which
//! `--bench-summary` sums up, and a server without them writes nothing.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use unastar::ecs::TickStages;
use unastar::server::tick_log::{TickRecord, TickSummary, median};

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

fn unastar(directory: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_unastar"));
    command
        .args(args)
        .current_dir(directory)
        .env_remove("UNASTAR_CONFIG")
        .env("RUST_LOG", "info")
        .stdin(Stdio::piped());
    command
}

/// Ends the server when the test fails before it stopped.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// As its console does.
fn type_stop(server: &mut Child) {
    writeln!(server.stdin.take().unwrap(), "stop").unwrap();
}

/// As ctrl-c does, where a test can send it.
fn interrupt(server: &mut Child) {
    if cfg!(unix) {
        let id = server.id().to_string();
        let sent = Command::new("kill").args(["-INT", &id]).status();
        assert!(sent.expect("kill runs").success());
    } else {
        type_stop(server);
    }
}

/// Starts a server, waits until it is ready and `done`, and stops it by `stop`.
fn run(directory: &Path, args: &[&str], done: impl Fn() -> bool, stop: fn(&mut Child)) {
    let mut command = unastar(directory, args);
    let child = command.stdout(Stdio::piped()).spawn();
    let mut server = Running(child.expect("the server starts"));
    let mut lines = BufReader::new(server.0.stdout.take().unwrap()).lines();
    lines
        .by_ref()
        .map_while(Result::ok)
        .find(|line| line.contains("Server ready"))
        .expect("the server becomes ready");
    // Its output has to go somewhere.
    let rest = std::thread::spawn(move || lines.map_while(Result::ok).count());
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < DEADLINE, "the server does not tick");
        std::thread::sleep(Duration::from_millis(20));
    }
    stop(&mut server.0);
    assert!(server.0.wait().unwrap().success());
    rest.join().unwrap();
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_server_logs_its_ticks_only_when_asked() {
    const TICKS: usize = 20;
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("unastar.toml"), CONFIG).unwrap();
    let log = directory.path().join("run.jsonl");
    let logged = || std::fs::read_to_string(&log).unwrap_or_default();

    run(directory.path(), &[], || true, type_stop);
    assert!(!log.exists());

    let args = ["--bench-out", "run.jsonl", "--bench-seed", "7"];
    let mut ticks = 0;
    for stop in [type_stop, interrupt] {
        let enough = || logged().lines().count() >= TICKS;
        std::fs::write(&log, "").unwrap();
        run(directory.path(), &args, enough, stop);
        let text = logged();
        assert!(text.ends_with('\n'));
        let lines = text.lines().map(serde_json::from_str::<TickRecord>);
        let records: Vec<TickRecord> = lines.collect::<Result<_, _>>().unwrap();
        ticks = records.len() as u64;
        assert!(records.iter().map(|record| record.tick).eq(1..=ticks));
        for record in &records {
            assert!(record.mspt_ms > 0.0, "{record:?}");
            for stage in [
                "packets", "blocks", "physics", "entities", "fuses", "redstone", "chunks",
            ] {
                assert!(record.stages_ms.contains_key(stage), "{stage}: {record:?}");
            }
            assert_eq!(record.players_online, 0);
            assert_eq!(record.wire_bytes_out, 0);
        }
    }

    let output = unastar(directory.path(), &["--bench-summary", "run.jsonl"]).output();
    let output = output.unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["ticks"], ticks);
}

/// The run would not measure what it was meant to.
#[test]
fn a_misspelt_benchmark_option_stops_the_start() {
    let directory = tempfile::tempdir().unwrap();
    for (args, complaint) in [
        (&["--bench-seed", "seven"][..], "--bench-seed must be"),
        (
            &["--bench-out", "--bench-seed", "7"],
            "--bench-out needs a value",
        ),
        (
            &["--bench-summary", "run.jsonl", "--bench-seed", "7"],
            "starts no server",
        ),
        // Also beside a question that starts no server.
        (
            &["--bench-out", "--capabilities"],
            "--bench-out needs a value",
        ),
        (
            &["--capabilities", "--bench-seed", "seven"],
            "--bench-seed must be",
        ),
        (&["--bench-sed", "7"], "no option --bench-sed"),
        (&["--bench-out", "missing/run.jsonl"], "cannot write"),
    ] {
        let output = unastar(directory.path(), args).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
        assert!(stderr(&output).contains(complaint), "{}", stderr(&output));
        assert!(!directory.path().join("worlds").exists());
    }
}

/// Old logs can have fewer samples for a stage than for the whole tick.
#[test]
fn summary_ranks_recorded_samples_and_counts_only_ticks_over_budget() {
    let records = (1..=100)
        .rev()
        .map(|tick| {
            let mut record = TickRecord {
                tick,
                mspt_ms: tick as f64,
                ..TickRecord::default()
            };
            if tick <= 20 {
                record.stages_ms.insert("blocks".into(), tick as f64);
            }
            record
        })
        .collect::<Vec<_>>();
    let summary = TickSummary::of(&records).unwrap();
    let json = serde_json::to_value(summary).unwrap();
    assert_eq!(json["mspt_p50_ms"], 50.0);
    assert_eq!(json["mspt_p95_ms"], 95.0);
    assert_eq!(json["mspt_p99_ms"], 99.0);
    assert_eq!(json["ticks_over_50ms"], 50);
    assert_eq!(
        json["stages_ms"]["blocks"],
        serde_json::json!({"p50": 10.0, "p95": 19.0, "p99": 20.0, "max": 20.0})
    );
}

#[test]
fn slow_ticks_rank_the_total_time_of_each_stage() {
    let mut stages = TickStages::default();
    let start = Instant::now();
    for (stage, at) in [
        ("entities", 0),
        ("redstone", 6),
        ("entities", 15),
        ("fuses", 21),
    ] {
        stages.mark_at(stage, start + Duration::from_millis(at));
    }
    assert_eq!(
        stages.slowest(start + Duration::from_millis(23), 2),
        "entities=12.0 redstone=9.0"
    );
}

#[test]
fn benchmark_durations_use_the_lower_median() {
    assert_eq!(
        median(vec![Duration::from_secs(1), Duration::ZERO]),
        Duration::ZERO
    );
}

#[test]
#[should_panic(expected = "median requires at least one sample")]
fn empty_benchmark_has_no_median() {
    median(Vec::new());
}

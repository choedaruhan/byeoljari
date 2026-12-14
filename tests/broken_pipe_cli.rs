#![cfg(unix)]
//! End-to-end coverage for the broken-pipe handling in `main`.
//!
//! The bug: `byeol status | head -2` made `println!` panic on EPIPE and exit
//! 101. These tests wire the real binary's stdout to a socketpair whose peer is
//! already closed, so the very first write fails deterministically (no race
//! with a reader). The contract is: EPIPE exits 0 silently, while normal output
//! and non-pipe error paths are byte-for-byte unchanged.
//!
//! Every child process runs against its own [`Fixture`]: one minimal skill, an
//! empty data directory and an empty `HOME`. Without that the tests are not
//! hermetic — `byeol status` reads the ambient skill roots and exits 1 when
//! there are none (CI), and `byeol find` appends to the developer's real
//! `queries.jsonl`.

use std::ops::Deref;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// Owns a temp directory and removes it even when an assertion panics.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before UNIX epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "byeol-broken-pipe-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A self-contained environment for one test: a single fixture skill plus empty
/// data/home directories, so no ambient skill root or user data file is read.
struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new("fixture");
        let skill = dir.join("skills").join("fixture");
        std::fs::create_dir_all(&skill).expect("create fixture skill dir");
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: Fixture Skill\ndescription: Minimal skill that keeps the broken-pipe tests hermetic.\n---\n\nBody text for the fixture skill.\n",
        )
        .expect("write fixture SKILL.md");
        std::fs::create_dir_all(dir.join("data")).expect("create data dir");
        std::fs::create_dir_all(dir.join("home")).expect("create home dir");
        Self { dir }
    }

    /// The real binary, scoped to the fixture. `BYEOLJARI_SKILLS` replaces skill
    /// discovery entirely (`src/search.rs`), so it works for every subcommand
    /// that reads skills; `version`/`help` simply ignore it.
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_byeol"));
        cmd.args(args)
            .env("BYEOLJARI_SKILLS", self.dir.join("skills"))
            .env("BYEOLJARI_NO_LOG", "1")
            .env("XDG_DATA_HOME", self.dir.join("data"))
            .env("HOME", self.dir.join("home"));
        cmd
    }
}

/// Every command that writes to stdout, including the `--json` shapes.
const COMMANDS: &[&[&str]] = &[
    &["status"],
    &["status", "--json"],
    &["help"],
    &["version"],
    &["stats"],
    &["stats", "--json"],
    &["misses"],
    &["eval"],
    &["find", "rust"],
];

/// Runs the binary with a stdout that is guaranteed to reject every write.
fn run_with_closed_stdout(fixture: &Fixture, args: &[&str]) -> Output {
    let (parent_end, child_end) = UnixStream::pair().expect("create socketpair");
    // Drop the peer before spawning: the child's first write hits EPIPE.
    drop(child_end);
    let fd: OwnedFd = parent_end.into();
    fixture
        .command(args)
        .stdout(Stdio::from(fd))
        .output()
        .expect("run byeol with a closed stdout")
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn assert_no_panic(output: &Output, context: &str) {
    let err = stderr_text(output);
    assert!(
        !err.contains("panicked"),
        "{context}: panicked on a closed stdout\nstderr: {err}"
    );
    assert!(
        !err.contains("Broken pipe"),
        "{context}: leaked a broken-pipe diagnostic\nstderr: {err}"
    );
}

#[test]
fn closed_stdout_exits_cleanly_for_every_command() {
    let fixture = Fixture::new();
    for args in COMMANDS {
        let context = format!("byeol {}", args.join(" "));
        let closed = run_with_closed_stdout(&fixture, args);
        assert_eq!(
            closed.status.code(),
            Some(0),
            "{context}: a closed stdout must exit 0\nstderr: {}",
            stderr_text(&closed)
        );
        assert_no_panic(&closed, &context);

        // Commands that are quiet on stderr normally must stay quiet; ones
        // that always warn (e.g. `eval` about uninstalled skills) keep their
        // existing diagnostics.
        let normal = fixture
            .command(args)
            .output()
            .expect("run byeol normally");
        if normal.stderr.is_empty() {
            assert!(
                closed.stderr.is_empty(),
                "{context}: unexpected stderr\nstderr: {}",
                stderr_text(&closed)
            );
        }
    }
}

#[test]
fn normal_output_and_json_are_unchanged() {
    let fixture = Fixture::new();
    for args in COMMANDS {
        let context = format!("byeol {}", args.join(" "));
        let output = fixture
            .command(args)
            .output()
            .expect("run byeol normally");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{context}: normal run must exit 0\nstderr: {}",
            stderr_text(&output)
        );
        let text = stdout_text(&output);
        assert!(!text.is_empty(), "{context}: normal run produced no stdout");
        assert_no_panic(&output, &context);

        if args.contains(&"--json") {
            let trimmed = text.trim();
            assert!(
                trimmed.starts_with('{') && trimmed.ends_with('}'),
                "{context}: --json output is not a JSON object: {trimmed}"
            );
            let parsed: serde_json::Value =
                serde_json::from_str(&text).expect("--json output must be valid JSON");
            assert!(
                parsed.is_object(),
                "{context}: --json top level must be an object"
            );
        }
    }
}

#[test]
fn unknown_command_still_exits_with_2() {
    let fixture = Fixture::new();
    let output = fixture
        .command(&["nope"])
        .output()
        .expect("run byeol nope");
    assert_eq!(
        output.status.code(),
        Some(2),
        "unknown commands keep their exit code\nstderr: {}",
        stderr_text(&output)
    );
    let err = stderr_text(&output);
    assert!(
        err.contains("unknown command \"nope\""),
        "unknown command should name itself: {err}"
    );
}

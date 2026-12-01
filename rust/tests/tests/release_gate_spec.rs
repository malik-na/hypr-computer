//! #36: the release gate. `tests/live/record.sh` turns a live run's summary
//! into a commit status, `tests/live/gate.sh` passes a commit only with a
//! passing live run on every machine labelled in `tests/live/required` (the
//! v1.0 bar: the live suite passes on one Mac, `mac-1`, whatever Hyprland it
//! runs; a second Mac later is one more line there), and
//! `scripts/release.sh` refuses to release a commit the gate doesn't pass,
//! before it asks anything or changes anything.
//!
//! These run in `cargo test` (they are not live): `gh` is a stub that
//! answers from files and records what it was asked, and the release runs
//! in a throwaway repo with a throwaway origin.
#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use std::io::Write;

const REPO: &str = "example/hypr-computer";

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A stub `gh`: `repo view` names [`REPO`]; `api repos/<r>/commits/<sha>/status`
/// prints `statuses/<sha>` ("context<TAB>state" lines, as the gate's `--jq`
/// asks); `run list` (release.sh's check for the rust and ci runs, #184) always
/// answers one green run; every call is recorded in `calls`, one per line; anything else fails.
struct Gh {
    dir: tempfile::TempDir,
}

impl Gh {
    fn new() -> Gh {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(dir.path().join("statuses")).unwrap();
        let script = format!(
            r#"#!/usr/bin/env bash
d='{d}'
printf '%s\n' "$*" >> "$d/calls"
case "$1 $2" in
  "repo view") echo '{REPO}'; exit 0 ;;
  "api repos/{REPO}/commits/"*)
    sha=${{2#repos/{REPO}/commits/}}; sha=${{sha%/status}}
    cat "$d/statuses/$sha" 2>/dev/null; exit 0 ;;
  "api -X") exit 0 ;;
  "run list") printf 'completed\tsuccess\n'; exit 0 ;;
esac
exit 1
"#,
            d = dir.path().display()
        );
        fs::write(bin.join("gh"), script).unwrap();
        fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
        Gh { dir }
    }

    /// The commit `sha` has these statuses.
    fn statuses(&self, sha: &str, statuses: &[(&str, &str)]) {
        let lines: String = statuses
            .iter()
            .map(|(context, state)| format!("{context}\t{state}\n"))
            .collect();
        fs::write(self.dir.path().join("statuses").join(sha), lines).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// A command with this stub first on PATH.
    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        cmd.env("PATH", path)
            .env_remove("HC_LIVE_REPO")
            .env_remove("GH_TOKEN");
        cmd
    }
}

fn passing(label: &str) -> (String, &'static str) {
    (format!("live suite ({label})"), "success")
}

fn gate(gh: &Gh, sha: &str) -> Output {
    gh.command("bash")
        .arg(source().join("tests/live/gate.sh"))
        .arg(sha)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn the_required_machine_is_the_one_mac() {
    let required = fs::read_to_string(source().join("tests/live/required")).unwrap();
    let labels: Vec<&str> = required
        .lines()
        .map(|l| l.split('#').next().unwrap().trim())
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(labels, ["mac-1"]);
}

#[test]
fn the_gate_passes_only_with_a_passing_run_on_every_required_machine() {
    // mac-1 is required; mac-2 and ci are labels the gate doesn't need.
    let (a, b) = (passing("mac-1"), passing("mac-2"));
    let cases: Vec<(Vec<(&str, &str)>, bool)> = vec![
        (vec![], false),
        (vec![(&b.0, b.1)], false),
        (vec![(&a.0, "failure"), (&b.0, b.1)], false),
        (vec![(&a.0, "pending"), (&b.0, b.1)], false),
        (vec![("ci", "success"), (&b.0, b.1)], false),
        (vec![(&a.0, a.1)], true),
        (vec![(&a.0, a.1), (&b.0, b.1)], true),
        (
            vec![("ci", "failure"), (&a.0, a.1), (&b.0, "failure")],
            true,
        ),
    ];
    for (statuses, passes) in cases {
        let gh = Gh::new();
        gh.statuses(SHA, &statuses);
        let out = gate(&gh, SHA);
        assert_eq!(
            out.status.code(),
            Some(if passes { 0 } else { 1 }),
            "with statuses {statuses:?} the gate must {}: {}",
            if passes { "pass" } else { "fail" },
            said(&out)
        );
        if !passes {
            assert!(
                said(&out).contains("mac-1"),
                "it must name the machine whose run is missing: {}",
                said(&out)
            );
        }
        assert!(
            gh.calls()
                .iter()
                .any(|c| c.contains(&format!("commits/{SHA}/status"))),
            "the gate must ask about the commit it was given: {:?}",
            gh.calls()
        );
    }
}

#[test]
fn a_passing_run_of_another_commit_does_not_count() {
    let gh = Gh::new();
    let (a, b) = (passing("mac-1"), passing("mac-2"));
    gh.statuses(
        "ffffffffffffffffffffffffffffffffffffffff",
        &[(&a.0, a.1), (&b.0, b.1)],
    );
    let out = gate(&gh, SHA);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("mac-1"), "{}", said(&out));
}

fn summary(dir: &Path, changes: &[(&str, &str)]) -> PathBuf {
    let mut fields = vec![
        ("suite", "hypr-computer-live"),
        ("commit", SHA),
        ("clean", "yes"),
        ("filtered", "no"),
        ("result", "pass"),
        ("scenarios", "20"),
        ("passed", "20"),
        ("failed", "0"),
        ("missing", "0"),
        ("hyprland", "0.57.2"),
        ("claude", "2.1.332"),
        ("arch", "aarch64"),
    ];
    for (k, v) in changes {
        fields.iter_mut().find(|(n, _)| n == k).unwrap().1 = v;
    }
    let path = dir.join("summary");
    let mut f = fs::File::create(&path).unwrap();
    for (k, v) in fields {
        writeln!(f, "{k}={v}").unwrap();
    }
    path
}

fn record(gh: &Gh, file: &Path, machine: Option<&str>) -> Output {
    let mut cmd = gh.command("bash");
    cmd.arg(source().join("tests/live/record.sh")).arg(file);
    match machine {
        Some(label) => cmd.env("HC_LIVE_MACHINE", label),
        None => cmd.env_remove("HC_LIVE_MACHINE"),
    };
    cmd.output().unwrap()
}

#[test]
fn record_sets_success_only_for_a_whole_clean_passing_run() {
    let cases: Vec<(Vec<(&str, &str)>, &str)> = vec![
        (vec![], "success"),
        (
            vec![("result", "fail"), ("passed", "19"), ("failed", "1")],
            "failure",
        ),
        (vec![("clean", "no")], "failure"),
        (vec![("filtered", "yes")], "failure"),
    ];
    for (changes, state) in cases {
        let gh = Gh::new();
        let file = summary(gh.dir.path(), &changes);
        let out = record(&gh, &file, Some("mac-2"));
        assert!(out.status.success(), "record.sh failed: {}", said(&out));
        let posts: Vec<String> = gh
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("api -X POST"))
            .collect();
        assert_eq!(posts.len(), 1, "one status per run: {:?}", gh.calls());
        let post = &posts[0];
        assert!(
            post.contains(&format!("repos/{REPO}/statuses/{SHA}"))
                && post.contains(&format!("state={state}"))
                && post.contains("context=live suite (mac-2)")
                && post.contains("Hyprland 0.57"),
            "with {changes:?} the status must be {state}, for mac-2, saying Hyprland 0.57: {post}"
        );
    }
}

#[test]
fn record_refuses_what_isnt_a_live_summary() {
    let gh = Gh::new();
    let file = gh.dir.path().join("summary");
    fs::write(&file, "commit=$(touch /tmp/hc-pwned)\nresult=pass\n").unwrap();
    let out = record(&gh, &file, Some("mac-1"));
    assert!(!out.status.success(), "{}", said(&out));
    assert!(
        !gh.calls().iter().any(|c| c.contains("POST")),
        "{:?}",
        gh.calls()
    );
}

#[test]
fn record_refuses_a_run_without_a_machine_label() {
    let gh = Gh::new();
    let file = summary(gh.dir.path(), &[]);
    for machine in [None, Some("")] {
        let out = record(&gh, &file, machine);
        assert!(
            !out.status.success(),
            "HC_LIVE_MACHINE={machine:?} must be refused: {}",
            said(&out)
        );
        assert!(
            said(&out).contains("HC_LIVE_MACHINE"),
            "the refusal must say what to set: {}",
            said(&out)
        );
    }
    assert!(
        !gh.calls().iter().any(|c| c.contains("POST")),
        "{:?}",
        gh.calls()
    );
}

/// A throwaway copy of this repo's release script and what it uses, as
/// `main` in a repo of its own whose origin is a throwaway bare repo.
struct Release {
    dir: tempfile::TempDir,
    head: String,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

impl Release {
    fn new() -> Release {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin.git");
        let work = dir.path().join("work");
        fs::create_dir_all(&work).unwrap();
        git(dir.path(), &["init", "-q", "--bare", "origin.git"]);
        git(&work, &["init", "-q", "-b", "main"]);
        for d in ["scripts", "tests/live", ".claude-plugin"] {
            copy_dir(&source().join(d), &work.join(d));
        }
        git(&work, &["add", "-A"]);
        git(
            &work,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "base",
            ],
        );
        git(
            &work,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git(&work, &["push", "-q", "-u", "origin", "main"]);
        let head = git(&work, &["rev-parse", "HEAD"]);
        Release { dir, head }
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    /// Runs `scripts/release.sh patch`, answering `answer` to any question.
    fn run(&self, gh: &Gh, answer: &str) -> Output {
        let mut child = gh
            .command("bash")
            .arg("scripts/release.sh")
            .arg("patch")
            .current_dir(self.work())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(answer.as_bytes());
        child.wait_with_output().unwrap()
    }

    /// What origin has: its main and its tags.
    fn origin(&self) -> String {
        git(&self.dir.path().join("origin.git"), &["show-ref"])
    }
}

#[test]
fn the_release_script_refuses_a_commit_without_a_passing_live_run() {
    let b = passing("mac-2");
    for statuses in [vec![], vec![(b.0.as_str(), b.1)]] {
        let release = Release::new();
        let gh = Gh::new();
        gh.statuses(&release.head, &statuses);
        let before = release.origin();
        // "n", so a script that asks first stops there instead of pushing.
        let out = release.run(&gh, "n\n");
        let text = said(&out);
        assert!(
            !out.status.success(),
            "with statuses {statuses:?} the release must be refused: {text}"
        );
        assert!(
            text.to_lowercase().contains("live"),
            "the refusal must say it is for want of a live run: {text}"
        );
        assert!(
            !text.contains("Continue?"),
            "the release must be refused before it asks to go on: {text}"
        );
        assert_eq!(
            release.origin(),
            before,
            "a refused release pushed something"
        );
        assert!(
            gh.calls()
                .iter()
                .any(|c| c.contains(&format!("commits/{}/status", release.head))),
            "the release must ask about the commit it releases, {}: {:?}",
            release.head,
            gh.calls()
        );
        assert!(
            !gh.calls()
                .iter()
                .any(|c| c.starts_with("release") || c.starts_with("run")),
            "{:?}",
            gh.calls()
        );
    }
}

#[test]
fn the_release_script_goes_on_with_a_passing_live_run() {
    let release = Release::new();
    let gh = Gh::new();
    let a = passing("mac-1");
    gh.statuses(&release.head, &[(&a.0, a.1)]);
    let before = release.origin();
    let out = release.run(&gh, "n\n");
    let text = said(&out);
    assert!(
        text.contains("Continue?") && text.contains("aborted"),
        "with a passing live run the release must go on to ask: {text}"
    );
    assert_eq!(release.origin(), before);
}

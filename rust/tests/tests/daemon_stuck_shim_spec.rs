//! #72: SIGTERM stops the daemon promptly even while it is stuck writing to
//! a shim that stopped reading.
//!
//! The agent behind one shim keeps sending requests but never reads its
//! answers: the shim's stdout fills, the shim stops reading the daemon's
//! socket, and the daemon's writes to that session block once the socket's
//! buffer is full. Another agent works normally. On SIGTERM the daemon must
//! end every session at once, the stuck one included, without waiting for
//! it to take its answers: it exits 0 within [`EXIT_BOUND`], having removed
//! its socket and torn down every session's screen.
#![forbid(unsafe_code)]

#[path = "../support/mod.rs"]
mod support;

use std::io::{BufWriter, Write};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use support::{Daemon, Env, TIMEOUT};

/// How soon after SIGTERM the daemon must have exited.
const EXIT_BOUND: Duration = Duration::from_secs(1);

/// How many requests the stuck agent tries to send: far more answers than
/// the pipes and the socket hold, so the daemon is sure to block on it.
const REQUESTS: usize = 200_000;

/// The writer is taken to be blocked once it has sent nothing for this long.
const STALLED: Duration = Duration::from_secs(1);

/// A shim whose agent sends requests and never reads a byte of what comes
/// back. Its stdout is a pipe nobody reads; its stdin is written by a thread
/// that counts the requests it got through.
struct StuckShim {
    child: Child,
    sent: Arc<AtomicUsize>,
}

impl StuckShim {
    fn start(env: &Env) -> Self {
        let mut child = env
            .command(&support::shim_bin())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let sent = Arc::new(AtomicUsize::new(0));
        let counting = sent.clone();
        thread::spawn(move || {
            let mut stdin = BufWriter::with_capacity(256, stdin);
            let hello = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "deaf-agent", "version": "0"}
            }});
            let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
            if writeln!(stdin, "{hello}\n{ready}").is_err() {
                return;
            }
            for id in 1..=REQUESTS {
                let request =
                    json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": {}});
                // Blocks once nothing reads; fails once the shim is gone.
                if writeln!(stdin, "{request}")
                    .and_then(|()| stdin.flush())
                    .is_err()
                {
                    return;
                }
                counting.store(id, Ordering::SeqCst);
            }
        });
        StuckShim { child, sent }
    }

    /// Waits until the agent's writes have stopped getting through: every
    /// buffer between it and the daemon is full, and the daemon is blocked
    /// writing answers to it. Returns how many requests got through.
    fn wait_until_stuck(&self, daemon: &mut Daemon) -> usize {
        let end = Instant::now() + 3 * TIMEOUT;
        let mut last = (self.sent.load(Ordering::SeqCst), Instant::now());
        loop {
            thread::sleep(Duration::from_millis(50));
            assert!(
                daemon.is_running(),
                "the daemon died while the agent wasn't reading:\n{}",
                daemon.log()
            );
            let sent = self.sent.load(Ordering::SeqCst);
            assert!(
                sent < REQUESTS,
                "all {REQUESTS} requests got through with nobody reading the answers: the daemon \
                 never blocked writing to the shim, so this test can't check what it is for"
            );
            if sent != last.0 {
                last = (sent, Instant::now());
            } else if sent > 0 && last.1.elapsed() >= STALLED {
                return sent;
            }
            assert!(
                Instant::now() < end,
                "the agent's requests never stopped getting through ({sent} sent):\n{}",
                daemon.log()
            );
        }
    }
}

impl Drop for StuckShim {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Sends SIGTERM to the daemon and returns how it exited and how long after.
fn sigterm(daemon: &mut Daemon, pid: u32) -> (Option<std::process::ExitStatus>, Duration) {
    let sent = Instant::now();
    let ok = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok, "kill -TERM {pid} failed");
    let status = daemon.wait_exit(TIMEOUT + TIMEOUT);
    (status, sent.elapsed())
}

#[test]
fn sigterm_stops_the_daemon_within_a_second_while_a_shim_has_stopped_reading() {
    let env = Env::new();
    let mut daemon = Daemon::start(&env);

    // Session 1 works normally; session 2's agent never reads.
    let mut working = support::agent(&env);
    let working_screen = daemon.screen_pid(1);
    let stuck = StuckShim::start(&env);
    let stuck_screen = daemon.screen_pid(2);
    let got_through = stuck.wait_until_stuck(&mut daemon);

    let pid = daemon.pid();
    let (status, took) = sigterm(&mut daemon, pid);
    let log = daemon.log();
    let Some(status) = status else {
        panic!(
            "the daemon hadn't exited {:?} after SIGTERM, with a shim that stopped reading \
             ({got_through} requests got through):\n{log}",
            TIMEOUT + TIMEOUT
        );
    };
    assert!(
        took <= EXIT_BOUND,
        "the daemon took {took:?} to exit after SIGTERM, with a shim that stopped reading \
         ({got_through} requests got through); it must exit within {EXIT_BOUND:?}:\n{log}"
    );
    assert!(
        status.success(),
        "the daemon exited with {status}, not 0:\n{log}"
    );
    assert!(
        !env.socket().exists(),
        "the daemon left its socket behind:\n{log}"
    );

    // Every session was torn down, its screen with it, the stuck one's too.
    for (n, screen) in [(1, working_screen), (2, stuck_screen)] {
        let end = Instant::now() + Duration::from_millis(200);
        while support::alive(screen) && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !support::alive(screen),
            "session {n}'s screen (pid {screen}) outlived the daemon:\n{log}"
        );
    }
    assert!(
        log.contains("session 1 ended"),
        "the working session wasn't ended:\n{log}"
    );
    // The working agent's shim sees the daemon go, and exits.
    working.wait_exit();
}

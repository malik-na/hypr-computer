//! Black-box tests for bounded event-driven `wait_for`:
//! - Tool registration (before `batch`), `readOnlyHint: true`, and schema validation
//! - Argument validation (requires at least one condition, valid `timeout_ms` range)
//! - `screen_change` detection and timeout behavior
//! - Optional `screenshot: true` attachment on both match and timeout
//! - Works under `--read-only` mode
//! - Immediate cancellation on `hypr-computer stop` (well under timeout) and recovery after `resume`
//! - Real browser (Chromium) `text`, `text_gone`, `control`, `control_gone`, `url_contains`,
//!   combined conditions, and password-field value redaction
#![forbid(unsafe_code)]

#[path = "../spec31/mod.rs"]
mod spec31;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use spec31::{BLUE, GREEN, HEIGHT, Image, WIDTH, World};

/// Counts image content blocks in a raw JSON-RPC `tools/call` response.
fn image_count(raw: &Value) -> usize {
    raw["result"]["content"]
        .as_array()
        .map(|items| items.iter().filter(|b| b["type"] == "image").count())
        .unwrap_or(0)
}

/// Whether a Chromium-family browser is available on `PATH` or `HYPR_COMPUTER_BROWSER`.
fn has_browser() -> bool {
    if let Some(path) = std::env::var_os("HYPR_COMPUTER_BROWSER") {
        return Path::new(&path).is_file();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names = [
        "chromium",
        "chromium-browser",
        "google-chrome-stable",
        "google-chrome",
    ];
    names.iter().any(|name| {
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .any(|p| {
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
    })
}

/// Minimal local HTTP server serving one HTML body for any path.
struct HtmlServer {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl HtmlServer {
    fn start(html: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut line = String::new();
                        while reader.read_line(&mut line).unwrap_or(0) > 0 {
                            if line == "\r\n" || line == "\n" {
                                break;
                            }
                            line.clear();
                        }
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                             Content-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://{addr}/"),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for HtmlServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn wait_for_is_listed_before_batch_as_read_only_with_expected_schema() {
    let mut world = World::new();
    let mut agent = world.agent("alpha");
    let tools = agent.shim.tools();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let wait_pos = names
        .iter()
        .position(|&n| n == "wait_for")
        .unwrap_or_else(|| panic!("wait_for missing from tools/list: {names:?}"));
    let batch_pos = names
        .iter()
        .position(|&n| n == "batch")
        .unwrap_or_else(|| panic!("batch missing from tools/list: {names:?}"));
    assert!(
        wait_pos < batch_pos,
        "wait_for must be listed before batch: {names:?}"
    );

    let tool = &tools[wait_pos];
    assert_eq!(
        tool["annotations"]["readOnlyHint"],
        json!(true),
        "wait_for must declare readOnlyHint: true: {tool}"
    );
    let desc = tool["description"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    assert!(
        desc.contains("screenshot"),
        "wait_for description must mention screenshot: {desc}"
    );

    let props = &tool["inputSchema"]["properties"];
    for field in [
        "text",
        "text_gone",
        "control",
        "control_gone",
        "url_contains",
    ] {
        assert_eq!(
            props[field]["type"], "string",
            "{field} must be a string property: {props}"
        );
    }
    assert_eq!(props["screen_change"]["type"], "boolean", "{props}");
    assert_eq!(props["timeout_ms"]["type"], "integer", "{props}");
    assert_eq!(props["timeout_ms"]["minimum"], json!(500), "{props}");
    assert_eq!(props["timeout_ms"]["maximum"], json!(30000), "{props}");
    assert_eq!(props["timeout_ms"]["default"], json!(5000), "{props}");
    assert_eq!(props["screenshot"]["type"], "boolean", "{props}");
    assert_eq!(props["screenshot"]["default"], json!(false), "{props}");
}

#[test]
fn wait_for_rejects_missing_conditions_and_invalid_arguments() {
    let mut world = World::new();
    let mut agent = world.agent("alpha");

    for bad in [
        json!({}),
        json!({"timeout_ms": 1000}),
        json!({"screen_change": false}),
        json!({"text": ""}),
        json!({"text": "   "}),
        json!({"text": 42}),
        json!({"text_gone": ""}),
        json!({"control": ""}),
        json!({"control_gone": ""}),
        json!({"url_contains": ""}),
        json!({"screen_change": "yes"}),
        json!({"text": "Done", "timeout_ms": 499}),
        json!({"text": "Done", "timeout_ms": 30001}),
        json!({"text": "Done", "screenshot": "true"}),
    ] {
        let reply = agent.shim.call("wait_for", bad.clone());
        assert_eq!(
            reply.raw["error"]["code"],
            json!(-32602),
            "expected invalid-arguments error for {bad}: {}",
            reply.raw
        );
    }
}

#[test]
fn wait_for_screen_change_detects_new_frame_and_times_out_when_idle() {
    let mut world = World::new();
    let mut agent = world.agent("alpha");
    let _notes = agent.launch(&world.env, "notes", (GREEN, BLUE));

    // Idle screen: screen_change must time out cleanly (not isError).
    let start = Instant::now();
    let timed_out = agent.shim.ok(
        "wait_for",
        json!({"screen_change": true, "timeout_ms": 600}),
    );
    let elapsed = start.elapsed();
    assert!(
        timed_out.text().contains("Timed out") && timed_out.text().contains("screen_change"),
        "expected timeout summary: {}",
        timed_out.raw
    );
    assert!(
        elapsed >= Duration::from_millis(450),
        "screen_change timed out too early ({elapsed:?}): {}",
        timed_out.raw
    );

    // Spawn a second test app directly on the agent's screen socket after 250ms
    // so a new Wayland commit arrives while wait_for is actively waiting.
    let socket = world.env.screen_socket(agent.session);
    let app_bin = world.env.app_program("flash");
    let log_path = world.env.path("flash.log");
    let mut helper = world.env.command(Path::new("/bin/sh"));
    helper
        .args([
            "-c",
            "sleep 0.25; exec \"$1\" --top ff8000 --bottom 800080 --log \"$2\"",
            "sh",
        ])
        .arg(&app_bin)
        .arg(&log_path)
        .env("WAYLAND_DISPLAY", &socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = helper.spawn().unwrap();

    let wait_start = Instant::now();
    let matched = agent.shim.ok(
        "wait_for",
        json!({"screen_change": true, "timeout_ms": 5000}),
    );
    let wait_elapsed = wait_start.elapsed();
    let _ = child.kill();
    let _ = child.wait();

    assert!(
        matched.text().contains("Matched") && matched.text().contains("screen_change"),
        "expected screen_change match: {}",
        matched.raw
    );
    assert!(
        wait_elapsed < Duration::from_millis(3500),
        "screen_change took too long ({wait_elapsed:?}): {}",
        matched.raw
    );
}

#[test]
fn wait_for_screenshot_option_attaches_image_on_match_and_timeout_and_works_read_only() {
    let mut world = World::new();
    let mut agent = world.agent("alpha");
    let _notes = agent.launch(&world.env, "notes", (GREEN, BLUE));

    world.user_runs(&["allow", "--read-only"]);

    // Default screenshot: false -> no image block.
    let no_shot = agent.shim.ok(
        "wait_for",
        json!({"text_gone": "__absent__", "timeout_ms": 500}),
    );
    assert!(
        no_shot.text().contains("Matched"),
        "expected immediate match: {}",
        no_shot.raw
    );
    assert_eq!(image_count(&no_shot.raw), 0, "{}", no_shot.raw);

    // screenshot: true on match -> attaches 1280x800 PNG.
    let match_shot = agent.shim.ok(
        "wait_for",
        json!({"text_gone": "__absent__", "timeout_ms": 500, "screenshot": true}),
    );
    assert!(match_shot.text().contains("Matched"), "{}", match_shot.raw);
    assert_eq!(image_count(&match_shot.raw), 1, "{}", match_shot.raw);
    let img = Image::from_result(&match_shot.raw["result"]);
    assert_eq!((img.width, img.height), (WIDTH, HEIGHT));

    // screenshot: true on timeout -> still attaches 1280x800 PNG.
    let timeout_shot = agent.shim.ok(
        "wait_for",
        json!({"screen_change": true, "timeout_ms": 500, "screenshot": true}),
    );
    assert!(
        timeout_shot.text().contains("Timed out"),
        "{}",
        timeout_shot.raw
    );
    assert_eq!(image_count(&timeout_shot.raw), 1, "{}", timeout_shot.raw);
    let img2 = Image::from_result(&timeout_shot.raw["result"]);
    assert_eq!((img2.width, img2.height), (WIDTH, HEIGHT));

    world.user_runs(&["allow", "--off"]);
}

#[test]
fn wait_for_cancels_immediately_on_hypr_computer_stop() {
    let mut world = World::new();
    let mut agent = world.agent("alpha");
    let _notes = agent.launch(&world.env, "notes", (GREEN, BLUE));

    let id = agent.shim.begin(
        "wait_for",
        json!({"screen_change": true, "timeout_ms": 15000}),
    );
    thread::sleep(Duration::from_millis(150));

    let stop_started = Instant::now();
    world.user_runs(&["stop"]);
    let reply = agent.shim.finish(id, Duration::from_secs(5));
    let elapsed = stop_started.elapsed();

    assert!(
        reply.raw.get("error").is_none()
            && reply.raw["result"]["isError"] == json!(true)
            && reply.text().contains("Stopped by the user"),
        "expected stopped tool error, got: {}",
        reply.raw
    );
    assert!(
        elapsed < Duration::from_millis(1500),
        "wait_for took {elapsed:?} to abort after `hypr-computer stop` (expected immediate)"
    );

    world.user_runs(&["resume"]);
    let resumed = agent.shim.ok(
        "wait_for",
        json!({"text_gone": "__absent__", "timeout_ms": 500}),
    );
    assert!(resumed.text().contains("Matched"), "{}", resumed.raw);
}

#[test]
fn wait_for_browser_conditions_and_password_redaction() {
    if !has_browser() {
        return;
    }

    const HTML: &str = r#"<!doctype html>
<html><head><title>Wait For Test</title></head>
<body style="font-family:sans-serif;padding:24px;background:#fff;color:#111">
  <h1>Async Panel</h1>
  <p id="status">Loading data...</p>
  <label for="pw">Secret Code</label>
  <input id="pw" aria-label="Secret Code" type="password" value="s3cr3t-pw-999" />
  <div id="actions">
    <button id="busy">Busy</button>
    <button id="go">Start Async</button>
  </div>
  <script>
    document.getElementById('go').addEventListener('click', () => {
      setTimeout(() => {
        document.getElementById('status').textContent = 'Async Ready!';
        const busy = document.getElementById('busy');
        if (busy) busy.remove();
        const next = document.createElement('button');
        next.id = 'continue';
        next.textContent = 'Continue';
        document.getElementById('actions').appendChild(next);
        history.pushState({}, '', '/async-done');
      }, 350);
    });
  </script>
</body></html>"#;

    let server = HtmlServer::start(HTML);
    let mut world = World::new();
    let mut agent = world.agent("alpha");

    agent
        .shim
        .ok("open_url", json!({"url": server.url, "screenshot": false}));

    // Security: password input values must NEVER be matched by `text` or `control`.
    let pw_text = agent.shim.ok(
        "wait_for",
        json!({"text": "s3cr3t-pw-999", "timeout_ms": 600}),
    );
    assert!(
        pw_text.text().contains("Timed out"),
        "wait_for(text) must never match password field values: {}",
        pw_text.raw
    );
    let pw_ctrl = agent.shim.ok(
        "wait_for",
        json!({"control": "s3cr3t-pw-999", "timeout_ms": 600}),
    );
    assert!(
        pw_ctrl.text().contains("Timed out"),
        "wait_for(control) must never match password field values: {}",
        pw_ctrl.raw
    );

    // Trigger async SPA transition (fires 350ms after click).
    agent
        .shim
        .ok("press_control", json!({"name": "Start Async"}));

    // Wait for all five browser conditions simultaneously + screenshot.
    let started = Instant::now();
    let combined = agent.shim.ok(
        "wait_for",
        json!({
            "text": "Async Ready!",
            "text_gone": "Loading data...",
            "control": "Continue",
            "control_gone": "Busy",
            "url_contains": "/async-done",
            "timeout_ms": 5000,
            "screenshot": true
        }),
    );
    let took = started.elapsed();

    let summary = combined.text();
    assert!(
        summary.contains("Matched") && !summary.contains("Timed out"),
        "expected combined wait_for match: {}",
        combined.raw
    );
    assert!(
        summary.contains("/async-done"),
        "expected matched URL detail: {summary}"
    );
    assert!(
        took < Duration::from_millis(4000),
        "combined browser wait took too long ({took:?}): {summary}"
    );
    assert_eq!(image_count(&combined.raw), 1, "{}", combined.raw);
    let shot = Image::from_result(&combined.raw["result"]);
    assert_eq!((shot.width, shot.height), (WIDTH, HEIGHT));

    // Already-satisfied condition returns immediately.
    let instant_start = Instant::now();
    let instant = agent.shim.ok(
        "wait_for",
        json!({"text": "Async Ready!", "timeout_ms": 5000}),
    );
    assert!(
        instant.text().contains("Matched") && instant_start.elapsed() < Duration::from_secs(2),
        "already-satisfied condition should return immediately: {}",
        instant.raw
    );

    // Unmatched url_contains times out cleanly.
    let miss_url = agent.shim.ok(
        "wait_for",
        json!({"url_contains": "/never-exists", "timeout_ms": 600}),
    );
    assert!(
        miss_url.text().contains("Timed out") && miss_url.text().contains("/never-exists"),
        "expected url_contains timeout: {}",
        miss_url.raw
    );
}

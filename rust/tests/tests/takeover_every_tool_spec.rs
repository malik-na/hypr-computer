//! #140 (#39's safety rules): while the user has taken over an agent's
//! screen, every tool the agent has waits, not only click and screenshot
//! (takeover_click_spec has those): each tool in `tools/list`, one added
//! later included, goes unanswered and does nothing until the user hands
//! back. Then it runs, and the agent is told the user took over. Uses #30's
//! helpers (spec30/); the interface is #30's (spec30/mod.rs, "What the agent
//! sees").
#![forbid(unsafe_code)]

#[path = "../spec30/mod.rs"]
mod spec30;
#[path = "../support/mod.rs"]
mod support;
#[path = "../view_support/mod.rs"]
mod view_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use spec30::probe::Event;
use spec30::{TIMEOUT, WAITS, World, inputs};

/// Whether `e` is the user's pointer, which `World::take_over` moves to
/// (640 ± 1, 400) to see the take-over take effect.
fn users_hover(e: &Event) -> bool {
    matches!(e, Event::Motion { x, y } if (x - 640.0).abs() <= 1.0 && (y - 400.0).abs() <= 1.0)
}

/// The tools `tools/list` gives an agent, asked by an agent of its own.
fn tool_names(w: &World) -> Vec<String> {
    let mut other = support::Shim::start(&w.desk.env);
    other.initialize_as("lister");
    let names = other.tool_names();
    other.kill();
    names
}

/// Arguments that make `tool` do something; for a tool added later, none
/// (it must wait all the same: the take-over comes before any argument is
/// looked at).
fn arguments(w: &World, tool: &str) -> Value {
    match tool {
        "screenshot" => json!({}),
        "click" | "move" | "scroll" => json!({"x": 300, "y": 300}),
        "type" => json!({"text": "hello"}),
        "key" => json!({"keys": "a"}),
        "drag" => json!({"x1": 200, "y1": 200, "x2": 400, "y2": 400}),
        "launch_app" => json!({
            "app": support::app::program().display().to_string(),
            "args": ["--log", w.desk.env.path("launched.log").display().to_string()],
        }),
        "open_url" => json!({"url": "http://127.0.0.1:9/"}),
        // #138: its steps are required; with none it can't run after the hand-back.
        "batch" => json!({"steps": [{"action": "move", "x": 300, "y": 300}]}),
        _ => json!({}),
    }
}

#[test]
fn during_a_take_over_every_tool_waits_and_runs_after_give() {
    // The browser open_url starts: one that notes it was started, then
    // waits. It is first on the daemon's PATH, so it is the one found.
    let mut w = World::new();
    let browser = w.desk.env.path("fake-bin").join("chromium");
    let started = w.desk.env.path("browser.started");
    fs::write(
        &browser,
        format!("#!/bin/sh\ntouch '{}'\nexec sleep 600\n", started.display()),
    )
    .unwrap();
    fs::set_permissions(&browser, fs::Permissions::from_mode(0o755)).unwrap();
    let mut agent = w.agent("waiting-agent");
    let mut tools = tool_names(&w);
    assert!(
        tools.iter().any(|t| t == "screenshot") && tools.len() >= 9,
        "tools/list: {tools:?}"
    );
    // open_url last: its fake browser never opens a window, so the call
    // isn't over by the end of the test.
    tools.sort_by_key(|t| (t == "open_url", t == "launch_app"));
    let launched = w.desk.env.path("launched.log");

    for tool in &tools {
        let args = arguments(&w, tool);
        if launched.exists() {
            // The app launch_app started covers the probe, so the user's
            // pointer can't be seen reaching it: give the click a moment.
            w.user_clicks(agent.session, 640.0, 400.0);
            thread::sleep(Duration::from_secs(1));
        } else {
            w.take_over(&agent, 640.0, 400.0);
        }
        // The user's own pointer, moved to take over, may still be arriving.
        thread::sleep(Duration::from_millis(300));
        let mark = agent.probe().mark();
        let id = agent.begin(tool, args.clone());
        agent.assert_waits(id, WAITS, &format!("{tool} {args}"));
        let got: Vec<Event> = inputs(&agent.probe().since(mark))
            .into_iter()
            .filter(|e| !users_hover(e))
            .collect();
        assert!(
            got.is_empty(),
            "{tool} {args} gave the screen input while the user had it: {got:?}"
        );
        assert!(
            (tool == "open_url" || !launched.exists()) && !started.exists(),
            "{tool} {args} started a program while the user had the screen"
        );

        w.user_gives();
        if tool == "open_url" {
            assert!(
                spec30::wait_until(TIMEOUT, || started.exists()),
                "open_url, which waited, never ran after the hand-back"
            );
            continue;
        }
        let reply = agent.finish(id, Duration::from_secs(30));
        assert!(
            reply.says_taken_over(),
            "{tool} {args}, which waited, must run after the hand-back and say the user \
             took over: {}",
            reply.raw
        );
        // Let the call's input reach the app before the next take-over.
        thread::sleep(Duration::from_millis(200));
    }
}

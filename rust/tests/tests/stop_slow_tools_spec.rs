//! #140 (#39's safety rules): a stop ends every kind of call in progress,
//! not only a drag or long text (stop_all_spec has those). A scroll or a
//! key combination still waiting for a slow app to read it, a `launch_app`
//! waiting for its window, and an `open_url` waiting for the browser each
//! end with "Stopped by the user", at once, with no key or button left held
//! and nothing reaching the screen after. Once resumed the agent goes on.
//! Uses #28's helpers (spec28/) for agents with a probe, and #31's
//! (spec31/) for a daemon with a stand-in browser.
//!
//! The interface these tests assume is #28's (spec28/mod.rs): "A call in
//! progress when the stop comes ends the same way [as a refused one], its
//! button or key released", and `hypr-computer stop` exits once every input
//! in progress has ended.
#![forbid(unsafe_code)]

#[path = "../spec28/mod.rs"]
mod spec28;
#[path = "../spec31/mod.rs"]
mod spec31;

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use spec28::probe::{Event, Probe, all_keys_released};
use spec28::{Agent, World, assert_stopped, is_input};

/// How late the slow app answers the screen's pings, reading nothing
/// meanwhile. After an input the screen waits until the app has read it
/// (up to 3 s, then it gives up on the app): this keeps a call in progress
/// for most of that, long enough for the user to stop it.
const VERY_SLOW: Duration = Duration::from_millis(2500);

/// How soon a call in progress must end once the user runs `hypr-computer
/// stop`: at once, not when the call would have ended anyway (for the slow
/// app, up to 3 s after its input; for a window, 10 s).
const AT_ONCE: Duration = Duration::from_millis(1500);

/// An agent called `name` with a very slow app on its screen.
fn very_slow_agent(world: &mut World, name: &str) -> Agent {
    let (mut shim, session) = world.connect(name);
    shim.screenshot();
    let probe = Probe::start_slow(&world.env.screen_socket(session), VERY_SLOW);
    Agent {
        probe,
        shim,
        session,
        name: name.to_owned(),
    }
}

/// Whether an event is a call's input.
type IsInput = fn(&Event) -> bool;

/// Whether a call has started its program.
type Begun<'a> = Box<dyn Fn() -> bool + 'a>;

/// The calls that give a slow app input it reads in one go, and whether
/// the input is the call's: a scroll's wheel turns, a combination's keys.
fn input_calls() -> Vec<(&'static str, Value, IsInput)> {
    vec![
        (
            "scroll",
            json!({"x": 640, "y": 400, "amount": 50}),
            is_wheel,
        ),
        ("key", json!({"keys": "ctrl+shift+alt+k"}), is_key_press),
    ]
}

fn is_wheel(e: &Event) -> bool {
    matches!(e, Event::Axis { .. } | Event::Wheel { .. })
}

fn is_key_press(e: &Event) -> bool {
    matches!(e, Event::Key { pressed: true, .. })
}

#[test]
fn a_scroll_or_key_combination_in_progress_ends_stopped_with_nothing_held() {
    let mut world = World::new();
    let mut a = very_slow_agent(&mut world, "claude-code");
    a.probe.wait_keyboard_focus();

    for (tool, args, is_its_input) in input_calls() {
        let what = format!("the {tool} {args} in progress when the user stopped");
        let mark = a.probe.mark();
        let call = a.shim.begin(tool, args.clone());
        let reached = a.probe.wait_for(mark, |e| e.iter().any(is_its_input));
        assert!(
            reached,
            "{tool} {args} never reached the app: {:?}",
            a.probe.since(mark)
        );

        let stopped = Instant::now();
        world.user_runs(&["stop"]);

        let reply = a.shim.finish(call, VERY_SLOW * 4);
        assert_stopped(&reply, &what);
        assert!(
            stopped.elapsed() < AT_ONCE,
            "{what} ended {:?} after the user ran `hypr-computer stop`: a stop ends a call at once",
            stopped.elapsed()
        );
        // Let the slow app read whatever was sent before checking.
        thread::sleep(VERY_SLOW + Duration::from_secs(1));
        let events = a.probe.since(mark);
        assert!(
            all_keys_released(&events),
            "{what} left a key down: {events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, Event::Button { pressed: true, .. })),
            "{what} pressed a button: {events:?}"
        );
        let later = a.probe.mark();
        thread::sleep(Duration::from_secs(1));
        let more: Vec<Event> = a.probe.since(later).into_iter().filter(is_input).collect();
        assert!(more.is_empty(), "{what} went on after the stop: {more:?}");

        world.user_runs(&["resume"]);
        a.shim.ok("screenshot", json!({}));
    }
}

/// `launch_app` waits for the app's window (up to 10 s), and `open_url`
/// for the browser. A stop meanwhile ends either at once.
#[test]
fn a_launch_or_open_url_waiting_for_a_window_ends_stopped_at_once() {
    let mut fake = None;
    let mut world = spec31::World::with_browser(|env| {
        let browser = env.fake_browser();
        let path = browser.path.clone();
        fake = Some(browser);
        path
    });
    let fake = fake.unwrap();
    let env = &world.env;
    // An app that starts and never opens a window.
    let started = env.path("windowless.started");
    let windowless = env.script(
        "windowless",
        &format!(
            "touch {}\nexec sleep 600",
            spec31::quote(&started.to_string_lossy())
        ),
    );
    let calls: Vec<(&str, Value, Begun)> = vec![
        (
            "launch_app",
            json!({"app": windowless.display().to_string()}),
            Box::new(|| started.exists()),
        ),
        (
            "open_url",
            json!({"url": "http://127.0.0.1:9/page"}),
            Box::new(|| !fake.launches().is_empty()),
        ),
    ];
    let mut agent = world.agent("claude-code");

    for (tool, args, begun) in &calls {
        let what = format!("the {tool} {args} in progress when the user stopped");
        let call = agent.shim.begin(tool, args.clone());
        assert!(
            spec31::wait_until(spec31::TIMEOUT, begun),
            "{tool} {args} never started its program"
        );
        // Still waiting for a window that never comes.
        thread::sleep(Duration::from_millis(500));

        let stopped = Instant::now();
        world.user_runs(&["stop"]);

        let reply = agent.shim.finish(call, spec31::CALL_TIMEOUT);
        let reply = spec28::Reply { raw: reply.raw };
        assert_stopped(&reply, &what);
        assert!(
            stopped.elapsed() < AT_ONCE,
            "{what} ended {:?} after the user ran `hypr-computer stop`: a stop ends a call at once",
            stopped.elapsed()
        );

        world.user_runs(&["resume"]);
        let shot = agent.shim.call("screenshot", json!({}));
        assert!(
            !shot.is_error(),
            "after resume the agent must be served: {}",
            shot.raw
        );
    }
}

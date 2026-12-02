//! nav-load-wait: when the agent's browser is the app in front and an input
//! action (click, key, type, scroll, drag; alone, as a `batch` step, or as a
//! replayed `run_workflow` step) makes its front tab start loading a new
//! document, the action returns only once that navigation's `load` has
//! fired, or once `open_url`'s time limit has passed, whichever is first;
//! then the usual settle. So the screenshot an action returns, and `batch`'s
//! closing one, show the new page. Input that starts no navigation returns
//! about as fast as before, and a load that never finishes still lets the
//! action return, not as an error. Written from the spec alone.
//!
//! The pages come from the test's own server (spec26's `web`); the second
//! page's server waits `SLOW` before it answers, longer than the screen's
//! settle waits for, and paints the whole page a colour of its own.
//!
//! The tests that need a browser pass with a SKIPPED note where no
//! Chromium-family browser is installed (or `HC_BROWSER=none`); on CI
//! (`CI=true`) they fail instead, as open_url_spec's do.
#![forbid(unsafe_code)]

#[path = "../spec26/mod.rs"]
mod spec26;

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use spec26::web::Page;
use spec26::{Agent, BLUE, CYAN, GREEN, HEIGHT, Image, MAGENTA, ORANGE, WIDTH, YELLOW, css};

/// How long the second page's server takes to answer: well past every
/// wait for a still screen there is (the screen's own after input, about a
/// second; `run_workflow`'s after each step, up to 3 s, which the browser's
/// loading animation keeps busy), so only a wait for the load shows it.
const SLOW: Duration = Duration::from_secs(6);
/// The most that input starting no navigation may take, screenshot left
/// out: before this ticket it takes a few hundred ms at most, and the spec
/// allows no fixed extra wait.
const QUICK: Duration = Duration::from_millis(900);

/// The centre of the agent's screen.
const MID: (u32, u32) = (WIDTH / 2, HEIGHT / 2);

/// The page the navigation lands on: all blue, served `SLOW` late.
fn slow_page() -> Page {
    Page::solid("Arrived", BLUE, "").delayed(SLOW)
}

/// A page that is one big link to `href`, all orange.
fn link_page(href: &str) -> Page {
    Page::html(format!(
        "<!doctype html><html><head><title>Start</title></head>\
         <body style=\"margin:0\">\
         <a href=\"{href}\" style=\"display:block;width:100vw;height:100vh;\
         background:{orange}\"></a></body></html>",
        orange = css(ORANGE),
    ))
}

/// A page that is one big search box in a GET form to `/found`, all
/// orange; the box is named `q`.
fn form_page(value: &str) -> Page {
    Page::html(format!(
        "<!doctype html><html><head><title>Search</title></head>\
         <body style=\"margin:0\"><form action=\"/found\" method=\"get\">\
         <input name=\"q\" value=\"{value}\" autocomplete=\"off\" \
         style=\"display:block;box-sizing:border-box;width:100vw;height:100vh;\
         border:0;outline:none;background:{orange};color:{orange};font-size:40px\">\
         </form></body></html>",
        orange = css(ORANGE),
    ))
}

/// The image in a reply, which must have one.
fn image(reply: &spec26::Reply) -> Image {
    Image::from_result(&reply.raw["result"])
}

/// Calls `tool` with `args`, which must work; returns it and how long it
/// took.
fn timed(a: &mut Agent, tool: &str, args: Value) -> (spec26::Reply, Duration) {
    let started = Instant::now();
    let reply = a.shim.ok(tool, args);
    (reply, started.elapsed())
}

/// Opens `path` and checks that its orange is on the screen.
fn open_orange(a: &mut Agent, path: &str) {
    a.shim.open(&a.web.url(path));
    let (shown, shot) = a
        .shim
        .screenshot_until(spec26::TIMEOUT, |s| s.shows(ORANGE));
    assert!(shown, "the start page {path} isn't on the screen: {shot:?}");
}

/// Fails unless `shot`, what `what` returned, shows the page navigated to.
#[track_caller]
fn assert_arrived(a: &Agent, what: &str, shot: &Image, took: Duration) {
    assert!(
        shot.shows(BLUE),
        "{what} returned (after {took:?}) before the page it navigated to had loaded: \
         its screenshot shows {shot:?}, not the new page (blue); orange is the old \
         page. The browser asked for {:?}",
        a.web.paths()
    );
}

#[test]
fn a_click_on_a_link_returns_with_the_new_page_on_screen() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page("/start", link_page("/arrived"));
    a.web.page("/arrived", slow_page());
    open_orange(&mut a, "/start");

    let (reply, took) = timed(
        &mut a,
        "click",
        json!({"x": MID.0, "y": MID.1, "screenshot": true}),
    );
    assert_arrived(&a, "click", &image(&reply), took);
}

#[test]
fn a_click_without_a_screenshot_still_waits_for_the_load() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page("/start", link_page("/arrived"));
    a.web.page("/arrived", slow_page());
    open_orange(&mut a, "/start");

    let (_, took) = timed(&mut a, "click", json!({"x": MID.0, "y": MID.1}));
    let returned = Instant::now();
    let asked = a.web.wait_for("/arrived");
    assert!(
        asked.answered <= returned,
        "click returned after {took:?}, before the server had even answered for the \
         page it navigated to"
    );
    // The very next look shows it.
    let shot = a.shim.screenshot();
    assert_arrived(&a, "click (then screenshot)", &shot, took);
}

#[test]
fn return_in_a_form_returns_with_the_result_page_on_screen() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page("/search", form_page("everest"));
    a.web.page("/found?q=everest", slow_page());
    open_orange(&mut a, "/search");
    // Into the box, then Return on its own, as an agent in a find bar does.
    a.shim.ok("click", json!({"x": MID.0, "y": MID.1}));

    let (reply, took) = timed(&mut a, "key", json!({"keys": "Return", "screenshot": true}));
    assert_arrived(&a, "key Return", &image(&reply), took);
    assert!(
        a.web.paths().iter().any(|p| p == "/found?q=everest"),
        "the form wasn't sent as expected; the browser asked for {:?}",
        a.web.paths()
    );
}

/// The case seen live: click the search box, type, press Return, all in one
/// batch; its closing screenshot must show the result.
#[test]
fn a_batch_that_submits_a_search_ends_with_the_result_page() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page("/search", form_page(""));
    a.web.page("/found?q=everest", slow_page());
    open_orange(&mut a, "/search");

    let (reply, took) = timed(
        &mut a,
        "batch",
        json!({"steps": [
            {"action": "click", "x": MID.0, "y": MID.1},
            {"action": "type", "text": "everest"},
            {"action": "key", "keys": "Return"},
        ]}),
    );
    assert_arrived(&a, "batch [click, type, key Return]", &image(&reply), took);
}

/// A link click in the middle of a batch: the steps after it act on the
/// new page, and the closing screenshot shows it.
#[test]
fn a_batch_step_that_navigates_is_waited_for_before_the_next_step() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page("/start", link_page("/arrived"));
    // The new page turns yellow when a key is pressed on it.
    a.web.page(
        "/arrived",
        Page::solid(
            "Arrived",
            BLUE,
            &format!(
                "addEventListener('keydown', () => {{\
                   document.body.style.background = '{}';\
                 }});",
                css(YELLOW)
            ),
        )
        .delayed(SLOW),
    );
    open_orange(&mut a, "/start");

    let reply = a.shim.ok(
        "batch",
        json!({"steps": [
            {"action": "click", "x": MID.0, "y": MID.1},
            {"action": "key", "keys": "space"},
        ]}),
    );
    let shot = image(&reply);
    assert!(
        shot.shows(YELLOW),
        "the key after the link click should reach the new page (yellow); the batch \
         ended showing {shot:?} (orange: the old page; blue: the new page, but the key \
         went to the old one)"
    );
}

/// A page script that navigates on a wheel turn: scrolling starts the load.
#[test]
fn a_scroll_that_navigates_returns_with_the_new_page_on_screen() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page(
        "/start",
        Page::solid(
            "Start",
            ORANGE,
            "addEventListener('wheel', () => { location.href = '/arrived'; }, {once: true});",
        ),
    );
    a.web.page("/arrived", slow_page());
    open_orange(&mut a, "/start");

    let (reply, took) = timed(
        &mut a,
        "scroll",
        json!({"x": MID.0, "y": MID.1, "screenshot": true}),
    );
    assert_arrived(&a, "scroll", &image(&reply), took);
}

/// A replayed click that navigates waits for the load too: `run_workflow`'s
/// closing screenshot shows the new page.
#[test]
fn a_replayed_click_that_navigates_ends_the_run_on_the_new_page() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page("/start", link_page("/arrived"));
    a.web.page("/arrived", slow_page());
    let start = a.web.url("/start");

    // Done once by hand, and saved.
    open_orange(&mut a, "/start");
    a.shim.ok("click", json!({"x": MID.0, "y": MID.1}));
    let (shown, shot) = a.shim.screenshot_until(spec26::TIMEOUT, |s| s.shows(BLUE));
    assert!(
        shown,
        "the hand-made click never got to the new page: {shot:?}"
    );
    let saved = a.shim.call(
        "save_workflow",
        json!({"name": "go", "description": "Follow the link", "fixed": [start]}),
    );
    assert!(!saved.is_error(), "save_workflow failed: {}", saved.raw);

    // Off somewhere else, then the replay.
    a.web
        .page("/elsewhere", Page::solid("Elsewhere", MAGENTA, ""));
    a.shim.open(&a.web.url("/elsewhere"));
    let (reply, took) = timed(&mut a, "run_workflow", json!({"name": "go"}));
    assert_arrived(&a, "run_workflow", &image(&reply), took);
    assert_eq!(
        a.web.requests_for("/start").len(),
        2,
        "the replay should open the start page again; the browser asked for {:?}",
        a.web.paths()
    );
    assert_eq!(
        a.web.requests_for("/arrived").len(),
        2,
        "the replay's click should ask for the new page again; the browser asked for {:?}",
        a.web.paths()
    );
}

/// A load that never finishes: the page draws at once, but its image never
/// comes. The click still returns, not as an error, within about the time
/// `open_url` gives such a page.
#[test]
fn a_load_that_never_finishes_still_lets_the_action_return() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    let hanging = |title: &str| {
        Page::html(format!(
            "<!doctype html><html><head><title>{title}</title></head>\
             <body style=\"margin:0;height:100vh;background:{green}\">\
             <img src=\"/never.png\" width=\"1\" height=\"1\"></body></html>",
            green = css(GREEN),
        ))
    };
    a.web.page("/hang", hanging("Hang"));
    a.web.page("/hang2", hanging("Hang again"));
    a.web.page(
        "/never.png",
        Page::html("").delayed(Duration::from_secs(120)),
    );
    a.web.page("/start", link_page("/hang2"));

    // How long open_url gives such a page: its limit.
    let started = Instant::now();
    let opened = a.shim.call(
        "open_url",
        json!({"url": a.web.url("/hang"), "screenshot": false}),
    );
    let limit = started.elapsed();
    assert!(
        !opened.is_error(),
        "open_url of a page that never finishes loading failed: {}",
        opened.raw
    );

    open_orange(&mut a, "/start");
    let started = Instant::now();
    let reply = a
        .shim
        .call("click", json!({"x": MID.0, "y": MID.1, "screenshot": true}));
    let took = started.elapsed();
    assert!(
        !reply.is_error(),
        "a click whose page never finishes loading should still work: {}",
        reply.raw
    );
    assert!(
        took <= limit + Duration::from_secs(5),
        "the click waited {took:?} for a load that never finishes; open_url gives up \
         after {limit:?}"
    );
    let shot = image(&reply);
    assert!(
        shot.shows(GREEN),
        "the page drawn so far should be on the screen: {shot:?}"
    );
}

/// Typing in a field on a page starts no navigation, and takes no longer
/// than it did.
#[test]
fn typing_in_a_field_returns_without_a_wait() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page("/search", form_page(""));
    a.web.page("/found?q=", slow_page());
    open_orange(&mut a, "/search");
    a.shim.ok("click", json!({"x": MID.0, "y": MID.1}));

    for (tool, args) in [
        ("type", json!({"text": "mount everest"})),
        ("key", json!({"keys": "BackSpace"})),
        ("key", json!({"keys": "ctrl+a"})),
        ("click", json!({"x": MID.0, "y": MID.1})),
    ] {
        let (_, took) = timed(&mut a, tool, args.clone());
        assert!(
            took < QUICK,
            "{tool} {args} started no navigation but took {took:?}"
        );
    }
    assert!(
        a.web.paths().iter().all(|p| !p.starts_with("/found")),
        "nothing should have been submitted; the browser asked for {:?}",
        a.web.paths()
    );
    assert!(a.shim.screenshot().shows(ORANGE));
}

/// A link to an anchor on the same page moves within the document: no new
/// document, no wait.
#[test]
fn a_same_page_anchor_returns_without_a_wait() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    a.web.page(
        "/long",
        Page::html(format!(
            "<!doctype html><html><head><title>Long</title></head>\
             <body style=\"margin:0\">\
             <a href=\"#below\" style=\"display:block;width:100vw;height:100vh;\
             background:{orange}\"></a>\
             <div style=\"height:100vh;background:{cyan}\"></div>\
             <div id=\"below\" style=\"height:100vh;background:{magenta}\"></div>\
             </body></html>",
            orange = css(ORANGE),
            cyan = css(CYAN),
            magenta = css(MAGENTA),
        )),
    );
    open_orange(&mut a, "/long");
    let asked = a.web.requests_for("/long").len();

    let (_, took) = timed(&mut a, "click", json!({"x": MID.0, "y": MID.1}));
    assert!(
        took < QUICK,
        "a click on a same-page #anchor started no new document but took {took:?}"
    );
    assert_eq!(
        a.web.requests_for("/long").len(),
        asked,
        "the anchor reloaded the page"
    );
    let (moved, shot) = a
        .shim
        .screenshot_until(spec26::TIMEOUT, |s| s.shows(MAGENTA));
    assert!(moved, "the anchor didn't move the page: {shot:?}");
}

/// With another app in front of the browser, input to it is not held up:
/// only the browser's navigations are waited for.
#[test]
fn input_to_an_app_that_is_not_the_browser_returns_without_a_wait() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }
    if !foot_installed() {
        eprintln!("SKIPPED: foot isn't installed on this machine");
        return;
    }
    a.web.page("/start", link_page("/arrived"));
    open_orange(&mut a, "/start");

    a.shim.ok(
        "launch_app",
        json!({"app": "foot", "args": ["sh", "-c", "cat > /dev/null"]}),
    );
    let (in_front, shot) = a
        .shim
        .screenshot_until(spec26::TIMEOUT, |s| s.share(ORANGE) < 0.5);
    assert!(
        in_front,
        "foot never came in front of the browser: {shot:?}"
    );

    for (tool, args) in [
        ("type", json!({"text": "hello"})),
        ("key", json!({"keys": "Return"})),
        ("click", json!({"x": MID.0, "y": MID.1})),
    ] {
        let (_, took) = timed(&mut a, tool, args.clone());
        assert!(
            took < QUICK,
            "{tool} {args} to foot took {took:?}: input to an app that isn't the \
             browser must not wait"
        );
    }
    assert!(
        a.web.requests_for("/arrived").is_empty(),
        "input to foot reached the browser"
    );
}

fn foot_installed() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join("foot").is_file()))
}

//! #140 (#39's safety rules): an app limit is checked on every input tool,
//! not only the six of today that allowed_apps_spec lists by hand. Every
//! tool in `tools/list` that gives input (any tool that isn't marked
//! `readOnlyHint: true` and doesn't start a program or open a page, so one
//! added later too) is refused while an app the limit doesn't name is in
//! front, and nothing reaches any app. Uses #31's helpers (spec31/); the
//! interface is #31's (spec31/mod.rs).
#![forbid(unsafe_code)]

#[path = "../spec31/mod.rs"]
mod spec31;

use std::thread;

use serde_json::{Value, json};
use spec31::{BLUE, GREEN, ORANGE, PURPLE, QUIET, World, arguments, assert_refused};

const NOTES: (spec31::Rgb, spec31::Rgb) = (GREEN, BLUE);
const PAINT: (spec31::Rgb, spec31::Rgb) = (ORANGE, PURPLE);

/// The tools that start a program or open a page: the limit checks what
/// they start or open, not the app in front.
const NOT_INPUT: [&str; 2] = ["launch_app", "open_url"];

/// The input tools `tools/list` gives: every tool that may change the
/// screen, but for those that start a program or open a page.
fn input_tools(tools: &[Value]) -> Vec<(String, Value)> {
    tools
        .iter()
        .filter(|t| t["annotations"]["readOnlyHint"] != json!(true))
        .filter_map(|t| {
            let name = t["name"].as_str()?;
            (!NOT_INPUT.contains(&name)).then(|| (name.to_owned(), t["inputSchema"].clone()))
        })
        .collect()
}

#[test]
fn every_input_tool_is_refused_while_an_app_the_limit_doesnt_name_is_in_front() {
    let mut world = World::new();
    let mut agent = world.agent("alpha");
    let notes = agent.launch(&world.env, "notes", NOTES);
    let paint = agent.launch(&world.env, "paint", PAINT);
    agent.click_reaches(&paint);
    let tools = input_tools(&agent.shim.tools());
    let names: Vec<&str> = tools.iter().map(|(n, _)| n.as_str()).collect();
    for known in ["click", "move", "type", "key", "scroll", "drag"] {
        assert!(
            names.contains(&known),
            "{known} gives input, yet tools/list doesn't list it as such: {names:?}"
        );
    }

    world.user_runs(&["allow", "notes"]);

    let before = agent.shim.screenshot();
    let (notes_before, paint_before) = (notes.log.inputs().len(), paint.log.inputs().len());
    for (tool, schema) in &tools {
        let args = arguments(&world.env, tool, schema);
        let reply = agent.shim.call(tool, args.clone());
        assert_refused(
            &reply,
            "paint",
            &format!("{tool} {args} while paint, which the user didn't allow, is in front"),
        );
    }
    thread::sleep(QUIET);
    assert_eq!(
        paint.log.inputs()[paint_before..].to_vec(),
        Vec::<Value>::new(),
        "refused input reached paint"
    );
    assert_eq!(
        notes.log.inputs()[notes_before..].to_vec(),
        Vec::<Value>::new(),
        "refused input reached notes"
    );
    assert_eq!(
        agent.shim.screenshot(),
        before,
        "refused input changed the screen"
    );
}

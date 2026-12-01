//! #195: `run_workflow` replays a saved workflow through the guard, with its
//! inputs filled in, moving on as soon as the screen settles, and lists the
//! saved workflows in its description. Written from the spec alone;
//! spec195/ says what interface it assumes, spec194/ the store it reads.
#![forbid(unsafe_code)]

#[path = "../spec194/mod.rs"]
mod spec194;
#[path = "../spec195/mod.rs"]
mod spec195;

use serde_json::{Map, Value, json};
use spec195::{
    INSTRUCTIONS_LINE, Listed, MAX_LISTED, done, listing, missing_inputs, settle_looks, stopped_at,
    substitute, unknown_inputs,
};

fn object(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("an object")
}

#[test]
fn inputs_are_filled_in_and_literals_kept() {
    let arguments = object(json!({"text": {"input": "text_1"}, "x": 3, "keys": "Tab"}));
    let values = object(json!({"text_1": "Ada", "text_2": "unused"}));
    assert_eq!(
        substitute(&arguments, &values),
        object(json!({"text": "Ada", "x": 3, "keys": "Tab"}))
    );
}

#[test]
fn the_listing_shows_each_workflows_name_description_and_inputs() {
    assert_eq!(listing(&[]), "\n\nNo workflows are saved yet.");
    let workflows = [
        Listed {
            name: "a",
            description: "Does a.",
            inputs: vec![],
        },
        Listed {
            name: "sign-in",
            description: "Signs in.",
            inputs: vec![("text_1", Some("ada")), ("secret_1", None)],
        },
    ];
    assert_eq!(
        listing(&workflows),
        "\n\nSaved workflows:\n- a: Does a. No inputs.\n- sign-in: Signs in. Inputs: text_1 \
         (default \"ada\"), secret_1 (required)."
    );
    let names: Vec<String> = (0..MAX_LISTED + 2).map(|i| format!("w{i:03}")).collect();
    let many: Vec<Listed> = names
        .iter()
        .map(|name| Listed {
            name,
            description: "d",
            inputs: vec![],
        })
        .collect();
    let text = listing(&many);
    assert_eq!(
        text.lines().filter(|l| l.starts_with("- w")).count(),
        MAX_LISTED
    );
    assert!(text.ends_with("\n- and 2 more, not listed: run_workflow takes any saved name."));
}

#[test]
fn the_texts_say_what_happened() {
    assert_eq!(done(1), "done: 1 step");
    assert_eq!(done(6), "done: 6 steps");
    assert_eq!(
        stopped_at("w", 2, 5, "click", "that click fails"),
        "workflow \"w\" stopped at step 2 of 5 (click): that click fails"
    );
    assert_eq!(
        unknown_inputs("w", &["zed", "abc"]),
        "workflow \"w\" has no input abc, zed"
    );
    assert_eq!(
        missing_inputs("w", &["secret_1"]),
        "workflow \"w\" needs input secret_1"
    );
    assert_eq!(settle_looks(0), 2);
    assert_eq!(settle_looks(3), 5);
}

#[test]
fn the_instructions_line_names_both_tools() {
    assert!(INSTRUCTIONS_LINE.starts_with("- "));
    assert!(!INSTRUCTIONS_LINE.contains('\n'));
    for tool in ["save_workflow", "run_workflow"] {
        assert!(INSTRUCTIONS_LINE.contains(&format!("`{tool}`")));
    }
}

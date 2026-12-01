//! #194: `save_workflow` writes the session's recorded steps as a named
//! workflow (0600 files in 0700 folders under the user's data dir), with
//! typed texts and URLs as inputs unless fixed, secrets never written, from
//! a chosen step, replacing one of the same name. Written from the spec
//! alone; spec194/ says what interface it assumes.
#![forbid(unsafe_code)]

#[path = "../spec194/mod.rs"]
mod spec194;

use std::path::PathBuf;

use serde_json::json;
use spec194::{
    Saved, describe_inputs, expected_document, inputs_of, saved_text, valid_description,
    valid_name, workflows_dir,
};

#[test]
fn the_store_is_in_the_data_dir() {
    let at = |p: &str| Some(PathBuf::from(p));
    assert_eq!(
        workflows_dir(Some("/d"), Some("/h")),
        at("/d/hypr-computer/workflows")
    );
    assert_eq!(
        workflows_dir(None, Some("/h")),
        at("/h/.local/share/hypr-computer/workflows")
    );
    assert_eq!(
        workflows_dir(Some(""), Some("/h")),
        at("/h/.local/share/hypr-computer/workflows")
    );
    assert_eq!(
        workflows_dir(Some("rel"), Some("/h")),
        at("/h/.local/share/hypr-computer/workflows")
    );
    assert_eq!(workflows_dir(None, Some("rel")), None);
    assert_eq!(workflows_dir(None, None), None);
}

#[test]
fn names_are_plain_file_names() {
    for good in ["a", "sign-in", "Report_2.v1", "x".repeat(64).as_str()] {
        assert!(valid_name(good), "{good}");
    }
    for bad in [
        "",
        ".",
        "..",
        ".hidden",
        "-x",
        "_x",
        "a/b",
        "a b",
        "é",
        "x".repeat(65).as_str(),
    ] {
        assert!(!valid_name(bad), "{bad}");
    }
    assert!(valid_description("Signs in."));
    for bad in [
        "",
        "   ",
        "two\nlines",
        "tab\there",
        "x".repeat(201).as_str(),
    ] {
        assert!(!valid_description(bad), "{bad:?}");
    }
}

#[test]
fn the_documented_example_is_what_saving_writes() {
    let steps = [
        Saved {
            tool: "open_url",
            arguments: json!({"url": "https://example.com/login", "screenshot": false}),
            reference: None,
        },
        Saved {
            tool: "click",
            arguments: json!({"x": 640, "y": 400, "screenshot": true}),
            reference: Some((608, 368)),
        },
        Saved {
            tool: "type",
            arguments: json!({"text": "ada"}),
            reference: None,
        },
        Saved {
            tool: "key",
            arguments: json!({"keys": "Tab"}),
            reference: None,
        },
        Saved {
            tool: "type",
            arguments: json!({"text": "hunter2"}),
            reference: None,
        },
        Saved {
            tool: "key",
            arguments: json!({"keys": "Return"}),
            reference: None,
        },
    ];
    let document = expected_document(
        "sign-in",
        "Signs in to the example site.",
        &steps,
        &[],
        &["hunter2"],
    );
    assert_eq!(
        document,
        json!({
            "version": 1,
            "name": "sign-in",
            "description": "Signs in to the example site.",
            "inputs": [
                {"name": "url_1", "kind": "url", "default": "https://example.com/login"},
                {"name": "text_1", "kind": "text", "default": "ada"},
                {"name": "secret_1", "kind": "secret"},
            ],
            "steps": [
                {"tool": "open_url", "arguments": {"url": {"input": "url_1"}}},
                {"tool": "click", "arguments": {"x": 640, "y": 400},
                 "reference": {"left": 608, "top": 368, "image": "step-2.png"}},
                {"tool": "type", "arguments": {"text": {"input": "text_1"}}},
                {"tool": "key", "arguments": {"keys": "Tab"}},
                {"tool": "type", "arguments": {"text": {"input": "secret_1"}}},
                {"tool": "key", "arguments": {"keys": "Return"}},
            ],
        })
    );
    assert!(!document.to_string().contains("hunter2"));
    assert_eq!(
        saved_text(false, "sign-in", (3, 8), 6, &inputs_of(&document)),
        "saved workflow \"sign-in\": 6 steps (session steps 3 to 8)\n\
         inputs: url_1 (default \"https://example.com/login\"), text_1 (default \"ada\"), \
         secret_1 (required)"
    );
}

#[test]
fn fixed_stays_literal_and_equal_strings_share_an_input() {
    let typed = |text: &str| Saved {
        tool: "type",
        arguments: json!({ "text": text }),
        reference: None,
    };
    let steps = [typed("a"), typed("b"), typed("a"), typed("Keep")];
    let document = expected_document("w", "d", &steps, &["Keep"], &[]);
    let texts: Vec<_> = document["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["arguments"]["text"].clone())
        .collect();
    assert_eq!(
        texts,
        [
            json!({"input": "text_1"}),
            json!({"input": "text_2"}),
            json!({"input": "text_1"}),
            json!("Keep"),
        ]
    );
    assert_eq!(
        describe_inputs(&inputs_of(&document)),
        "text_1 (default \"a\"), text_2 (default \"b\")"
    );
    assert_eq!(describe_inputs(&[]), "none");
    assert_eq!(
        saved_text(true, "w", (1, 1), 1, &[]),
        "replaced workflow \"w\": 1 step (session steps 1 to 1)\ninputs: none"
    );
}

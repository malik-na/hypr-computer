//! Helpers for the black-box tests of #178 ("close the turns gap with v0.8:
//! a screenshot after an action, a batch that agents actually use"), written
//! from the spec (the issue, `batch`'s `screenshot` in
//! `rust/crates/tools/src/batch.rs`) by an independent test agent. Two
//! tickets: 178-1 (the `screenshot` argument) and 178-2 (the descriptions).
//!
//! # The interface these tests assume
//!
//! **178-1: `screenshot` on the input tools.** `click`, `move`, `type`,
//! `key`, `scroll`, `drag` and `open_url` ([`SHOT_TOOLS`]) each take one
//! more optional argument, named `screenshot`, a boolean, default `false`
//! (the same name, type and meaning as `batch`'s).
//!
//! - **Schema.** In `tools/list`, each of those tools' `inputSchema.properties`
//!   has `screenshot` with `"type": "boolean"` and `"default": false`, and a
//!   non-empty `description`. It is not in `required`. `batch`'s schema is
//!   unchanged (its `screenshot` stays; a step's `action` enum stays the six
//!   input tools, without `open_url`). Tools that don't act (`screenshot`,
//!   `launch_app`) gain nothing.
//! - **Result.** With `screenshot: true` and the action working, the result
//!   is what the action alone gives (the same text content, first), then one
//!   more content block: an `image` block, PNG (`mimeType: "image/png"`),
//!   the same block the `screenshot` tool returns, of the agent's screen
//!   taken after the action finished. Not an error. `screenshot: false`,
//!   `null` or absent: the result is exactly as before, no image block.
//! - **Failure.** If the action itself fails (bad arguments, a point off the
//!   screen, a failed page load), or the guard or the user's limits refuse
//!   the call (stopped by the user, read-only, allowed apps), the result is
//!   that error alone, as without `screenshot`: no image block, and no
//!   screenshot is taken.
//! - **Bad value.** `screenshot` that isn't a boolean (a string, a number)
//!   fails as bad arguments, as it does for `batch`; the message names
//!   `screenshot`; nothing reaches the screen.
//! - **Steps of a batch** don't take it: a step with `screenshot: true` is
//!   bad arguments naming `screenshot`, since the batch's own `screenshot`
//!   is the one look at the end.
//! - **Log.** The action's record is as without it (`screenshot: true`
//!   isn't a secret: it may appear in `arguments` as `true`), and the
//!   trailing screenshot gets a `screenshot` record of its own, as a
//!   batch's does.
//!
//! **178-2: descriptions.** The tool descriptions in `tools/list` say:
//! - `batch`: that it is for forms and for several steps of input (the
//!   words "form" and "step" each appear), that it saves turns, and that it
//!   takes `screenshot`;
//! - each of the seven tools of [`SHOT_TOOLS`]: that it takes the
//!   `screenshot` option (the word `screenshot` appears), and, for the six
//!   that a batch can run, that `batch` is the choice for several in a row
//!   (the word `batch` appears).
//!
//! Only these facts are tested, not the wording.

// Each test file uses a different subset of these helpers.
#![allow(dead_code)]

/// The tools that take `screenshot`.
pub const SHOT_TOOLS: [&str; 7] = [
    "click", "move", "type", "key", "scroll", "drag", "open_url",
];

//! The mismatch check (#196): before a replayed step with a reference
//! image, whether the screen around its target still looks as it did when
//! the step was recorded. Not a tool. For now every step matches.

use ports::{BoxFuture, Screen};

use crate::recording::Reference;
use crate::settle::Settle;

/// What the check found.
pub(crate) enum Check {
    Matches,
    /// It doesn't: why, in words for the agent.
    #[expect(dead_code, reason = "#196 makes the check that finds a difference")]
    Differs(String),
}

/// Whether the screen around a step's target still looks as it did when the
/// step was recorded. For now it always matches, taking no screenshot.
pub(crate) fn check<'a>(
    screen: &'a dyn Screen,
    reference: &'a Reference,
    settle: Settle,
) -> BoxFuture<'a, Check> {
    let _ = (screen, reference, settle);
    Box::pin(async { Check::Matches })
}

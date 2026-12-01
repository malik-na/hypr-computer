//! #197: `forget_workflow` deletes a saved workflow and its reference
//! images. Written from the spec alone; spec197/ says what interface it
//! assumes, spec194/ the store it changes.
#![forbid(unsafe_code)]

#[path = "../spec194/mod.rs"]
mod spec194;
#[path = "../spec197/mod.rs"]
mod spec197;

use spec194::{no_such_workflow, valid_name};
use spec197::forgot;

#[test]
fn the_texts_name_the_workflow() {
    assert!(valid_name("sign-in"));
    assert_eq!(
        forgot("sign-in"),
        "forgot workflow \"sign-in\" and its reference images"
    );
    assert_eq!(
        no_such_workflow("sign-in"),
        "there is no saved workflow \"sign-in\""
    );
}

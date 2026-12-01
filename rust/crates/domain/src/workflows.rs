//! Saved workflows' names. A workflow is kept in a folder named by its name,
//! so a name is always one plain, visible file name.

use std::fmt;

/// The longest name a workflow may have.
const MAX_LEN: usize = 64;

/// A workflow's name: 1 to 64 ASCII letters, digits, '.', '_' and '-', the first a letter or a digit. So it is
/// always one plain folder name: never "", "." or "..", never hidden, never holding a '/'. Case counts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkflowName(String);

impl WorkflowName {
    /// The name, if `name` follows the rule.
    pub fn parse(name: &str) -> Result<WorkflowName, BadName> {
        let starts_well = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        let holds_only_allowed = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if starts_well && holds_only_allowed && name.len() <= MAX_LEN {
            Ok(WorkflowName(name.to_owned()))
        } else {
            Err(BadName(()))
        }
    }

    /// The name itself.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkflowName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why a string isn't a workflow's name. Its text says what a name may hold, and never repeats the string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadName(());

impl fmt::Display for BadName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a workflow's name is 1 to {MAX_LEN} ASCII letters, digits, '.', '_' and '-', \
             starting with a letter or a digit"
        )
    }
}

impl std::error::Error for BadName {}

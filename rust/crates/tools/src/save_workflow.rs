//! `save_workflow`: save the session's recorded steps as a named workflow,
//! which `run_workflow` can run again later without the model.

use domain::workflows::{BadName, WorkflowName};
use ports::{BoxFuture, Screen};
use serde_json::{Map, Value, json};

use crate::args;
use crate::recording::RecordedStep;
use crate::registry::{CallError, Effect, Guard, Tool, ToolOutput, ToolSpec};
use crate::workflow::{self, Input, MAX_DESCRIPTION, Workflow};

pub struct SaveWorkflow;

/// Where workflows go when the daemon has nowhere to keep them.
const NO_STORE: &str = "there is nowhere to keep workflows: neither HOME nor XDG_DATA_HOME is set";

/// What a call asks for, its arguments checked.
struct Request {
    name: WorkflowName,
    description: String,
    from_step: u64,
    fixed: Vec<String>,
    secret: Vec<String>,
}

impl Tool for SaveWorkflow {
    fn spec(&self) -> ToolSpec {
        let schema = json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "The workflow's name: 1 to 64 ASCII letters, digits, '.', '_' \
                                    and '-', starting with a letter or a digit. Saving under a \
                                    name that exists replaces that workflow.",
                },
                "description": {
                    "type": "string",
                    "description": "What the workflow does, in one line of at most 200 \
                                    characters, so an agent can tell when it fits a task.",
                },
                "from_step": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "The first of your session's recorded steps to save: each \
                                    action that worked is a step, numbered from 1. Default 1.",
                },
                "fixed": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Typed texts or URLs to keep as they are in every run. Every \
                                    other one becomes an input that a run can change.",
                },
                "secret": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Typed texts or URLs, such as passwords, never to write \
                                    down: each becomes an input that every run must give.",
                },
            },
            "required": ["name", "description"],
            "additionalProperties": false,
        });
        ToolSpec {
            name: "save_workflow",
            description: "Save the steps you did in this session (each action that worked: \
                          click, type, key, open_url, ...) as a named workflow, so that \
                          `run_workflow` can do them again later without deciding each step. \
                          Typed texts and URLs become the workflow's inputs, unless listed in \
                          `fixed`; those in `secret` are never written, and every run must give \
                          them. Use `from_step` to leave out the steps before the task began."
                .into(),
            input_schema: schema.as_object().cloned().unwrap_or_default(),
        }
    }

    fn effect(&self) -> Effect {
        Effect::Unchecked
    }

    /// Only the guard runs it, through [`Tool::call_guarded`]: it needs the
    /// session.
    fn call<'a>(
        &'a self,
        _screen: &'a dyn Screen,
        _args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<ToolOutput, CallError>> {
        Box::pin(async { Err(CallError::UnknownTool("save_workflow".to_owned())) })
    }

    fn call_guarded<'a>(
        &'a self,
        _screen: &'a dyn Screen,
        guard: &'a Guard<'a>,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<ToolOutput, CallError>> {
        Box::pin(async move {
            let session = guard.session();
            let request = request(&args)?;
            let recorded = session
                .recording()
                .map(|recording| recording.steps())
                .unwrap_or_default();
            let steps: Vec<_> = recorded
                .iter()
                .filter(|step| step.number >= request.from_step)
                .cloned()
                .collect();
            for (list, items) in [("fixed", &request.fixed), ("secret", &request.secret)] {
                for (i, item) in (1..).zip(items.iter()) {
                    let matched = steps
                        .iter()
                        .any(|step| workflow::slot_text(step) == Some(item.as_str()));
                    if !matched {
                        return Err(invalid(format!(
                            "item {i} of `{list}` matches no typed text or URL in the steps \
                             saved"
                        )));
                    }
                }
            }
            let Some(store) = session.workflows() else {
                return Ok(ToolOutput::error(NO_STORE));
            };
            let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
                return Ok(ToolOutput::error(nothing_to_save(
                    request.from_step,
                    &recorded,
                )));
            };
            let numbers = (first.number, last.number);
            let name = request.name.clone();
            let workflow = Workflow::from_steps(
                request.name,
                request.description,
                &steps,
                &request.fixed,
                &request.secret,
            );
            let saved = workflow
                .files()
                .and_then(|files| store.save(&name, files).map_err(|e| e.to_string()));
            Ok(match saved {
                Ok(replaced) => ToolOutput::text(saved_text(
                    replaced,
                    &name,
                    numbers,
                    workflow.steps.len(),
                    &workflow.inputs,
                )),
                Err(why) => ToolOutput::error(format!("can't save workflow \"{name}\": {why}")),
            })
        })
    }

    /// The texts in `fixed` and `secret` are kept by their length only.
    fn logged(&self, args: &Map<String, Value>) -> Map<String, Value> {
        let mut logged = args.clone();
        for key in ["fixed", "secret"] {
            if let Some(list) = logged.get_mut(key) {
                *list = match list.as_array() {
                    Some(items) => Value::Array(items.iter().map(args::characters).collect()),
                    None => args::characters(list),
                };
            }
        }
        logged
    }
}

fn invalid(why: impl Into<String>) -> CallError {
    CallError::InvalidArguments(why.into())
}

/// The call's arguments, checked in order.
fn request(args: &Map<String, Value>) -> Result<Request, CallError> {
    // A name that isn't a string is as bad as "": the text says what a name
    // may hold, and never repeats what was sent.
    let name = args.get("name").and_then(Value::as_str).unwrap_or_default();
    let name = WorkflowName::parse(name).map_err(|e: BadName| invalid(e.to_string()))?;
    let description = args
        .get("description")
        .and_then(Value::as_str)
        .filter(|d| good_description(d))
        .ok_or_else(|| {
            invalid(format!(
                "`description` must be 1 to {MAX_DESCRIPTION} characters on one line, saying \
                 what the workflow does"
            ))
        })?
        .to_owned();
    let from_step = match args.get("from_step") {
        None | Some(Value::Null) => 1,
        Some(value) => value
            .as_u64()
            .filter(|n| *n >= 1)
            .ok_or_else(|| invalid("`from_step` must be a whole number from 1"))?,
    };
    let fixed = args::strings(args, "fixed")?;
    let secret = args::strings(args, "secret")?;
    if fixed.iter().any(|f| secret.contains(f)) {
        return Err(invalid("a text can't be both fixed and secret"));
    }
    Ok(Request {
        name,
        description,
        from_step,
        fixed,
        secret,
    })
}

/// 1 to [`MAX_DESCRIPTION`] characters, no control characters, not only
/// spaces.
fn good_description(description: &str) -> bool {
    let count = description.chars().count();
    (1..=MAX_DESCRIPTION).contains(&count)
        && !description.chars().any(char::is_control)
        && !description.trim().is_empty()
}

/// Why there is nothing to save from step `from_step`, given the steps the
/// session holds.
fn nothing_to_save(from_step: u64, recorded: &[RecordedStep]) -> String {
    match (recorded.first(), recorded.last()) {
        (Some(first), Some(last)) => format!(
            "there are no recorded steps from step {from_step}: this session holds steps {} to \
             {}",
            first.number, last.number
        ),
        _ => "this session has no recorded steps to save".to_owned(),
    }
}

/// The answer to a save that worked.
fn saved_text(
    replaced: bool,
    name: &WorkflowName,
    (first, last): (u64, u64),
    count: usize,
    inputs: &[Input],
) -> String {
    format!(
        "{} workflow \"{name}\": {count} step{} (session steps {first} to {last})\ninputs: {}",
        if replaced { "replaced" } else { "saved" },
        if count == 1 { "" } else { "s" },
        workflow::describe_inputs(inputs),
    )
}

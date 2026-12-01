//! `forget_workflow`: delete a saved workflow and its reference images.

use domain::workflows::WorkflowName;
use ports::{BoxFuture, Screen};
use serde_json::{Map, Value, json};

use crate::registry::{CallError, Effect, Guard, Tool, ToolOutput, ToolSpec};

pub struct ForgetWorkflow;

/// Where workflows go when the daemon has nowhere to keep them.
const NO_STORE: &str = "there is nowhere to keep workflows: neither HOME nor XDG_DATA_HOME is set";

impl Tool for ForgetWorkflow {
    fn spec(&self) -> ToolSpec {
        let schema = json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "The name of the saved workflow to forget.",
                },
            },
            "required": ["name"],
            "additionalProperties": false,
        });
        ToolSpec {
            name: "forget_workflow",
            description: "Delete a saved workflow and its reference images. This is final: \
                          the name is free to save again, but the workflow can't be brought \
                          back."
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
        Box::pin(async { Err(CallError::UnknownTool("forget_workflow".to_owned())) })
    }

    fn call_guarded<'a>(
        &'a self,
        _screen: &'a dyn Screen,
        guard: &'a Guard<'a>,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<ToolOutput, CallError>> {
        Box::pin(async move {
            if let Some(extra) = args.keys().find(|k| *k != "name") {
                return Err(CallError::InvalidArguments(format!(
                    "`{extra}` isn't an argument of forget_workflow: it takes only `name`"
                )));
            }
            // A name that isn't a string is as bad as "": the text says what a
            // name may hold, and never repeats what was sent.
            let name = args.get("name").and_then(Value::as_str).unwrap_or_default();
            let name = WorkflowName::parse(name)
                .map_err(|e| CallError::InvalidArguments(e.to_string()))?;
            let Some(store) = guard.session().workflows() else {
                return Ok(ToolOutput::error(NO_STORE));
            };
            Ok(match store.forget(&name) {
                Ok(true) => ToolOutput::text(format!(
                    "forgot workflow \"{name}\" and its reference images"
                )),
                Ok(false) => ToolOutput::error(format!("there is no saved workflow \"{name}\"")),
                Err(why) => ToolOutput::error(format!("can't forget workflow \"{name}\": {why}")),
            })
        })
    }
}

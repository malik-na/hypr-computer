//! `type`: type text into the app on the agent's screen.

use ports::{Action, BoxFuture, Screen};
use serde_json::{Map, Value, json};

use crate::args;
use crate::registry::{CallError, Tool, ToolOutput, ToolSpec};

pub struct Type;

impl Tool for Type {
    fn spec(&self) -> ToolSpec {
        let schema = json!({
            "type": "object",
            "properties": {
                "text": {"type": "string", "description": "What to type. \\n presses Enter, \\t Tab."},
                "screenshot": args::screenshot_schema(),
            },
            "required": ["text"],
        });
        ToolSpec {
            name: "type",
            description: "Type text into the app on your screen, as key presses, in order. With \
                          `screenshot: true`, the result also has a screenshot taken after it, so \
                          you see the result without another call. For several actions in a row, \
                          such as filling in a form, use `batch`: one call for all of them."
                .into(),
            input_schema: schema.as_object().cloned().unwrap_or_default(),
        }
    }

    fn takes_screenshot(&self) -> bool {
        true
    }

    fn call<'a>(
        &'a self,
        screen: &'a dyn Screen,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<ToolOutput, CallError>> {
        Box::pin(async move {
            let text = args::string(&args, "text")?;
            if let Some(c) = text
                .chars()
                .find(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                return Err(CallError::InvalidArguments(format!(
                    "`text` has the control character {c:?}; only \\n and \\t can be typed"
                )));
            }
            let chars = text.chars().count();
            Ok(match screen.act(Action::Type(text)).await {
                Ok(()) => ToolOutput::text(format!("Typed {chars} characters.")),
                Err(e) => ToolOutput::error(format!("Couldn't type: {e}")),
            })
        })
    }

    /// What was typed may be a password: only its length is kept, of
    /// every argument, so a misnamed `text` is kept no better; but for a
    /// `screenshot` of true or false, which is no secret.
    fn logged(&self, args: &Map<String, Value>) -> Map<String, Value> {
        args.iter()
            .map(|(name, value)| {
                let kept = match value {
                    Value::Bool(_) if name == "screenshot" => value.clone(),
                    _ => args::characters(value),
                };
                (name.clone(), kept)
            })
            .collect()
    }
}

use std::{io, process::ExitCode};

use crate::request::RequestFailure;

pub(super) fn write(mut value: serde_json::Value, actions_summary: bool) -> ExitCode {
    if actions_summary {
        summarize_actions(&mut value);
    }
    match serde_json::to_writer_pretty(io::stdout().lock(), &value) {
        Ok(()) => {
            println!();
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}

pub(super) fn report(error: &RequestFailure) -> ExitCode {
    let (status, message) = match *error {
        RequestFailure::Unavailable(message) => (3, message),
        RequestFailure::Incompatible => (4, "the running backend uses an incompatible API version"),
        RequestFailure::InvalidSession(message) => (1, message),
        RequestFailure::InvalidResponse => (1, "the local backend returned an unexpected response"),
        RequestFailure::Rejected(ref message) => (1, message.as_str()),
    };
    eprintln!("ctxfab: {message}");
    ExitCode::from(status)
}

fn summarize_actions(result: &mut serde_json::Value) {
    if let Some(workflows) = result
        .get_mut("snapshot")
        .and_then(|s| s.get_mut("workflows"))
        .and_then(serde_json::Value::as_array_mut)
    {
        for workflow in workflows {
            if let Some(object) = workflow.as_object_mut() {
                let present = object
                    .remove("definition")
                    .is_some_and(|value| value.is_string());
                object.insert("hasDefinition".into(), present.into());
            }
        }
    }
}

#[cfg(test)]
mod actions_tests {
    #[test]
    fn summary_hides_definition_bytes_without_hiding_provenance() {
        let mut value = serde_json::json!({"snapshot":{"workflows":[
            {"name":"CI", "definition":"sensitive source text", "definitionBlob":"abc"},
            {"name":"unavailable", "definition":null, "definitionBlob":null}
        ], "runs":[{"id":42,"attempt":2}]}});
        super::summarize_actions(&mut value);
        assert_eq!(
            value["snapshot"]["workflows"][0],
            serde_json::json!({"name":"CI", "definitionBlob":"abc", "hasDefinition":true})
        );
        assert_eq!(
            value["snapshot"]["workflows"][1],
            serde_json::json!({"name":"unavailable", "definitionBlob":null, "hasDefinition":false})
        );
        assert_eq!(value["snapshot"]["runs"][0]["attempt"], 2);
    }
}

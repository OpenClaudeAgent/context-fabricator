//! Constrained source selections for answers over pinned file excerpts.

mod findings;
pub(super) use findings::normalize_findings;

use std::fmt::Write as _;

use serde_json::{Value, json};

use super::policy::{FINDINGS_INSTRUCTION, LINE_INSTRUCTION};

pub(super) fn prepare(
    payload: &mut Value,
    options: &super::LineCitationOptions,
    repair: bool,
    policy: Option<&dyn super::LineCitationPolicy>,
) -> Option<&'static str> {
    let schema = &payload["response_format"]["schema"];
    let item = &schema["anyOf"][0]["properties"]["citations"]["items"];
    if item["properties"]["quote"].is_null()
        || !schema["anyOf"][0]["properties"]["analysis"].is_null()
    {
        return None;
    }
    let mut prompt: Value =
        serde_json::from_str(payload["messages"][1]["content"].as_str()?).ok()?;
    let historical = policy.is_some_and(|policy| policy.historical_passages(&prompt));
    number_passages(&mut prompt, &options.windows, historical)?;
    let citation_instruction = if repair && options.resolution.review_findings {
        payload["response_format"]["schema"] = policy?.findings_schema(&prompt)?;
        FINDINGS_INSTRUCTION
    } else {
        for branch in payload["response_format"]["schema"]["anyOf"].as_array_mut()? {
            let item = &mut branch["properties"]["citations"]["items"];
            item["properties"].as_object_mut()?.remove("quote");
            for key in ["startLine", "endLine"] {
                item["properties"][key] = json!({"type":"integer","minimum":1});
            }
            item["required"] = json!(["passage", "startLine", "endLine"]);
        }
        LINE_INSTRUCTION
    };
    payload["messages"][1]["content"] = json!(prompt.to_string());
    Some(citation_instruction)
}

fn number_passages(
    prompt: &mut Value,
    windows: &[Option<std::ops::RangeInclusive<u64>>],
    historical: bool,
) -> Option<()> {
    let kind = if historical { "history" } else { "current" };
    for (index, passage) in prompt["passages"].as_array_mut()?.iter_mut().enumerate() {
        if passage["kind"] != kind {
            return None;
        }
        let first = passage["source"]["startLine"].as_u64()?;
        let last = passage["source"]["endLine"].as_u64()?;
        let text = passage["text"].as_str()?;
        if first == 0 || last.checked_sub(first)?.checked_add(1)? != text.lines().count() as u64 {
            return None;
        }
        let mut numbered = String::new();
        let mut skipped = 0;
        let window = windows.get(index);
        let range = if let Some(Some(window)) = window {
            first.max(*window.start())..=last.min(*window.end())
        } else {
            first..=last
        };
        if range.is_empty() {
            return None;
        }
        for (index, line) in text.split_inclusive('\n').enumerate() {
            let n = first + index as u64;
            if n < *range.start() {
                skipped += line.len();
            } else if range.contains(&n) {
                write!(numbered, "{n}: {line}").ok()?;
            }
        }
        if window.is_some() {
            passage["source"]["startLine"] = json!(range.start());
            passage["source"]["endLine"] = json!(range.end());
            // An application-selected window already starts within the indexed excerpt.
            let original = passage["excerptByteOffset"].as_u64().unwrap_or(0);
            passage["excerptByteOffset"] = json!(original.checked_add(skipped as u64)?);
        }
        passage["text"] = Value::String(numbered);
    }
    Some(())
}

pub(super) fn proposed(draft: &Value) -> Option<Vec<super::ProposedLineCitation>> {
    draft["citations"]
        .as_array()?
        .iter()
        .map(|citation| {
            Some(super::ProposedLineCitation {
                passage: usize::try_from(citation["passage"].as_u64()?).ok()?,
                start_line: citation["startLine"].as_i64()?,
                end_line: citation["endLine"].as_i64()?,
            })
        })
        .collect()
}

pub(super) fn resolve(
    payload: &Value,
    draft: &mut Value,
    resolution: super::CitationResolution,
    policy: Option<&dyn super::LineCitationPolicy>,
) -> Option<()> {
    let prompt: Value = serde_json::from_str(payload["messages"][1]["content"].as_str()?).ok()?;
    let historical = policy.is_some_and(|policy| policy.historical_passages(&prompt));
    for selection in draft["citations"].as_array_mut()? {
        let id = selection["passage"].as_u64()?;
        let passage = prompt["passages"]
            .as_array()?
            .iter()
            .find(|p| p["id"] == id)?;
        let start = selection["startLine"].as_u64()?;
        let end = selection["endLine"].as_u64()?;
        let covers = |p: &Value| {
            start <= end
                && p["source"]["startLine"]
                    .as_u64()
                    .is_some_and(|n| n <= start)
                && p["source"]["endLine"].as_u64().is_some_and(|n| n >= end)
        };
        let passage = if covers(passage) {
            Some(passage)
        } else if resolution.relocate_within_file
            && passage["source"]["path"]
                .as_str()
                .is_some_and(|path| !path.is_empty())
            && passage["source"]["revision"]
                .as_str()
                .is_some_and(|revision| !revision.is_empty())
        {
            // Absolute lines can identify a unique admitted span of the same pinned file.
            let mut matches = prompt["passages"].as_array()?.iter().filter(|p| {
                p["source"]["revision"] == passage["source"]["revision"]
                    && p["source"]["path"] == passage["source"]["path"]
                    && covers(p)
            });
            matches.next().filter(|_| matches.next().is_none())
        } else {
            None
        };
        let Some(passage) = passage else {
            *selection = json!({"passage":id,"quote":""});
            continue;
        };
        let id = passage["id"].as_u64()?;
        let first = passage["source"]["startLine"].as_u64()?;
        let start = if resolution.review_findings {
            policy
                .and_then(|policy| policy.citation_start(passage, start, end))
                .filter(|candidate| (first..=start).contains(candidate))
                .unwrap_or(start)
        } else {
            start
        };
        let mut offset = passage["excerptByteOffset"].as_u64().unwrap_or(0);
        let mut quote = String::new();
        for (index, numbered) in passage["text"].as_str()?.split_inclusive('\n').enumerate() {
            let n = first + index as u64;
            let (_, line) = numbered.split_once(": ")?;
            if n < start {
                offset += line.len() as u64;
            } else if n <= end {
                quote.push_str(line);
            } else {
                break;
            }
        }
        let quote = if historical {
            quote
                .strip_suffix("\r\n")
                .or_else(|| quote.strip_suffix('\n'))
                .unwrap_or(&quote)
        } else {
            quote.trim_end_matches(['\r', '\n'])
        };
        *selection = json!({"passage":id,"quote":quote,"byte_span":{"start":offset,"end":offset+quote.len() as u64}});
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generation::{
        completion::{Instruction, completion_payload},
        policy,
    };

    fn numbered() -> Value {
        let prompt = json!({"passages":[{"kind":"current","id":1,
            "source":{"startLine":10,"endLine":13},"text":"café\r\nrepeat\r\nrepeat\r\nlast"}]});
        completion_payload(
            "fixture",
            prompt.to_string().into(),
            Instruction::Passage,
            &policy::quote_schema(false, 1),
            None,
        )
    }

    #[test]
    fn selected_line_window_preserves_the_full_condition_and_source_offsets() {
        let body = "if r.status_code not in (\n    codes.temporary_redirect,\n    codes.permanent_redirect,\n):\n    req.body = None";
        let text = format!("# préface\n{body}\nnext()");
        let prompt = json!({"question":"POST redirects?",
            "passages":[{"id":1,"kind":"current","source":{"startLine":20,"endLine":26},"excerptByteOffset":17,"text":text}]});
        let request = completion_payload(
            "fixture",
            super::super::CompletionInput {
                line_citations: super::super::LineCitationOptions {
                    windows: Vec::from([Some(21..=25)]),
                    ..super::super::LineCitationOptions::default()
                },
                ..prompt.to_string().into()
            },
            Instruction::Passage,
            &policy::quote_schema(false, 1),
            None,
        );
        let mut draft = json!({"citations":[{"passage":1,"startLine":21,"endLine":25}]});
        assert_eq!(
            resolve(
                &request,
                &mut draft,
                super::super::CitationResolution::default(),
                None,
            ),
            Some(())
        );
        assert_eq!(draft["citations"][0]["quote"], body);
        assert_eq!(
            draft["citations"][0]["byte_span"]["start"],
            17 + "# préface\n".len()
        );
    }

    #[test]
    fn reopens_the_selected_occurrence_with_original_utf8_and_line_endings() {
        let mut draft = json!({"citations":[{"passage":1,"startLine":12,"endLine":13}]});
        assert_eq!(
            resolve(
                &numbered(),
                &mut draft,
                super::super::CitationResolution::default(),
                None,
            ),
            Some(())
        );
        assert_eq!(
            draft["citations"][0],
            json!({"passage":1,"quote":"repeat\r\nlast",
            "byte_span":{"start":15,"end":27}})
        );
    }

    #[test]
    fn clipped_lines_reopen_the_original_passage_with_the_standard_answer_schema()
    -> Result<(), Box<dyn std::error::Error>> {
        let prompt = json!({"question":"Can I distinguish the inputs?", "passages":[{"id":1,"kind":"current","source":{"startLine":10,"endLine":13},
            "text":"café\r\nrepeat\r\nrepeat\r\nlast"}]});
        let request = completion_payload(
            "fixture",
            super::super::CompletionInput {
                line_citations: super::super::LineCitationOptions {
                    windows: Vec::from([Some(12..=13)]),
                    ..super::super::LineCitationOptions::default()
                },
                ..prompt.to_string().into()
            },
            Instruction::Passage,
            &policy::quote_schema(false, 1),
            None,
        );
        let actual: Value = serde_json::from_str(
            request["messages"][1]["content"]
                .as_str()
                .ok_or("user prompt")?,
        )?;
        assert_eq!(actual["passages"][0]["text"], "12: repeat\r\n13: last");
        assert_eq!(
            request["response_format"]["schema"]["anyOf"][0]["properties"]["answer"]["type"],
            "string"
        );
        let mut draft = json!({"answer":"A result from the admitted lines.",
            "citations":[{"passage":1,"startLine":12,"endLine":13}]});
        resolve(
            &request,
            &mut draft,
            super::super::CitationResolution::default(),
            None,
        )
        .ok_or("valid line selection")?;
        assert_eq!(draft["answer"], "A result from the admitted lines.");
        assert_eq!(
            draft["citations"][0]["byte_span"],
            json!({"start":15,"end":27})
        );
        Ok(())
    }

    #[test]
    fn resolves_absolute_lines_only_in_a_unique_admitted_span_of_the_same_file()
    -> Result<(), Box<dyn std::error::Error>> {
        for (path, revision, expected) in [
            ("A.java", "abc", "right"),
            ("B.java", "abc", ""),
            ("A.java", "def", ""),
        ] {
            let source = |id, path, revision, line, text| {
                json!({"id":id,"kind":"current","source":{
                "path":path,"revision":revision,"startLine":line,"endLine":line},"text":text})
            };
            let prompt = json!({"question":"How?", "passages":[source(1,"A.java","abc",10,"left"),source(2,path,revision,11,"right")]});
            let request = completion_payload(
                "fixture",
                prompt.to_string().into(),
                Instruction::Passage,
                &policy::quote_schema(false, 2),
                None,
            );
            let mut draft =
                json!({"answer":"value","citations":[{"passage":1,"startLine":11,"endLine":11}]});
            let mut disabled = draft.clone();
            resolve(
                &request,
                &mut disabled,
                super::super::CitationResolution::default(),
                None,
            )
            .ok_or("line resolution with relocation disabled")?;
            assert_eq!(disabled["citations"][0]["quote"], "");
            resolve(
                &request,
                &mut draft,
                super::super::CitationResolution {
                    relocate_within_file: true,
                    review_findings: false,
                },
                None,
            )
            .ok_or("line resolution")?;
            assert_eq!(draft["citations"][0]["quote"], expected);
            if !expected.is_empty() {
                assert_eq!(draft["citations"][0]["passage"], 2);
            }
        }
        Ok(())
    }

    #[test]
    fn rejects_ranges_outside_the_admitted_source() {
        for (id, start, end) in [(1, 9, 10), (1, 12, 11), (1, 13, 14), (2, 10, 10)] {
            let mut draft = json!({"citations":[{"passage":id,"startLine":start,"endLine":end}]});
            let resolved = resolve(
                &numbered(),
                &mut draft,
                super::super::CitationResolution::default(),
                None,
            );
            if id == 1 {
                assert!(resolved.is_some());
                assert_eq!(draft["citations"][0], json!({"passage":1,"quote":""}));
            } else {
                assert!(resolved.is_none());
            }
        }
    }
}

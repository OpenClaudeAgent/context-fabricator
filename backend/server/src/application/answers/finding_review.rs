use ctxfab_inference::generation::MAX_PASSAGE_CITATIONS;
use serde_json::{Value, json};

/// A missing requested fact blocks publication even when the other claims are supported.
pub(super) fn verdict(decision: &Value, draft: &Value) -> (bool, bool) {
    let Some(facts) = decision["facts"]
        .as_array()
        .filter(|facts| !facts.is_empty())
    else {
        return (false, false);
    };
    let count = draft["citations"].as_array().map_or(0, Vec::len);
    let grounded = |f: &Value| {
        f["status"] == "supported"
            && f["evidence"]
                .as_u64()
                .is_some_and(|id| id > 0 && id <= count as u64)
    };
    let valid = facts
        .iter()
        .all(|f| f["fact"].as_str().is_some_and(|s| !s.trim().is_empty()));
    let supported = valid
        && decision["extraError"] == false
        && facts
            .iter()
            .all(|f| grounded(f) || f["status"] == "missing");
    (supported, valid && facts.iter().all(grounded))
}

pub(super) fn findings_schema(prompt: &Value) -> Option<Value> {
    let ranges: Option<Vec<Value>> = prompt["passages"].as_array()?.iter().map(|passage| {
        let source = &passage["source"];
        let line = json!({"type":"integer","minimum":source["startLine"].as_u64()?,"maximum":source["endLine"].as_u64()?});
        Some(json!({"type":"object","additionalProperties":false,
            "required":["passage","startLine","endLine","statement"],
            "properties":{"passage":{"const":passage["id"]},"startLine":line,"endLine":line,
            "statement":{"type":"string","minLength":1}}}))
    }).collect();
    Some(
        json!({"type":"object","additionalProperties":false,"required":["findings"],
        "properties":{"findings":{"type":"array","maxItems":MAX_PASSAGE_CITATIONS,"items":{"anyOf":ranges?}}}}),
    )
}

/// Include adjacent assignments that feed the selected expression. Only use text already
/// admitted from the same pinned passage, leaving the verifier to reopen the exact bytes.
pub(super) fn include_local_inputs(passage: &Value, start: u64, end: u64) -> Option<u64> {
    let first = passage["source"]["startLine"].as_u64()?;
    let lines: Vec<_> = passage["text"]
        .as_str()?
        .lines()
        .map(|line| line.split_once(": ").map(|(_, code)| code))
        .collect::<Option<_>>()?;
    let mut index = usize::try_from(start.checked_sub(first)?).ok()?;
    let last = usize::try_from(end.checked_sub(first)?).ok()?;
    for _ in 0..3 {
        let Some(previous) = index.checked_sub(1) else {
            break;
        };
        let line = lines.get(previous)?.trim();
        let Some((lhs, rhs)) = line.split_once('=') else {
            break;
        };
        if rhs.is_empty() || rhs.starts_with(['=', '>']) {
            break;
        }
        let Some(variable) = lhs.trim().trim_end_matches(':').split_whitespace().last() else {
            break;
        };
        if !variable.starts_with(|c: char| c.is_alphabetic() || c == '_')
            || !variable.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            break;
        }
        let used = lines.get(index..=last)?.iter().any(|code| {
            code.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == variable)
        });
        if !used {
            break;
        }
        index = previous;
    }
    first.checked_add(u64::try_from(index).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_expression_includes_only_adjacent_local_inputs() {
        let p = json!({"source":{"startLine":11},"text":"11: unrelated = 0\n12: const seed = lookup(x);\n13: n = convert(seed)\n14: emit(n)\n15: exit()"});
        assert_eq!(include_local_inputs(&p, 14, 14), Some(12));
        assert_eq!(include_local_inputs(&p, 15, 15), Some(15));
        assert_eq!(include_local_inputs(&p, 11, 11), Some(11));
    }
}

//! Evidence selection shared by ordinary questions on numbered repository text.
use serde_json::{Value, json};

pub(in super::super) fn normalize_findings(draft: &mut Value) -> Option<()> {
    let mut statements = Vec::new();
    let mut citations = Vec::new();
    for item in draft["findings"].as_array()? {
        statements.push(item["statement"].as_str()?);
        let citation = json!({"passage":item["passage"],"startLine":item["startLine"],"endLine":item["endLine"]});
        if !citations.contains(&citation) {
            citations.push(citation);
        }
    }
    *draft = json!({"answer":statements.join(" "),"citations":citations});
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_claim_order_and_reuses_one_source_range() {
        let item =
            |statement| json!({"passage":2,"startLine":48,"endLine":50,"statement":statement});
        let mut draft = json!({"findings":[item("First."),item("Second.")]});
        assert_eq!(normalize_findings(&mut draft), Some(()));
        assert_eq!(
            draft,
            json!({"answer":"First. Second.","citations":[{"passage":2,"startLine":48,"endLine":50}]})
        );
    }

    #[test]
    fn abstention_has_no_statement_or_citation() {
        let mut draft = json!({"findings":[]});
        assert_eq!(normalize_findings(&mut draft), Some(()));
        assert_eq!(draft, json!({"answer":"","citations":[]}));
    }
}

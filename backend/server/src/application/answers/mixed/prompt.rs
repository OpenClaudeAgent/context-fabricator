use serde_json::{Value, json};

use super::{ContextScope, Source, Sources, citation_options::line_citation_options};
use crate::application::answers::{
    SearchQuery,
    context::code_windows::{CodeWindow, code_passage},
};
use ctxfab_inference::generation::CompletionInput;

impl Sources {
    fn passage(&self, source: Source) -> Value {
        match source {
            Source::Code(i) => code_passage(&self.code[i]),
            Source::Change(i) => {
                let located = &self.changes[i];
                let pair = &located.pair;
                json!({"kind":"history","repository":pair.repository,"branch":located.scope.branch,
                    "beforePath":pair.before.path,"afterPath":pair.after.path,"parent":pair.parent,"child":located.child,
                    "text":format!("Before:\n{}\nAfter:\n{}",pair.before.text,pair.after.text)})
            }
            Source::Run(i) => {
                let located = &self.runs[i];
                json!({"kind":"workflow","repository":located.observation.repository,"branch":located.scope.branch,
                    "text":located.observation.fields()})
            }
        }
    }

    pub(in crate::application::answers) fn ordinary_current(&self) -> bool {
        matches!(
            self.context_scope,
            ContextScope::Ordinary | ContextScope::Pinned
        ) && self.current_code_head().is_some()
            && self.implementation_lines.is_none()
    }

    fn prompt_passage(&self, source: Source, query: &SearchQuery, compact: bool) -> Option<Value> {
        match (&self.context_scope, source) {
            (ContextScope::Checkout { snippet, .. }, Source::Code(i)) => {
                return Some(CodeWindow::snippet(&self.code[i], snippet)?.render());
            }
            (ContextScope::Checkout { run_field, .. }, Source::Run(_)) => {
                let mut value = self.passage(source);
                value["text"] = json!(run_field);
                return Some(value);
            }
            (_, Source::Code(i)) if compact && self.ordinary_current() => {
                if let Some(window) = CodeWindow::lexical(&self.code[i], query.original()) {
                    return Some(window.render());
                }
            }
            _ => {}
        }
        Some(self.passage(source))
    }

    pub(in crate::application::answers) fn prompt(
        &self,
        query: &SearchQuery,
        language: &str,
        count: usize,
        rank_prefix: bool,
        review_evidence: bool,
    ) -> Option<CompletionInput> {
        let indices = if rank_prefix {
            (0..count).collect::<Vec<_>>()
        } else {
            self.packing_order(count)
        };
        let already_measured = !rank_prefix
            && matches!(
                self.context_scope,
                ContextScope::Ordinary | ContextScope::Pinned
            )
            && self.current_code_head().is_some()
            && (count > 1 || self.order.len() == 1)
            && indices.iter().take(count).copied().eq(0..count);
        let passages =
            self.render_passages(query, indices.into_iter().take(count), !rank_prefix)?;
        if already_measured
            && passages
                .iter()
                .all(|p| p.get("excerptByteOffset").is_none())
        {
            return None;
        }
        Some(self.input(query, language, passages, review_evidence))
    }

    // apply_packing has already reordered the code slots. Reuse the admitted layout
    // without selecting a different set of passages during citation repair.
    pub(in crate::application::answers) fn repair_input(
        &self,
        query: &SearchQuery,
        language: &str,
        result: &ctxfab_inference::generation::GenerationResult<crate::application::answers::Draft>,
        review_evidence: bool,
    ) -> Option<CompletionInput> {
        let passages =
            self.render_passages(query, 0..result.evidence_count, !result.optional_context)?;
        Some(self.input(query, language, passages, review_evidence))
    }

    fn render_passages(
        &self,
        query: &SearchQuery,
        indices: impl Iterator<Item = usize>,
        compact: bool,
    ) -> Option<Vec<Value>> {
        indices
            .map(|index| &self.order[index])
            .enumerate()
            .map(|(index, source)| {
                let mut value = self.prompt_passage(*source, query, compact)?;
                value["id"] = json!(index + 1);
                Some(value)
            })
            .collect()
    }

    fn input(
        &self,
        query: &SearchQuery,
        language: &str,
        passages: Vec<Value>,
        review_evidence: bool,
    ) -> CompletionInput {
        let line_citations = line_citation_options(
            &passages,
            self.implementation_lines
                .filter(|_| self.current_code_head().is_some()),
            review_evidence && self.ordinary_current(),
        );
        let prompt = json!({
            "question": query.original(),
            "answerLanguage": language,
            "passages": Value::Array(passages)
        });
        CompletionInput {
            line_citations,
            text: prompt
                .to_string()
                .replace('<', "\\u003c")
                .replace('>', "\\u003e"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{
        SearchHit,
        answers::{Excerpt, VerifiedQuote},
    };
    use crate::domain::corpus::snapshot::Location;

    #[test]
    fn lexical_prompt_uses_pinned_text_and_offsets_for_an_unknown_extension()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut lines = vec!["é\r\n"; 90];
        lines[44] = "threshold = 5\r\n";
        lines[45] = "interval = threshold\r\n";
        let original = lines.concat();
        let revision = "a".repeat(40);
        let url = format!("https://github.com/example/source/blob/{revision}/source.unrecognized");
        let sources = Sources {
            code: vec![Excerpt {
                evidence: SearchHit {
                    source: "github:7:source.unrecognized".into(),
                    title: "source.unrecognized".into(),
                    revision: revision.clone(),
                    kind: "current".into(),
                    tracked_ref: Some("refs/heads/main".into()),
                    access: "available",
                    location: Some(Location {
                        path: "source.unrecognized".into(),
                        blob: "pinned-blob".into(),
                        file_url: url.clone(),
                        start_byte: 200,
                        end_byte: 200 + u32::try_from(original.len())?,
                        start_line: 30,
                        end_line: 119,
                    }),
                },
                text: original.clone(),
                repository_id: Some(7),
            }],
            changes: Vec::new(),
            runs: Vec::new(),
            searched_history: false,
            searched_actions: false,
            requires_attempt: false,
            implementation_lines: None,
            context_scope: ContextScope::Ordinary,
            order: vec![Source::Code(0)],
        };
        let query = SearchQuery::parse_scoped(
            "Why use the threshold instead of the interval?",
            Some(7),
            Some("main".into()),
        )?;
        let render = |prefix, review| -> Result<Value, Box<dyn std::error::Error>> {
            let input = sources
                .prompt(&query, "en", 1, prefix, review)
                .ok_or("code prompt")?;
            Ok(serde_json::from_str(&input.text)?)
        };
        let full = render(true, false)?;
        let reviewed = render(true, true)?;
        assert_eq!(full["question"], query.original());
        assert_eq!(full["passages"][0]["text"], original);
        assert_eq!(full, reviewed);
        let prompt = render(false, false)?;
        assert_eq!(prompt["passages"], render(false, true)?["passages"]);
        let passage = &prompt["passages"][0];
        let offset = usize::try_from(passage["excerptByteOffset"].as_u64().ok_or("byte offset")?)?;
        let first = original[..offset].lines().count();
        let text = passage["text"].as_str().ok_or("text")?;
        assert!(offset > 0);
        assert_eq!(text, &original[offset..offset + text.len()]);
        assert_eq!(passage["source"]["startLine"], 30 + first);
        assert_eq!(
            passage["source"]["endLine"],
            29 + first + text.lines().count()
        );
        assert_eq!(passage["source"]["path"], "source.unrecognized");
        assert_eq!(passage["source"]["revision"], revision);
        assert_eq!(passage["id"], 1);
        let quoted = "interval = threshold";
        let start = offset + text.find(quoted).ok_or("visible quote")?;
        let source = &sources.code[0];
        let citation = VerifiedQuote::exact_span(source, start..start + quoted.len())
            .ok_or("verifiable excerpt range")?;
        assert_eq!(citation.text, quoted);
        assert_eq!(citation.line_url(source), Some(format!("{url}#L75")));
        Ok(())
    }
}

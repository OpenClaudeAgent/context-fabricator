//! Child-side evidence in an explicitly selected Git comparison.
use super::verification::{Origin, anchor_citation, anchor_range_citation};
use super::{
    Anchor, Answer, AnswerError, AnswerMode, AnswerPhase, AnswerRequest, Answers,
    GenerationAttempt, GenerationEvidence, HistoryStore, HunkKey, ModelContext, Request,
    SearchQuery, Selection, Side, observe_generation,
};
use ctxfab_inference::generation::Draft;
use serde_json::json;

use super::declarations::FunctionEvidence;

pub struct AddedEntry {
    pub repository: String,
    pub parent: String,
    pub key: HunkKey,
    pub before: Option<Anchor>,
    pub after: Anchor,
    pub(super) function: Option<FunctionEvidence>,
}

impl AddedEntry {
    pub(super) fn reopen_matches(
        &self,
        history: &dyn HistoryStore,
        selection: Selection<'_>,
    ) -> Result<bool, AnswerError> {
        Ok(history
            .reopen(selection, &self.parent, self.key)?
            .is_some_and(|current| {
                !current.retained
                    && current.hunk.before == self.before
                    && current.hunk.after.as_ref() == Some(&self.after)
            }))
    }
}

pub(super) fn asks_entry(query: &SearchQuery) -> bool {
    let text = query.original().to_lowercase();
    [
        "changelog",
        "change log",
        "release notes",
        "journal des modifications",
    ]
    .iter()
    .any(|name| text.contains(name))
}

pub(super) fn added_symbol(query: &SearchQuery) -> Option<&str> {
    let q = query.original();
    if !q.split(|c: char| !c.is_alphabetic()).any(|word| {
        matches!(
            word.to_ascii_lowercase().as_str(),
            "add" | "added" | "adding" | "introduce" | "introduced"
        )
    }) {
        return None;
    }
    let mut names = q.split('`').skip(1).step_by(2);
    let symbol = names.next()?.rsplit("::").next()?;
    (!symbol.is_empty()
        && symbol.chars().all(|c| c.is_alphanumeric() || c == '_')
        && names.next().is_none())
    .then_some(symbol)
}

pub(super) fn changelog(path: &str) -> bool {
    let basename = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    matches!(
        basename.split('.').next(),
        Some("changes" | "changelog" | "news" | "release-notes")
    )
}

impl Answers {
    pub(super) fn answer_added_entry(
        &self,
        query: &SearchQuery,
        selection: Selection<'_>,
        entry: &AddedEntry,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let mut answer = Answer::withheld(
            request,
            AnswerMode::Selected,
            None,
            vec![selection.scope.repository_id],
        );
        let language = self
            .repository
            .settings()
            .map_err(|_| AnswerError::Storage)?
            .preferred_answer_language();
        let mut prompt = json!({
            "question": query.original(),
            "answerLanguage": super::super::answer_language(language),
            "passages": [{
                "id": 1,
                "kind": "history",
                "change": "child-side lines from the selected change",
                "source": {
                    "path": entry.after.path,
                    "revision": selection.child,
                    "startLine": entry.after.start_line,
                    "endLine": entry.after.end_line
                },
                "text": entry.after.text
            }]
        });
        if let Some(function) = &entry.function {
            if function.executable.is_empty() {
                return Ok(answer);
            }
            prompt["addedFunction"] = json!({
                "startLine": function.function.start(),
                "endLine": function.function.end(),
                "declarationEndLine": function.declaration.end()
            });
            if let Some(effects) = &function.object_effects {
                prompt["objectEffects"] = effects.clone();
            }
        } else {
            prompt["citationInstructions"] = json!(
                "Support each distinct part of the answer with a separate citation. For each quote, copy an exact, unique substring from one source line. Preserve punctuation. Do not join lines or insert ellipses."
            );
        }
        let prompt = prompt.to_string();
        let (observer, trace) = (metadata.observer, metadata.trace);
        (metadata.report_phase)(AnswerPhase::Generating);
        let result =
            match observe_generation(observer, trace, GenerationEvidence::Passages, |record| {
                request.generate(1, false, record, |_| prompt.clone())
            })? {
                GenerationAttempt::Completed(result) => result,
                GenerationAttempt::WithoutDraft(stop) => return Ok(answer.stopped(stop)),
            };
        (metadata.report_phase)(AnswerPhase::Verifying);
        let draft = result.draft;
        answer.model_context = ModelContext::from_completion(result.completion_prompt.as_deref());
        if draft.answer.trim().is_empty() || draft.citations.is_empty() {
            return Ok(answer);
        }
        if !entry.reopen_matches(
            self.history.as_deref().ok_or(AnswerError::Storage)?,
            selection,
        )? {
            return Ok(answer);
        }
        let Some(citations) = verified_citations(selection, entry, &draft) else {
            return Ok(answer);
        };
        answer.outcome = "answered";
        answer.text = Some(draft.answer);
        answer.citations = citations;
        answer
            .evidence_repository_ids
            .push(selection.scope.repository_id);
        Ok(answer)
    }
}

fn verified_citations(
    selection: Selection<'_>,
    entry: &AddedEntry,
    draft: &Draft,
) -> Option<Vec<super::Citation>> {
    let origin = Origin {
        repository: &entry.repository,
        parent: &entry.parent,
        key: entry.key,
    };
    let mut citations = Vec::new();
    let mut has_behavior = false;
    for reference in &draft.citations {
        if reference.passage != 1 {
            return None;
        }
        let citation = if let Some(function) = &entry.function {
            let span = reference.byte_span.clone()?;
            let prefix = entry.after.text.get(..span.start)?;
            if !prefix.is_empty() && !prefix.ends_with('\n')
                || entry.after.text.get(span.clone())? != reference.quote
            {
                return None;
            }
            let start = entry.after.start_line + prefix.bytes().filter(|b| *b == b'\n').count();
            let end = start + reference.quote.bytes().filter(|b| *b == b'\n').count();
            let range = start..=end;
            if !function.function.contains(&start) || !function.function.contains(&end) {
                return None;
            }
            let supports_behavior = function.executable.range(range.clone()).next().is_some();
            if !supports_behavior && function.declaration != range {
                return None;
            }
            has_behavior |= supports_behavior;
            let citation =
                anchor_range_citation(selection, origin, Side::After, &entry.after, range, false)?;
            if citation.quote != reference.quote {
                return None;
            }
            citation
        } else {
            let quote = reference.quote.trim();
            if quote.len() < super::super::MIN_QUOTE_BYTES {
                return None;
            }
            let index = unique_quote_line(&entry.after.text, quote)?;
            anchor_citation(
                selection,
                origin,
                Side::After,
                &entry.after,
                entry.after.start_line + index,
                false,
            )?
        };
        if !citations
            .iter()
            .any(|c: &super::Citation| c.line_url == citation.line_url)
        {
            citations.push(citation);
        }
    }
    if let Some(function) = &entry.function {
        if !has_behavior {
            return None;
        }
        if let Some(contract) = &function.panic_contract
            && draft
                .answer
                .split(|c: char| !c.is_alphabetic())
                .any(|word| {
                    matches!(
                        word.to_lowercase().as_str(),
                        "panic" | "panics" | "panicking" | "panique"
                    )
                })
        {
            citations.push(anchor_range_citation(
                selection,
                origin,
                Side::After,
                &entry.after,
                contract.clone(),
                false,
            )?);
        }
        let signature = anchor_range_citation(
            selection,
            origin,
            Side::After,
            &entry.after,
            function.declaration.clone(),
            false,
        )?;
        let location = signature.evidence.location.as_ref()?;
        if !citations.iter().any(|citation| {
            citation.evidence.location.as_ref().is_some_and(|cited| {
                cited.start_line <= location.start_line && cited.end_line >= location.end_line
            })
        }) {
            citations.push(signature);
        }
    }
    Some(citations)
}

fn unique_quote_line(text: &str, quote: &str) -> Option<usize> {
    let mut matches = text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(quote));
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

#[cfg(test)]
mod tests {
    use super::unique_quote_line;

    #[test]
    fn citation_selects_only_a_unique_line() {
        let text = "fix a link
fix the Builder wiki link";
        assert_eq!(unique_quote_line(text, "Builder wiki"), Some(1));
        assert_eq!(unique_quote_line(text, "link"), None);
        assert_eq!(unique_quote_line(text, "guide"), None);
    }
}

#[cfg(test)]
mod citation_tests {
    use super::*;
    use ctxfab_inference::generation::Reference;
    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn entry(path: &str, text: &str) -> AddedEntry {
        let after = Anchor {
            path: path.into(),
            blob: "3".repeat(40),
            start_byte: 40,
            end_byte: 40 + text.len(),
            start_line: 10,
            end_line: 9 + text.lines().count(),
            text: text.into(),
        };
        AddedEntry {
            repository: "example/queue".into(),
            parent: "a".repeat(40),
            key: HunkKey { change: 1, hunk: 0 },
            before: None,
            function: super::super::declarations::rust_function(&after, "pop"),
            after,
        }
    }
    fn reference(text: &str, line: &str) -> Reference {
        Reference {
            passage: 1,
            quote: line.into(),
            byte_span: text.find(line).map(|start| start..start + line.len()),
        }
    }
    #[test]
    fn behavior_requires_an_executable_span_and_preserves_signature_and_contract() -> TestResult {
        let query = SearchQuery::parse_scoped(
            "What did adding `Queue::pop` introduce?",
            Some(12),
            Some("main".into()),
        )?;
        assert_eq!(added_symbol(&query), Some("pop"));
        let revision = "b".repeat(40);
        let selection = Selection::parse(&query, &revision)?;
        let text = "/// # Panics\n/// Panics when empty.\npub fn pop() -> i32 {\n    queue().pop().unwrap()\n}\n";
        let added = entry("src/queue.rs", text);
        assert!(added.function.is_some());
        let signature = "pub fn pop() -> i32 {";
        let body = "    queue().pop().unwrap()";
        let mut draft = Draft {
            answer: "It panics on an empty queue.".into(),
            citations: vec![reference(text, body)],
        };
        let proof = verified_citations(selection, &added, &draft).ok_or("no proof")?;
        assert_eq!(proof.len(), 3);
        assert_eq!(proof[0].quote, body);
        assert!(proof[1].quote.contains("Panics when empty"));
        assert_eq!(proof[2].quote, signature);
        draft.answer = "It removes an element.".into();
        draft.citations.push(reference(text, signature));
        assert_eq!(
            verified_citations(selection, &added, &draft)
                .ok_or("lost proof")?
                .len(),
            2
        );
        for bad in [
            signature,
            "}",
            "queue().pop().unwrap()",
            "/// Panics when empty.",
            "    return 42;",
        ] {
            draft.citations = vec![reference(text, bad)];
            assert!(
                verified_citations(selection, &added, &draft).is_none(),
                "{bad}"
            );
        }
        draft.citations = vec![reference(text, body)];
        draft.citations[0].quote.push('!');
        assert!(verified_citations(selection, &added, &draft).is_none());
        Ok(())
    }
    #[test]
    fn changelog_requires_unique_quote_in_the_selected_passage() -> TestResult {
        let query = SearchQuery::parse_scoped(
            "What changed in the release notes?",
            Some(12),
            Some("main".into()),
        )?;
        assert!(asks_entry(&query));
        assert!(changelog("docs/CHANGELOG.md"));
        assert!(!changelog("CHANGELOG/archive.md"));
        let revision = "b".repeat(40);
        let selection = Selection::parse(&query, &revision)?;
        let line = "Added configurable timeouts for reads.";
        let text = format!("## Changes\n{line}\n## Changes\n");
        let added = entry("CHANGELOG.md", &text);
        let mut draft = Draft {
            answer: "Timeouts.".into(),
            citations: vec![reference(&text, line), reference(&text, line)],
        };
        let proof = verified_citations(selection, &added, &draft).ok_or("missing proof")?;
        assert_eq!(proof.len(), 1);
        assert_eq!(proof[0].quote, line);
        draft.citations[0].passage = 2;
        assert!(verified_citations(selection, &added, &draft).is_none());
        for bad in [
            "## Changes",
            "Added",
            "Added configurable timeouts for writes.",
        ] {
            draft.citations = vec![reference(&text, bad)];
            assert!(verified_citations(selection, &added, &draft).is_none());
        }
        Ok(())
    }
}

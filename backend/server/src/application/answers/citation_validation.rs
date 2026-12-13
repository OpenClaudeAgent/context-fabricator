use ctxfab_inference::generation::{Draft, MAX_PASSAGE_CITATIONS};

use super::{
    AnswerError, Answers, Citation, CodeScope, Excerpt, MIN_QUOTE_BYTES,
    code_quotes::{self, VerifiedQuote},
    java_doc_quotes, markdown_quotes,
};

impl Answers {
    pub(super) fn validate(
        &self,
        sources: &[Excerpt],
        draft: &Draft,
        scope: Option<&CodeScope>,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        if draft.answer.trim().is_empty()
            || draft.answer.len() > 2_048
            || draft.citations.len() > MAX_PASSAGE_CITATIONS
        {
            return Ok(None);
        }
        let mut corrected;
        let draft = if draft.citations.iter().any(|r| r.quote.contains("<? >")) {
            corrected = draft.clone();
            self.relocate_wildcards(sources, &mut corrected, scope)?;
            &corrected
        } else {
            draft
        };
        let used = if let Some(used) = verified_quotes(sources, draft) {
            used
        } else {
            let repaired = self.repair_quote_layout(sources, draft, scope)?;
            let Some(used) = verified_quotes_with_breaks(sources, draft, &repaired) else {
                return Ok(None);
            };
            used
        };
        self.reopen_citations(sources.iter(), used, scope)
    }

    pub(super) fn validate_root_readme(
        &self,
        sources: &[Excerpt],
        draft: &Draft,
        scope: Option<&CodeScope>,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        let original = self.validate(sources, draft, scope)?;
        if original.is_some() {
            return Ok(original);
        }
        let Some(head) = markdown_quotes::published_root(sources) else {
            return Ok(None);
        };
        let Some(document) = self.evidence.current_document(head, scope)? else {
            return Ok(None);
        };
        let Some(relocated) = markdown_quotes::relocate(sources, draft, &document) else {
            return Ok(None);
        };
        self.validate(sources, &relocated, scope)
    }

    fn relocate_wildcards(
        &self,
        sources: &[Excerpt],
        draft: &mut Draft,
        scope: Option<&CodeScope>,
    ) -> Result<(), AnswerError> {
        for reference in &mut draft.citations {
            if reference.byte_span.is_some() || !reference.quote.contains("<? >") {
                continue;
            }
            let Some(cited) = reference
                .passage
                .checked_sub(1)
                .and_then(|i| sources.get(i))
            else {
                continue;
            };
            let original = reference.quote.trim().replace("<? >", "<?>");
            let Some(found) = VerifiedQuote::recover_passage(sources, cited, &original) else {
                continue;
            };
            let Some(document) = self.evidence.current_document(found.excerpt, scope)? else {
                continue;
            };
            let Some(range) =
                java_doc_quotes::wildcard_span(found.excerpt, reference.quote.trim(), &document)
            else {
                continue;
            };
            if let Some(index) = sources.iter().position(|s| std::ptr::eq(s, found.excerpt)) {
                reference.passage = index + 1;
                reference.quote = original;
                reference.byte_span = Some(range);
            }
        }
        Ok(())
    }

    fn repair_quote_layout(
        &self,
        sources: &[Excerpt],
        draft: &Draft,
        scope: Option<&CodeScope>,
    ) -> Result<Vec<Option<std::ops::Range<usize>>>, AnswerError> {
        let mut spans = Vec::new();
        for reference in &draft.citations {
            let mut verified = None;
            if let Some(source) = reference
                .passage
                .checked_sub(1)
                .and_then(|i| sources.get(i))
            {
                let quote = reference.quote.trim();
                if let Some(range) = markdown_quotes::escaped_lf_span(source, quote)
                    && let Some(document) = self.evidence.current_document(source, scope)?
                    && markdown_quotes::is_prose_span(source, &range, &document)
                {
                    verified = Some(range);
                } else if let Some(range) = java_doc_quotes::paragraph_span(source, quote)
                    && let Some(document) = self.evidence.current_document(source, scope)?
                    && java_doc_quotes::is_javadoc_span(source, &range, &document)
                {
                    verified = Some(range);
                }
            }
            spans.push(verified);
        }
        Ok(spans)
    }

    pub(super) fn reopen_citations<'a>(
        &self,
        sources: impl ExactSizeIterator<Item = &'a Excerpt> + Clone,
        used: Vec<VerifiedQuote<'a>>,
        scope: Option<&CodeScope>,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        let hits: Vec<_> = sources
            .clone()
            .map(|source| source.evidence.clone())
            .collect();
        // Any prompt passage can influence the answer, including uncited text.
        let current = self.evidence.excerpts(&hits, scope)?;
        if current.len() != sources.len()
            || sources.zip(&current).any(|(before, after)| {
                !before.evidence.same_evidence(&after.evidence)
                    || before.repository_id != after.repository_id
                    || before.text != after.text
            })
        {
            return Ok(None);
        }
        Ok(used
            .into_iter()
            .map(|quote| {
                let previous = quote.excerpt;
                let found = current.iter().find(|excerpt| {
                    excerpt.evidence.same_evidence(&previous.evidence)
                        && excerpt.repository_id == previous.repository_id
                        && excerpt.text == previous.text
                        && excerpt.text.contains(quote.text)
                })?;
                Some(Citation {
                    evidence: found.evidence.clone(),
                    quote: quote.text.to_owned(),
                    line_url: quote.line_url(found),
                    comparison: None,
                    workflow_run: None,
                    graph: None,
                })
            })
            .collect())
    }
}

pub(super) fn verified_quotes<'a>(
    sources: &'a [Excerpt],
    draft: &'a Draft,
) -> Option<Vec<VerifiedQuote<'a>>> {
    verified_quotes_with_breaks(sources, draft, &[])
}

pub(super) fn verified_quotes_with_breaks<'a>(
    sources: &'a [Excerpt],
    draft: &'a Draft,
    repaired: &[Option<std::ops::Range<usize>>],
) -> Option<Vec<VerifiedQuote<'a>>> {
    let mut used: Vec<VerifiedQuote<'_>> = Vec::new();
    for (index, reference) in draft.citations.iter().enumerate() {
        let source = sources.get(reference.passage.checked_sub(1)?)?;
        let quote = reference.quote.trim();
        if quote.len() < MIN_QUOTE_BYTES {
            return None;
        }
        let candidates = if let Some(span) = &reference.byte_span {
            if source.text.get(span.clone())? != reference.quote {
                return None;
            }
            vec![VerifiedQuote::exact_span(source, span.clone())?.with_throw_guard()]
        } else if let Some(literal) = VerifiedQuote::literal(source, quote) {
            vec![literal.with_context()]
        } else if let Some(line) = markdown_quotes::reopen_line(source, quote) {
            vec![line]
        } else if let Some(corrected) = VerifiedQuote::recover_passage(sources, source, quote) {
            vec![corrected.with_context()]
        } else if let Some(paragraph) = code_quotes::reopen_rust_doc_paragraph(source, quote) {
            vec![paragraph]
        } else if let Some(wrapped) = code_quotes::reopen_wrapped(sources, source, quote) {
            wrapped
                .into_iter()
                .map(VerifiedQuote::with_context)
                .collect()
        } else {
            vec![VerifiedQuote::exact_span(
                source,
                repaired.get(index)?.as_ref()?.clone(),
            )?]
        };
        for quote in candidates {
            if !used.iter().any(|other| {
                other.text == quote.text
                    && other
                        .excerpt
                        .evidence
                        .same_evidence(&quote.excerpt.evidence)
            }) {
                used.push(quote);
            }
        }
        if used.len() > MAX_PASSAGE_CITATIONS {
            return None;
        }
    }
    Some(used)
}

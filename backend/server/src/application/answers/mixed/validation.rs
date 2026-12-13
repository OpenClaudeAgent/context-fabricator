use ctxfab_inference::generation::{MAX_PASSAGE_CITATIONS, Reference};

use super::{ContextScope, LocatedPair, Source, Sources};
use crate::application::answers::{
    AnswerError, Answers, Citation, CodeScope, Draft, MAX_SOURCES, actions, checkout,
    context::code_windows::CodeWindow,
    history::{self, Side},
};

impl Sources {
    fn validate_code(
        &self,
        answers: &Answers,
        count: usize,
        draft: &Draft,
        scope: Option<&CodeScope>,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        let validate = if self.context_scope == ContextScope::RootReadme {
            Answers::validate_root_readme
        } else {
            Answers::validate
        };
        validate(answers, &self.code[..count], draft, scope)
    }

    fn validate_checkout(
        &self,
        answers: &Answers,
        draft: &Draft,
        scope: Option<&CodeScope>,
        snippet: &str,
        field: &str,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        let mut has_code = false;
        let mut has_run = false;
        for reference in &draft.citations {
            match self.order[reference.passage - 1] {
                Source::Code(_)
                    if !reference.quote.trim().is_empty()
                        && checkout::contains_quote(snippet, &reference.quote) =>
                {
                    has_code = true;
                }
                Source::Run(_) if reference.quote.trim() == field => has_run = true,
                _ => return Ok(None),
            }
        }
        if matches!(
            self.context_scope,
            ContextScope::Checkout { method: false, .. }
        ) && !checkout::flags_supported(snippet, &draft.answer)
        {
            return Ok(None);
        }
        if !(has_code && has_run) {
            return Ok(None);
        }
        let Some(window) = CodeWindow::snippet(&self.code[0], snippet) else {
            return Ok(None);
        };
        let code = Draft {
            answer: draft.answer.clone(),
            citations: vec![Reference {
                passage: 1,
                quote: snippet.to_owned(),
                byte_span: Some(window.excerpt_bytes()),
            }],
        };
        let Some(mut verified) = answers.validate(&self.code, &code, scope)? else {
            return Ok(None);
        };
        let run = &self.runs[0];
        let Some(workflow) = actions::reopen_citations(
            answers.actions.as_deref().ok_or(AnswerError::Storage)?,
            &run.selection(),
            &run.observation,
            &run.observation.fields(),
            &[field],
        )?
        else {
            return Ok(None);
        };
        verified.extend(workflow);
        Ok(Some(verified))
    }

    pub(in crate::application::answers) fn validate(
        &self,
        answers: &Answers,
        count: usize,
        draft: &Draft,
        scope: Option<&CodeScope>,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        if draft.answer.trim().is_empty()
            || draft.answer.len() > 2048
            || draft.citations.is_empty()
            || draft.citations.len() > MAX_PASSAGE_CITATIONS
            || draft
                .citations
                .iter()
                .any(|r| r.passage == 0 || r.passage > count)
        {
            return Ok(None);
        }
        if self.order[..count]
            .iter()
            .all(|source| matches!(source, Source::Code(_)))
        {
            if self.requires_attempt {
                return Ok(None);
            }
            return self.validate_code(answers, count, draft, scope);
        }
        if let ContextScope::Checkout {
            snippet, run_field, ..
        } = &self.context_scope
        {
            return self.validate_checkout(answers, draft, scope, snippet, run_field);
        }
        self.validate_interleaved(answers, count, draft, scope)
    }

    fn validate_interleaved(
        &self,
        answers: &Answers,
        count: usize,
        draft: &Draft,
        scope: Option<&CodeScope>,
    ) -> Result<Option<Vec<Citation>>, AnswerError> {
        let mut citations = Vec::new();
        let mut code_count = 0;
        let mut code_draft = Draft {
            answer: draft.answer.clone(),
            citations: Vec::new(),
        };
        for (index, source) in self.order[..count].iter().enumerate() {
            let quotes: Vec<_> = draft
                .citations
                .iter()
                .filter(|r| r.passage == index + 1)
                .map(|r| r.quote.trim())
                .collect();
            match *source {
                Source::Code(i) => {
                    code_count += 1;
                    for quote in quotes {
                        code_draft.citations.push(Reference {
                            byte_span: None,
                            passage: i + 1,
                            quote: quote.into(),
                        });
                    }
                }
                Source::Change(i) => {
                    let located = &self.changes[i];
                    let selection = history::Selection {
                        scope: &located.scope,
                        child: &located.child,
                    };
                    let pair = &located.pair;
                    let Some(current) = answers
                        .history
                        .as_ref()
                        .ok_or(AnswerError::Storage)?
                        .reopen(selection, &pair.parent, pair.key)?
                    else {
                        return Ok(None);
                    };
                    if current.hunk.before.as_ref() != Some(&pair.before)
                        || current.hunk.after.as_ref() != Some(&pair.after)
                    {
                        return Ok(None);
                    }
                    if !quotes.is_empty() {
                        let Some(pair_citations) =
                            change_quotes(located, &quotes, current.retained)
                        else {
                            return Ok(None);
                        };
                        citations.extend(pair_citations);
                    }
                }
                Source::Run(i) => {
                    let located = &self.runs[i];
                    let Some(run_citations) = actions::reopen_citations(
                        answers.actions.as_deref().ok_or(AnswerError::Storage)?,
                        &located.selection(),
                        &located.observation,
                        &located.observation.fields(),
                        &quotes,
                    )?
                    else {
                        return Ok(None);
                    };
                    citations.extend(run_citations);
                }
            }
        }
        if code_count > 0 {
            let Some(mut code) = answers.validate(&self.code[..code_count], &code_draft, scope)?
            else {
                return Ok(None);
            };
            code.append(&mut citations);
            citations = code;
        }
        let supported =
            !self.requires_attempt || citations.iter().any(|c| c.workflow_run.is_some());
        Ok((supported && citations.len() <= MAX_SOURCES).then_some(citations))
    }
}

fn change_quotes(located: &LocatedPair, quotes: &[&str], retained: bool) -> Option<Vec<Citation>> {
    let pair = &located.pair;
    let selection = history::Selection {
        scope: &located.scope,
        child: &located.child,
    };
    let mut citations = Vec::new();
    let mut before = false;
    let mut after = false;
    for &quote in quotes {
        if quote.is_empty() {
            return None;
        }
        let mut matches = [(Side::Before, &pair.before), (Side::After, &pair.after)]
            .into_iter()
            .flat_map(|(side, anchor)| {
                anchor
                    .text
                    .lines()
                    .enumerate()
                    .filter(move |(_, line)| line.trim() == quote)
                    .map(move |(offset, _)| (side, anchor.start_line + offset))
            });
        let (side, line) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let citation = history::citation(selection, pair, side, line, retained)?;
        match side {
            Side::Before => before = true,
            Side::After => after = true,
        }
        citations.push(citation);
    }
    (before && after).then_some(citations)
}

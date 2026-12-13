//! Independent local rankings interleaved under one generation budget.
use std::collections::BTreeSet;

use super::actions_scope::AttemptRequest;
use super::{
    AnswerError, Answers, CodeScope, Draft, EvidenceStore, Excerpt, MAX_SOURCES, SearchQuery,
    actions, history,
};
use actions::LocatedRun;
use history::LocatedPair;

mod citation_options;
mod inspection;
mod packing;
mod prompt;
mod validation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Code(usize),
    Change(usize),
    Run(usize),
}

#[derive(PartialEq, Eq)]
enum ContextScope {
    Ordinary,
    Pinned,
    SelectedCheckout,
    RootReadme,
    Checkout {
        snippet: String,
        run_field: String,
        method: bool,
    },
}

pub(super) struct Sources {
    code: Vec<Excerpt>,
    changes: Vec<LocatedPair>,
    runs: Vec<LocatedRun>,
    searched_history: bool,
    searched_actions: bool,
    requires_attempt: bool,
    implementation_lines: Option<[(usize, usize); 2]>,
    context_scope: ContextScope,
    pub(super) order: Vec<Source>,
}

fn interleave(code_len: usize, change_len: usize, run_len: usize) -> Vec<Source> {
    let mut order = Vec::new();
    for i in 0..MAX_SOURCES {
        if i < code_len {
            order.push(Source::Code(i));
        }
        if i < change_len {
            order.push(Source::Change(i));
        }
        if i < run_len {
            order.push(Source::Run(i));
        }
    }
    order.truncate(MAX_SOURCES);
    order
}

fn pinned_sources(
    actions: &dyn actions::ActionsStore,
    selection: &actions::Selection<'_>,
    code: &mut Vec<Excerpt>,
    changes: &mut Vec<LocatedPair>,
) -> Result<Vec<LocatedRun>, AnswerError> {
    let observed = actions.run(selection)?;
    let head = observed.as_ref().map(|o| o.run.head_sha.as_str());
    code.retain(|p| {
        Some(p.evidence.revision.as_str()) == head
            && p.repository_id == Some(selection.scope.repository_id)
    });
    changes.retain(|p| {
        Some(p.child.as_str()) == head && p.scope.repository_id == selection.scope.repository_id
    });
    Ok(observed
        .into_iter()
        .map(|observation| LocatedRun {
            scope: CodeScope {
                repository_id: selection.scope.repository_id,
                branch: selection.scope.branch.clone(),
            },
            observation,
        })
        .collect())
}

impl Sources {
    pub(super) fn discover(
        answers: &Answers,
        query: &SearchQuery,
        mut code: Vec<Excerpt>,
        selected: Option<&actions::Selection<'_>>,
        implementation_lines: Option<[(usize, usize); 2]>,
    ) -> Result<Self, AnswerError> {
        let (history, actions) = (answers.history.as_deref(), answers.actions.as_deref());
        let attempt = AttemptRequest::parse(query);
        let target = attempt.as_ref().and_then(|request| request.target.as_ref());
        let mut changes = match history {
            Some(history) => history.discover(query)?,
            None => Vec::new(),
        };
        let runs = match (actions, selected) {
            (Some(store), Some(selection)) => {
                pinned_sources(store, selection, &mut code, &mut changes)?
            }
            (Some(store), None) if attempt.is_none() || target.is_some() => {
                store.discover(query, target)?
            }
            _ => Vec::new(),
        };
        if selected.is_some()
            && let Some(task) = super::checkout::Task::parse(query)
        {
            let proof = match runs.as_slice() {
                [selected] => task.select(answers.evidence.as_ref(), query, selected)?,
                _ => None,
            };
            let (code, order, context_scope) =
                if let (Some(passage), [run]) = (proof, runs.as_slice()) {
                    let (_, snippet) = task.snippet(&passage.text).ok_or(AnswerError::Storage)?;
                    let run_field = task.observation_line(run).ok_or(AnswerError::Storage)?;
                    (
                        vec![passage],
                        vec![Source::Code(0), Source::Run(0)],
                        ContextScope::Checkout {
                            snippet,
                            run_field,
                            method: task.is_method(),
                        },
                    )
                } else {
                    (Vec::new(), Vec::new(), ContextScope::Ordinary)
                };
            return Ok(Self {
                code,
                order,
                runs,
                changes: Vec::new(),
                searched_actions: true,
                searched_history: false,
                requires_attempt: true,
                implementation_lines: None,
                context_scope,
            });
        }
        let order = interleave(code.len(), changes.len(), runs.len());
        let requires_attempt = attempt.is_some_and(|attempt| attempt.required);
        let context_scope = if selected.is_some() {
            ContextScope::SelectedCheckout
        } else if query.is_pinned_corpus() {
            ContextScope::Pinned
        } else {
            ContextScope::Ordinary
        };
        let implementation_lines = implementation_lines.filter(|_| {
            selected.is_none() && !requires_attempt && changes.is_empty() && runs.is_empty()
        });
        Ok(Self {
            code,
            changes,
            runs,
            searched_history: history.is_some(),
            searched_actions: actions.is_some(),
            implementation_lines,
            context_scope,
            requires_attempt,
            order,
        })
    }

    pub(super) fn from_authoritative_readme(
        evidence: &dyn EvidenceStore,
        query: &SearchQuery,
    ) -> Result<Option<Self>, AnswerError> {
        if AttemptRequest::parse(query).is_some_and(|request| request.required) {
            return Ok(None);
        }
        let Some(code) = evidence.authoritative_readme(query)? else {
            return Ok(None);
        };
        let order = (0..code.len()).map(Source::Code).collect();
        Ok(Some(Self {
            code,
            changes: Vec::new(),
            runs: Vec::new(),
            searched_history: false,
            searched_actions: false,
            requires_attempt: false,
            implementation_lines: None,
            context_scope: ContextScope::RootReadme,
            order,
        }))
    }

    pub(super) fn missing_required_attempt(&self) -> bool {
        self.requires_attempt && self.runs.is_empty()
    }

    pub(super) fn current_code_head(&self) -> Option<&Excerpt> {
        if self.requires_attempt {
            return None;
        }
        let head = self.code.first()?;
        let owner = head.repository_id;
        if owner.is_none() && self.context_scope != ContextScope::Pinned {
            return None;
        }
        self.order
            .iter()
            .all(|entry| {
                let Source::Code(index) = entry else {
                    return false;
                };
                let excerpt = &self.code[*index];
                excerpt.repository_id == owner
                    && excerpt.evidence.kind == "current"
                    && excerpt.evidence.tracked_ref == head.evidence.tracked_ref
                    && excerpt.evidence.revision == head.evidence.revision
            })
            .then_some(head)
    }

    /// A constrained comparison can recover an abstention or an imprecise historical
    /// quote. Keep rejected references to other evidence families and dropped IDs rejected.
    pub(super) fn comparison_candidate(&self, count: usize, draft: &Draft) -> Option<&LocatedPair> {
        if self.requires_attempt {
            return None;
        }
        let admitted = &self.order[..count];
        if !draft.citations.iter().all(|r| {
            r.passage
                .checked_sub(1)
                .and_then(|i| admitted.get(i))
                .is_some_and(|s| matches!(s, Source::Change(_)))
        }) {
            return None;
        }
        let index = match draft.citations.first() {
            Some(reference) => reference.passage.checked_sub(1)?,
            None => admitted
                .iter()
                .position(|s| matches!(s, Source::Change(_)))?,
        };
        match admitted[index] {
            Source::Change(i) => Some(&self.changes[i]),
            _ => None,
        }
    }

    pub(super) fn repository_ids(&self, limit: usize) -> Vec<i64> {
        let ids: BTreeSet<_> = self.order[..limit]
            .iter()
            .filter_map(|source| self.repository_id(*source))
            .collect();
        ids.into_iter().collect()
    }

    fn repository_id(&self, source: Source) -> Option<i64> {
        match source {
            Source::Code(i) => self.code[i].repository_id,
            Source::Change(i) => Some(self.changes[i].scope.repository_id),
            Source::Run(i) => Some(self.runs[i].scope.repository_id),
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use crate::application::SearchHit;
    use crate::application::answers::evidence_review::RankedCandidate;
    use crate::application::answers::structure;

    struct Promoted;
    impl EvidenceStore for Promoted {
        fn java_method_passages(&self, _: &SearchQuery) -> Result<Vec<Excerpt>, AnswerError> {
            Ok(vec![excerpt("Feature.java")])
        }

        fn excerpts(
            &self,
            _: &[SearchHit],
            _: Option<&CodeScope>,
        ) -> Result<Vec<Excerpt>, AnswerError> {
            Ok(Vec::new())
        }

        fn following(
            &self,
            _: &[SearchHit],
            _: Option<&CodeScope>,
        ) -> Result<Vec<Excerpt>, AnswerError> {
            Ok(Vec::new())
        }
    }

    fn excerpt(source: &str) -> Excerpt {
        Excerpt {
            evidence: SearchHit {
                source: source.into(),
                revision: "pin".into(),
                kind: "current".into(),
                tracked_ref: Some("refs/heads/main".into()),
                title: source.into(),
                access: "verified",
                location: None,
            },
            text: "original source".into(),
            repository_id: Some(42),
        }
    }

    fn code_sources() -> Sources {
        Sources {
            code: vec![excerpt("Distractor.java"), excerpt("Feature.java")],
            changes: Vec::new(),
            runs: Vec::new(),
            searched_history: false,
            searched_actions: false,
            implementation_lines: None,
            context_scope: ContextScope::Ordinary,
            requires_attempt: false,
            order: vec![Source::Code(0), Source::Code(1)],
        }
    }

    #[test]
    fn exact_method_promotion_preserves_lexical_rank_and_remaining_source_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut sources = code_sources();
        let query = SearchQuery::parse("How does Feature equals work?")?;
        let lexical = vec![
            RankedCandidate::new(&sources.code[0].evidence, 1),
            RankedCandidate::new(&sources.code[1].evidence, 6),
        ];
        assert!(
            structure::enrich(&Promoted, &query, &mut sources.code)?
                .event
                .is_some()
        );
        assert_eq!(sources.code.len(), 2);
        assert_eq!(sources.code[0].evidence.source, "Feature.java");
        assert_eq!(sources.code[1].evidence.source, "Distractor.java");
        let audit = serde_json::to_value(sources.review(&query, lexical, false))?;
        assert_eq!(audit["candidates"][0]["rank"], 1);
        assert_eq!(audit["candidates"][0]["slot"], 2);
        assert_eq!(audit["candidates"][1]["rank"], 6);
        assert_eq!(audit["candidates"][1]["slot"], 1);

        let lexical = vec![RankedCandidate::new(&sources.code[1].evidence, 1)];
        let audit = serde_json::to_value(sources.review(&query, lexical, true))?;
        assert_eq!(audit["searches"][0]["candidateCount"], 1);
        assert_eq!(audit["candidates"][0]["contextAdded"], true);
        assert_eq!(audit["candidates"][0]["slot"], 1);
        assert_eq!(audit["candidates"][0]["text"], sources.code[0].text);
        assert!(audit["candidates"][1].get("contextAdded").is_none());
        Ok(())
    }

    #[test]
    fn only_a_pinned_corpus_admits_homogeneous_code_without_a_repository_id() {
        let mut sources = code_sources();
        for passage in &mut sources.code {
            passage.repository_id = None;
        }
        assert!(sources.current_code_head().is_none());

        sources.context_scope = ContextScope::Pinned;
        assert!(sources.current_code_head().is_some());

        sources.code[1].evidence.revision = "different-pin".into();
        assert!(sources.current_code_head().is_none());
    }
}

#[cfg(test)]
mod readme_authority_tests {
    use super::*;
    use crate::{application::SearchHit, domain::corpus::snapshot::Location};
    use ctxfab_inference::generation::PassagePacking;
    use serde_json::Value;

    struct Readme;
    impl EvidenceStore for Readme {
        fn authoritative_readme(
            &self,
            _: &SearchQuery,
        ) -> Result<Option<Vec<Excerpt>>, AnswerError> {
            Ok(Some(
                [
                    ("closing evidence", 20),
                    ("opening context", 0),
                    ("middle context", 10),
                ]
                .into_iter()
                .map(|(text, start)| Excerpt {
                    evidence: SearchHit {
                        source: "github:81:README.md".into(),
                        revision: "pin".into(),
                        kind: "current".into(),
                        tracked_ref: Some("refs/heads/main".into()),
                        title: "README.md".into(),
                        access: "available",
                        location: Some(Location {
                            path: "README.md".into(),
                            blob: "one".into(),
                            file_url: "url".into(),
                            start_byte: start,
                            end_byte: start + u32::try_from(text.len()).unwrap_or_default(),
                            start_line: start + 1,
                            end_line: start + 1,
                        }),
                    },
                    text: text.into(),
                    repository_id: Some(81),
                })
                .collect(),
            ))
        }
        fn excerpts(
            &self,
            _: &[SearchHit],
            _: Option<&CodeScope>,
        ) -> Result<Vec<Excerpt>, AnswerError> {
            Ok(Vec::new())
        }
        fn following(
            &self,
            _: &[SearchHit],
            _: Option<&CodeScope>,
        ) -> Result<Vec<Excerpt>, AnswerError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn authority_uses_only_readme_and_keeps_relevant_passage_when_compacted()
    -> Result<(), Box<dyn std::error::Error>> {
        let query = SearchQuery::parse("According to the README, what is documented?")?;
        let mut scoped = Sources::from_authoritative_readme(&Readme, &query)?.ok_or("scope")?;
        assert!(!scoped.searched_history && !scoped.searched_actions);
        assert!(matches!(
            scoped.passage_packing(),
            PassagePacking::Compact(3)
        ));
        let full: Value = serde_json::from_str(
            &scoped
                .prompt(&query, "en", 3, false, false)
                .ok_or("full")?
                .text,
        )?;
        assert_eq!(full["passages"][0]["text"], "opening context");
        assert_eq!(full["passages"][1]["text"], "middle context");
        assert_eq!(full["passages"][2]["text"], "closing evidence");
        let short: Value = serde_json::from_str(
            &scoped
                .prompt(&query, "en", 2, false, false)
                .ok_or("compact")?
                .text,
        )?;
        assert_eq!(short["passages"][0]["text"], "opening context");
        assert_eq!(short["passages"][1]["text"], "closing evidence");
        let mut audit = scoped.review(&query, Vec::new(), false);
        assert_eq!(scoped.apply_compaction(2, Some(&mut audit)), 2);
        assert_eq!(scoped.code[1].text, "closing evidence");
        let audit = serde_json::to_value(audit)?;
        assert_eq!(audit["searches"].as_array().map(Vec::len), Some(1));
        assert_eq!(audit["searches"][0]["selection"], "published root README");
        Ok(())
    }
}

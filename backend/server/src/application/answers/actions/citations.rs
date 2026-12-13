use ctxfab_inference::generation::Draft;

use super::{ActionsStore, Observation, RunCitation, Selection};
use crate::application::answers::{
    AnswerError, AnswerPhase, AnswerRequest, Citation, MAX_SOURCES, MIN_QUOTE_BYTES,
};
use crate::application::{
    SearchHit,
    telemetry::{Event, Stage},
};

pub(super) fn verify_with_trace(
    store: &dyn ActionsStore,
    selection: &Selection<'_>,
    evidence: &Observation,
    text: &str,
    draft: &Draft,
    metadata: &AnswerRequest<'_>,
) -> Result<Option<Vec<Citation>>, AnswerError> {
    (metadata.report_phase)(AnswerPhase::Verifying);
    let verification = metadata
        .observer
        .map(|observer| observer.start(Stage::AnswerValidation, metadata.trace));
    let citations = verify(store, selection, evidence, text, draft);
    if let Some(mut verification) = verification {
        if let Ok(citations) = &citations {
            verification.event(if citations.is_some() {
                Event::CitationsVerified
            } else {
                Event::CitationsRejected
            });
        }
        verification.finish(matches!(citations, Ok(Some(_))));
    }
    citations
}

fn verify(
    store: &dyn ActionsStore,
    selection: &Selection<'_>,
    evidence: &Observation,
    text: &str,
    draft: &Draft,
) -> Result<Option<Vec<Citation>>, AnswerError> {
    if draft.answer.trim().is_empty()
        || draft.answer.len() > 2_048
        || draft.citations.is_empty()
        || draft.citations.len() > MAX_SOURCES
    {
        return Ok(None);
    }
    if draft.citations.iter().any(|r| r.passage != 1) {
        return Ok(None);
    }
    let quotes = draft
        .citations
        .iter()
        .map(|r| r.quote.trim())
        .collect::<Vec<_>>();
    reopen_citations(store, selection, evidence, text, &quotes)
}

pub(in crate::application::answers) fn reopen_citations(
    store: &dyn ActionsStore,
    selection: &Selection<'_>,
    evidence: &Observation,
    text: &str,
    references: &[&str],
) -> Result<Option<Vec<Citation>>, AnswerError> {
    let Some(current) = store.run(selection)? else {
        return Ok(None);
    };
    if current.run.id != selection.run_id
        || current.run.attempt != selection.attempt
        || current.repository != evidence.repository
        || current.fields() != text
    {
        return Ok(None);
    }
    let recorded: Vec<_> = text.split('\n').collect();
    let mut quotes = Vec::new();
    for &reference in references {
        let Some(original) = exact_field_block(&recorded, reference, "\n").or_else(|| {
            if reference.contains(['\n', '\r']) {
                return None;
            }
            exact_field_block(&recorded, reference, r"\n")
        }) else {
            return Ok(None);
        };
        for line in original {
            if !quotes.contains(&line) {
                quotes.push(line);
            }
        }
        if quotes.len() > MAX_SOURCES {
            return Ok(None);
        }
    }
    Ok(Some(
        quotes
            .into_iter()
            .map(|quote| citation(selection, &current, quote))
            .collect(),
    ))
}

/// Reopen each complete field in recorded order, allowing omitted fields.
fn exact_field_block<'b>(
    recorded: &[&'b str],
    reference: &str,
    separator: &str,
) -> Option<Vec<&'b str>> {
    let lines: Vec<_> = reference.split(separator).take(MAX_SOURCES + 1).collect();
    if lines.len() > MAX_SOURCES || lines.iter().any(|line| line.len() < MIN_QUOTE_BYTES) {
        return None;
    }
    let mut remaining = recorded.iter().copied();
    lines
        .into_iter()
        .map(|line| remaining.find(|field| *field == line))
        .collect()
}

pub(in crate::application::answers) fn citation(
    selection: &Selection<'_>,
    evidence: &Observation,
    quote: &str,
) -> Citation {
    let run = &evidence.run;
    let repository = &evidence.repository;
    let repo_id = selection.scope.repository_id;
    Citation {
        evidence: SearchHit {
            source: format!("github:{repo_id}:actions:{}:{}", run.id, run.attempt),
            revision: format!("run-{}-attempt-{}", run.id, run.attempt),
            kind: "workflow".into(),
            tracked_ref: None,
            title: format!("Workflow run {} · Attempt {}", run.id, run.attempt),
            access: if evidence.retained {
                "retained"
            } else {
                "available"
            },
            location: None,
        },
        quote: quote.into(),
        line_url: None,
        comparison: None,
        graph: None,
        workflow_run: Some(RunCitation {
            repository_id: repo_id,
            workflow_id: run.workflow_id,
            run_id: run.id,
            attempt: run.attempt,
            run_url: format!(
                "https://github.com/{repository}/actions/runs/{}/attempts/{}",
                run.id, run.attempt
            ),
            reported_head: run.head_sha.clone(),
            commit_provenance: run.commit_provenance.clone(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{AttemptTarget, LocatedRun, Run, SearchQuery};
    use ctxfab_inference::generation::Reference;

    use super::{ActionsStore, AnswerError, Draft, Observation, Selection, verify};

    fn observation(conclusion: &str) -> Observation {
        Observation {
            retained: false,
            workflow_name: None,
            workflow_path: None,
            repository: "owner/repo".into(),
            run: Run {
                id: 789,
                attempt: 3,
                workflow_id: 101,
                event: "push".into(),
                head_sha: "a".repeat(40),
                head_branch: Some("main".into()),
                head_repository_id: Some(41),
                commit_provenance: "verifiedRepositoryCommit".into(),
                created_at: "2026-11-20T10:00:00Z".into(),
                updated_at: "2026-11-20T10:00:10Z".into(),
                status: "completed".into(),
                conclusion: Some(conclusion.into()),
            },
        }
    }

    struct Store(Observation);

    impl Store {
        fn with_conclusion(conclusion: &str) -> Self {
            Self(observation(conclusion))
        }
    }

    impl ActionsStore for Store {
        fn latest(
            &self,
            _: Option<&crate::application::CodeScope>,
            _: Option<&str>,
        ) -> Result<Option<LocatedRun>, AnswerError> {
            Ok(None)
        }

        fn discover(
            &self,
            _: &SearchQuery,
            _: Option<&AttemptTarget>,
        ) -> Result<Vec<LocatedRun>, AnswerError> {
            Ok(Vec::new())
        }

        fn run(&self, selection: &Selection<'_>) -> Result<Option<Observation>, AnswerError> {
            assert_eq!(
                (
                    selection.scope.repository_id,
                    selection.run_id,
                    selection.attempt
                ),
                (41, 789, 3)
            );
            Ok(Some(Observation {
                retained: self.0.retained,
                repository: self.0.repository.clone(),
                run: self.0.run.clone(),
                workflow_name: self.0.workflow_name.clone(),
                workflow_path: self.0.workflow_path.clone(),
            }))
        }
    }

    #[test]
    fn actions_citations_reopen_the_selected_attempt_and_reject_changed_or_invented_fields()
    -> Result<(), Box<dyn std::error::Error>> {
        let query =
            SearchQuery::parse_scoped("What was the conclusion?", Some(41), Some("main".into()))?;
        let selection = Selection::parse(&query, Some(789), Some(3))?;
        let evidence = observation("cancelled");
        let text = evidence.fields();
        let mut draft = Draft {
            answer: "The attempt was cancelled.".into(),
            citations: vec![Reference {
                byte_span: None,
                passage: 1,
                quote: "Conclusion: cancelled".into(),
            }],
        };
        let citations = verify(
            &Store::with_conclusion("cancelled"),
            &selection,
            &evidence,
            &text,
            &draft,
        )?
        .ok_or("expected a stable citation")?;
        assert_eq!(citations[0].quote, "Conclusion: cancelled");
        assert_eq!(
            citations[0]
                .workflow_run
                .as_ref()
                .ok_or("expected an attempt locator")?
                .run_url,
            "https://github.com/owner/repo/actions/runs/789/attempts/3"
        );
        assert!(
            verify(
                &Store::with_conclusion("success"),
                &selection,
                &evidence,
                &text,
                &draft
            )?
            .is_none()
        );
        draft.citations[0].quote = "Conclusion: failure".into();
        assert!(
            verify(
                &Store::with_conclusion("cancelled"),
                &selection,
                &evidence,
                &text,
                &draft
            )?
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn consecutive_actions_fields_reopen_as_individual_exact_citations()
    -> Result<(), Box<dyn std::error::Error>> {
        let query =
            SearchQuery::parse_scoped("What triggered the run?", Some(41), Some("main".into()))?;
        let selection = Selection::parse(&query, Some(789), Some(3))?;
        let evidence = observation("success");
        let text = evidence.fields();
        let draft = |quote: &str| Draft {
            answer: "A push triggered the run and it succeeded.".into(),
            citations: vec![Reference {
                byte_span: None,
                passage: 1,
                quote: quote.into(),
            }],
        };
        let check = |draft: &Draft| {
            verify(
                &Store::with_conclusion("success"),
                &selection,
                &evidence,
                &text,
                draft,
            )
        };
        let exact = draft("Event: push\nStatus: completed\nConclusion: success");
        let citations = check(&exact)?.ok_or("consecutive recorded fields")?;
        assert_eq!(
            citations
                .iter()
                .map(|citation| citation.quote.as_str())
                .collect::<Vec<_>>(),
            ["Event: push", "Status: completed", "Conclusion: success"],
        );
        assert!(
            citations.iter().all(
                |citation| citation.workflow_run.as_ref().is_some_and(|run| {
                    run.run_url == "https://github.com/owner/repo/actions/runs/789/attempts/3"
                })
            )
        );
        for quote in [
            "Conclusion: success\nEvent: push",
            "Event: push Status: completed",
            "Event: push\nStatus: completed\nConclusion: failure",
            "A push triggered this attempt.\nStatus: completed",
            "Event: push\nObserved workflow path: .github/workflows/ci.yml",
        ] {
            assert!(check(&draft(quote))?.is_none());
        }
        let escaped = draft(r"Event: push\nStatus: completed\nConclusion: success");
        let repaired = check(&escaped)?.ok_or("escaped separators in recorded fields")?;
        assert_eq!(
            repaired
                .iter()
                .map(|citation| citation.quote.as_str())
                .collect::<Vec<_>>(),
            ["Event: push", "Status: completed", "Conclusion: success"],
        );
        for separator in ["\n", r"\n"] {
            let grouped = format!("Event: push{separator}Conclusion: success");
            let proof = check(&draft(&grouped))?.ok_or("separated recorded fields")?;
            assert_eq!(
                proof.iter().map(|c| c.quote.as_str()).collect::<Vec<_>>(),
                ["Event: push", "Conclusion: success"]
            );
        }
        let mut too_many = exact;
        too_many.citations.push(Reference {
            byte_span: None,
            passage: 1,
            quote: "Workflow ID: 101\nRun ID: 789\nAttempt: 3".into(),
        });
        assert!(check(&too_many)?.is_none());
        let mut other = evidence;
        other.run.attempt = 8;
        let fabricated = draft("Attempt: 8\nEvent: push");
        assert!(
            verify(
                &Store::with_conclusion("success"),
                &selection,
                &other,
                &other.fields(),
                &fabricated
            )?
            .is_none()
        );
        Ok(())
    }

    #[test]
    fn reported_head_citations_keep_the_observed_values_and_reopen_the_attempt()
    -> Result<(), Box<dyn std::error::Error>> {
        let query = SearchQuery::parse_scoped(
            "What head did GitHub report?",
            Some(41),
            Some("main".into()),
        )?;
        let selection = Selection::parse(&query, Some(789), Some(3))?;
        let fork_observation = || {
            let mut observed = observation("success");
            observed.run.head_branch = Some("topic/fork-head".into());
            observed.run.head_repository_id = Some(99);
            observed.run.commit_provenance = "forkOrUnknownReportedHead".into();
            observed.workflow_name = Some("CI".into());
            observed.workflow_path = Some(".github/workflows/ci.yml".into());
            observed
        };
        let evidence = fork_observation();
        let text = evidence.fields();
        let draft = Draft {
            answer: "GitHub reported topic/fork-head from repository 99.".into(),
            citations: vec![Reference {
                byte_span: None,
                passage: 1,
                quote: "Reported head branch: topic/fork-head\nReported head repository ID: 99"
                    .into(),
            }],
        };
        let citations = verify(
            &Store(fork_observation()),
            &selection,
            &evidence,
            &text,
            &draft,
        )?
        .ok_or("expected same-attempt head evidence")?;
        assert_eq!(
            citations
                .iter()
                .map(|citation| citation.quote.as_str())
                .collect::<Vec<_>>(),
            [
                "Reported head branch: topic/fork-head",
                "Reported head repository ID: 99"
            ],
        );
        for citation in citations {
            let run = citation.workflow_run.ok_or("attempt provenance")?;
            assert_eq!(run.repository_id, 41);
            assert_eq!(
                run.run_url,
                "https://github.com/owner/repo/actions/runs/789/attempts/3"
            );
            assert_eq!(run.commit_provenance, "forkOrUnknownReportedHead");
        }
        assert!(text.ends_with(
            "Observed workflow path: .github/workflows/ci.yml\nReported head branch: topic/fork-head\nReported head repository ID: 99",
        ));
        let mut updated = fork_observation();
        updated.run.head_repository_id = Some(98);
        assert!(verify(&Store(updated), &selection, &evidence, &text, &draft)?.is_none());
        let mut updated = fork_observation();
        updated.run.head_branch = Some("topic/updated".into());
        assert!(verify(&Store(updated), &selection, &evidence, &text, &draft)?.is_none());
        Ok(())
    }

    #[test]
    fn absent_reported_head_fields_supply_neither_a_value_nor_a_configured_fallback()
    -> Result<(), Box<dyn std::error::Error>> {
        let query = SearchQuery::parse_scoped(
            "What head did GitHub report?",
            Some(41),
            Some("main".into()),
        )?;
        let selection = Selection::parse(&query, Some(789), Some(3))?;
        let without_head = || {
            let mut observed = observation("success");
            observed.run.head_branch = None;
            observed.run.head_repository_id = None;
            observed.run.commit_provenance = "forkOrUnknownReportedHead".into();
            observed
        };
        let evidence = without_head();
        let text = evidence.fields();
        assert!(!text.contains("Reported head branch:"));
        assert!(!text.contains("Reported head repository ID:"));
        for quote in [
            "Reported head branch: main",
            "Reported head repository ID: 41",
        ] {
            let draft = Draft {
                answer: "The head matches the configured repository.".into(),
                citations: vec![Reference {
                    byte_span: None,
                    passage: 1,
                    quote: quote.into(),
                }],
            };
            assert!(
                verify(&Store(without_head()), &selection, &evidence, &text, &draft)?.is_none()
            );
        }
        Ok(())
    }
}

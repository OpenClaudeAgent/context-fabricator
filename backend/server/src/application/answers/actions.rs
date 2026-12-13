//! Evidence from a single recorded Actions run attempt.

use ctxfab_inference::generation::{GenerationAttempt, Request};
use serde::Serialize;
use serde_json::json;

use super::evidence_review::{Candidate, EvidenceReview, Pipeline, Source};
use super::{
    Answer, AnswerError, AnswerMode, AnswerPhase, AnswerRequest, Answers, GenerationEvidence,
    ModelContext, observe_generation,
};
use crate::application::{
    CodeScope, Failure, SearchQuery,
    telemetry::{Event, Observer, RetrievalCounts, Stage, TraceLink},
};
use crate::domain::github::actions::Run;

mod citations;
use citations::verify_with_trace;
pub(super) use citations::{citation, reopen_citations};

pub use super::actions_scope::AttemptTarget;

pub struct Selection<'a> {
    pub scope: &'a CodeScope,
    pub run_id: i64,
    pub attempt: u32,
}

impl<'a> Selection<'a> {
    /// # Errors
    /// Requires a repository, branch, positive run ID and positive attempt number.
    pub fn parse(
        query: &'a SearchQuery,
        run_id: Option<i64>,
        attempt: Option<u32>,
    ) -> Result<Self, Failure> {
        Ok(Self {
            scope: query.scope().ok_or(Failure::InvalidActionsScope)?,
            run_id: run_id
                .filter(|id| *id > 0)
                .ok_or(Failure::InvalidActionsScope)?,
            attempt: attempt
                .filter(|number| *number > 0)
                .ok_or(Failure::InvalidActionsScope)?,
        })
    }
}

pub struct Observation {
    pub retained: bool,
    pub repository: String,
    pub run: Run,
    pub workflow_name: Option<String>,
    pub workflow_path: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum CheckoutField {
    HeadBranch,
    Event,
}

impl CheckoutField {
    pub(super) fn value(self, run: &Run) -> Option<&str> {
        match self {
            Self::HeadBranch => run.head_branch.as_deref(),
            Self::Event => Some(&run.event),
        }
    }

    pub(super) fn line(self, run: &Run) -> Option<String> {
        let value = self.value(run)?;
        let label = match self {
            Self::HeadBranch => "Reported head branch",
            Self::Event => "Event",
        };
        Some(format!("{label}: {value}"))
    }
}

impl Observation {
    pub(super) fn review_candidate(&self) -> Candidate {
        let mut candidate = Candidate::new(
            Source::GitHubActions,
            format!(
                "{} · run {} · attempt {}",
                self.repository, self.run.id, self.run.attempt
            ),
            Some(self.run.head_sha.clone()),
        );
        candidate.preview(&self.fields());
        candidate
    }

    pub(crate) fn fields(&self) -> String {
        let mut text = render(&self.run);
        if let Some(name) = &self.workflow_name {
            text.push_str("\nObserved workflow name: ");
            text.push_str(name);
        }
        if let Some(path) = &self.workflow_path {
            text.push_str("\nObserved workflow path: ");
            text.push_str(path);
        }
        if let Some(line) = CheckoutField::HeadBranch.line(&self.run) {
            text.push('\n');
            text.push_str(&line);
        }
        if let Some(repository) = self.run.head_repository_id {
            text.push_str("\nReported head repository ID: ");
            text.push_str(&repository.to_string());
        }
        text
    }
}

pub struct LocatedRun {
    pub scope: CodeScope,
    pub observation: Observation,
}

impl LocatedRun {
    pub(super) fn selection(&self) -> Selection<'_> {
        Selection {
            scope: &self.scope,
            run_id: self.observation.run.id,
            attempt: self.observation.run.attempt,
        }
    }
}

pub trait ActionsStore: Send + Sync {
    /// Find the latest recorded run by creation time in one unambiguously identified scope.
    ///
    /// # Errors
    /// Returns a storage error if the snapshot cannot be read.
    fn latest(
        &self,
        scope: Option<&CodeScope>,
        repository: Option<&str>,
    ) -> Result<Option<LocatedRun>, AnswerError>;

    /// Find matching recorded attempts in local snapshots.
    ///
    /// # Errors
    /// Returns a storage error when a snapshot cannot be read.
    fn discover(
        &self,
        query: &SearchQuery,
        target: Option<&AttemptTarget>,
    ) -> Result<Vec<LocatedRun>, AnswerError>;

    /// Reopen the exact recorded run and attempt in the selected repository and branch.
    ///
    /// # Errors
    /// Returns a storage error if the observation cannot be read coherently.
    fn run(&self, selection: &Selection<'_>) -> Result<Option<Observation>, AnswerError>;
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCitation {
    repository_id: i64,
    workflow_id: i64,
    run_id: i64,
    attempt: u32,
    run_url: String,
    reported_head: String,
    commit_provenance: String,
}

impl Answers {
    /// # Errors
    /// Returns a typed failure if the local store or inference worker cannot complete.
    pub fn ask_actions(
        &self,
        query: &SearchQuery,
        selection: &Selection<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let request = self.begin_answer(metadata)?;
        let result = if super::actions_capability::needs_job_observation(query, true) {
            Ok(Answer::withheld(
                &request,
                AnswerMode::Selected,
                None,
                Vec::new(),
            ))
        } else {
            self.actions_answer(query, selection, &request, metadata)
        };
        request.finish()?;
        result
    }

    fn actions_answer(
        &self,
        query: &SearchQuery,
        selection: &Selection<'_>,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let (observer, trace) = (metadata.observer, metadata.trace);
        let actions = self.actions.as_deref().ok_or(AnswerError::Storage)?;
        let evidence = find_attempt(actions, selection, observer, trace)?;
        let mut answer = Answer::withheld(
            request,
            AnswerMode::Selected,
            request.captures_context().then(|| {
                attempt_review(
                    query,
                    selection,
                    evidence.as_ref(),
                    metadata.inspect_pipeline,
                )
            }),
            Vec::new(),
        );
        let Some(evidence) = evidence else {
            return Ok(answer);
        };

        if checkout_question(query) {
            return self.selected_checkout(query, selection, &evidence, request, metadata, answer);
        }
        let text = evidence.fields();
        let language = self
            .repository
            .settings()
            .map_err(|_| AnswerError::Storage)?
            .preferred_answer_language();
        (metadata.report_phase)(AnswerPhase::Generating);
        let generated = observe_generation(
            observer,
            trace,
            GenerationEvidence::WorkflowAttempt,
            |record| {
                request.generate(1, false, record, |_| {
                    json!({
                        "question": query.original(),
                        "answerLanguage": super::answer_language(language),
                        "evidenceFamily": "githubActions",
                        "passages": [{"id": 1, "kind": "workflow", "text": text}],
                    })
                    .to_string()
                    .replace('<', "\\u003c")
                    .replace('>', "\\u003e")
                })
            },
        )?;
        let result = match generated {
            GenerationAttempt::Completed(result) => result,
            GenerationAttempt::WithoutDraft(stop) => return Ok(answer.stopped(stop)),
        };
        let draft = result.draft;
        if let Some(capture) = answer
            .evidence_review
            .as_mut()
            .and_then(|review| review.pipeline.as_mut())
        {
            answer.model_context =
                ModelContext::from_completion(result.completion_prompt.as_deref());
            capture
                .completion_input
                .clone_from(&result.completion_prompt);
            capture.draft = Some(draft.clone());
        }
        if let Some(citations) =
            verify_with_trace(actions, selection, &evidence, &text, &draft, metadata)?
        {
            answer.outcome = "answered";
            answer.text = Some(draft.answer.trim().to_owned());
            answer.citations = citations;
            if let Some(review) = answer
                .evidence_review
                .as_mut()
                .filter(|review| review.capturing())
            {
                review.verified(result.evidence_count, &draft);
            } else {
                answer.evidence_review = None;
            }
            answer.model_context =
                ModelContext::from_completion(result.completion_prompt.as_deref());
            answer
                .evidence_repository_ids
                .push(selection.scope.repository_id);
        } else if let Some(review) = &mut answer.evidence_review {
            review.unverified(
                result.evidence_count,
                &draft.citations.iter().map(|citation| citation.passage),
            );
        }
        Ok(answer)
    }
    fn selected_checkout(
        &self,
        query: &SearchQuery,
        selection: &Selection<'_>,
        observation: &Observation,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
        withheld: Answer,
    ) -> Result<Answer, AnswerError> {
        let run = &observation.run;
        if run.commit_provenance != "verifiedRepositoryCommit"
            || run.head_repository_id != Some(selection.scope.repository_id)
        {
            return Ok(withheld);
        }
        let mut candidate = self.answer(query, request, metadata, Some(selection))?;
        if candidate.outcome == "insufficientEvidence" {
            return Ok(candidate);
        }
        let mut has_checkout = false;
        for citation in &candidate.citations {
            if let Some(workflow) = &citation.workflow_run {
                if workflow.run_id != selection.run_id
                    || workflow.attempt != selection.attempt
                    || workflow.reported_head != run.head_sha
                {
                    return Ok(withheld);
                }
            } else {
                if !citation
                    .evidence
                    .source
                    .starts_with(&format!("github:{}:", selection.scope.repository_id))
                    || !citation.comparison.as_ref().map_or_else(
                        || citation.evidence.revision == run.head_sha,
                        |c| c.child == run.head_sha,
                    )
                {
                    return Ok(withheld);
                }
                has_checkout = true;
            }
        }
        if !has_checkout {
            return Ok(withheld);
        }
        let fields = observation.fields();
        let Some(head) = fields
            .lines()
            .find(|l| l.starts_with("Reported head commit: "))
        else {
            return Ok(withheld);
        };
        let store = self.actions.as_deref().ok_or(AnswerError::Storage)?;
        let Some(head_proof) = reopen_citations(store, selection, observation, &fields, &[head])?
        else {
            return Ok(withheld);
        };
        if !candidate
            .citations
            .iter()
            .any(|c| c.quote == head && c.workflow_run.is_some())
        {
            candidate.citations.extend(head_proof);
        }
        if query.original().to_lowercase().contains("which head")
            && let Some(text) = candidate.text.as_mut()
            && !text.contains(run.head_sha.get(..12).unwrap_or(&run.head_sha))
        {
            text.push_str(" (");
            text.push_str(&run.head_sha);
            text.push(')');
        }
        Ok(candidate)
    }
}

fn attempt_review(
    query: &SearchQuery,
    selection: &Selection<'_>,
    evidence: Option<&Observation>,
    inspect_pipeline: bool,
) -> EvidenceReview {
    let mut review = EvidenceReview::new(query);
    review.search(
        Source::GitHubActions,
        usize::from(evidence.is_some()),
        Some(format!(
            "Run {} · attempt {}",
            selection.run_id, selection.attempt
        )),
    );
    if let Some(evidence) = evidence {
        let mut candidate = evidence.review_candidate();
        candidate.propose(1);
        review.add(candidate);
    }
    review.pipeline = inspect_pipeline.then(Pipeline::default);
    review
}

fn checkout_question(query: &SearchQuery) -> bool {
    let text = query.original().to_lowercase();
    [
        "checkout",
        "tested revision",
        "commit it tested",
        "in the revision",
        "in that revision",
    ]
    .iter()
    .any(|phrase| text.contains(phrase))
}

fn find_attempt(
    actions: &dyn ActionsStore,
    selection: &Selection<'_>,
    observer: Option<&dyn Observer>,
    trace: Option<TraceLink>,
) -> Result<Option<Observation>, AnswerError> {
    let lookup = observer.map(|observer| observer.start(Stage::AnswerRetrieval, trace));
    let evidence = actions.run(selection);
    if let Some(mut lookup) = lookup {
        lookup.event(Event::ActionsAttemptSelected);
        if let Ok(evidence) = &evidence {
            let count = u16::from(evidence.is_some());
            lookup.retrieval_counts(RetrievalCounts {
                passage_candidates: None,
                history_pairs: None,
                workflow_attempts: Some(count),
                proposed_sources: count,
            });
            if evidence.is_none() {
                lookup.event(Event::NoEvidence);
            }
        }
        lookup.finish(evidence.is_ok());
    }
    evidence
}

pub(crate) fn render(run: &Run) -> String {
    format!(
        "Workflow ID: {}\nRun ID: {}\nAttempt: {}\nEvent: {}\nStatus: {}\nConclusion: {}\n\
         Created: {}\nUpdated: {}\nReported head commit: {}\nHead provenance: {}",
        run.workflow_id,
        run.id,
        run.attempt,
        run.event,
        run.status,
        run.conclusion.as_deref().unwrap_or("not recorded"),
        run.created_at,
        run.updated_at,
        run.head_sha,
        run.commit_provenance,
    )
}

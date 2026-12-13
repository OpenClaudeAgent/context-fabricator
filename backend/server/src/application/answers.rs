use std::sync::Arc;

use ctxfab_inference::generation::{
    Draft, Generation, GenerationAttempt, GenerationError, GenerationStop, Models, Request,
};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;
use whichlang::Lang;

use super::{
    AnswerLanguage, CodeScope, SearchHit, SearchQuery,
    ports::Repository,
    retrieval::{Mode, Retrieval},
    telemetry::{Event, GenerationContext, GenerationEvidence, Observer, Stage, TraceLink},
};
use code_quotes::VerifiedQuote;
pub use evidence_review::EvidenceReview;
pub(crate) use evidence_review::InspectionFailure;
use evidence_review::{ProofAttempt, ProofTrace, Publication};
pub use model_context::ModelContext;

const MAX_SOURCES: usize = 5;
const MIN_QUOTE_BYTES: usize = 8;

pub mod actions;
mod actions_capability;
mod actions_scope;
pub(crate) mod active;
pub mod benchmark;
mod checkout;
mod citation_validation;
mod code_quotes;
mod context;
mod evidence_policy;
mod evidence_review;
mod evidence_store;
mod finding_review;
mod python_definition;
pub use evidence_store::{EvidenceStore, Excerpt, JavaEvidence};
mod graph_context;
pub use graph_context::EdgeScope;
pub mod history;
mod java_doc_quotes;
mod latest_workflow;
mod linked;
mod markdown_quotes;
mod mixed;
mod model_context;
mod proof;
mod quantities;
mod rag;
pub use rag::select_code_passages;
pub(crate) mod readiness;
mod rust_syntax;
mod structure;
mod submission;

pub use submission::Submission;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AnswerError {
    #[error("Evidence storage is unavailable.")]
    Storage,
    #[error(transparent)]
    Generation(#[from] GenerationError),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    pub evidence: SearchHit,
    pub quote: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<history::ComparisonCitation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_run: Option<actions::RunCitation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<GraphCitation>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphCitation {
    pub root: String,
    pub profile: String,
    pub hit: crate::application::github::graph::Hit,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerMode {
    Bm25,
    Semantic,
    Hybrid,
    Selected,
}

impl From<Mode> for AnswerMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Bm25 => Self::Bm25,
            Mode::Semantic => Self::Semantic,
            Mode::Hybrid => Self::Hybrid,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub outcome: &'static str,
    pub model: String,
    pub mode: AnswerMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub citations: Vec<Citation>,
    pub evidence_repository_ids: Vec<i64>,
    #[serde(skip)]
    pub model_context: Option<ModelContext>,
    #[serde(skip)]
    pub evidence_review: Option<EvidenceReview>,
    #[serde(skip)]
    pub(crate) journal_repository_ids: Vec<i64>,
}

#[derive(Clone)]
pub struct Answers {
    repository: Arc<dyn Repository>,
    evidence: Arc<dyn EvidenceStore>,
    retrieval: Option<Arc<Retrieval>>,
    history: Option<Arc<dyn history::HistoryStore>>,
    actions: Option<Arc<dyn actions::ActionsStore>>,
    generation: Arc<Generation>,
}

impl Answer {
    fn withheld(
        request: &Request<'_>,
        mode: AnswerMode,
        evidence_review: Option<EvidenceReview>,
        journal_repository_ids: Vec<i64>,
    ) -> Self {
        Self {
            outcome: "insufficientEvidence",
            model: request.model().into(),
            mode,
            text: None,
            citations: Vec::new(),
            evidence_repository_ids: Vec::new(),
            model_context: None,
            evidence_review,
            journal_repository_ids,
        }
    }

    fn passage_stopped(mut self, stop: GenerationStop) -> Self {
        if let Some(capture) = self
            .evidence_review
            .as_mut()
            .and_then(EvidenceReview::capture_pipeline)
        {
            capture.proof = Some(ProofTrace {
                initial: ProofAttempt::stopped(stop.into()),
                repair: None,
                publication: Publication::Withheld,
            });
        }
        self.stopped(stop)
    }

    fn stopped(mut self, stop: GenerationStop) -> Self {
        if let Some(review) = &mut self.evidence_review {
            review.stopped(stop);
        }
        self
    }
}

pub struct AnswerRequest<'a> {
    pub id: Option<Uuid>,
    pub observer: Option<&'a dyn Observer>,
    pub trace: Option<TraceLink>,
    pub include_model_context: bool,
    pub inspect_pipeline: bool,
    pub review_evidence: bool,
    pub record_model: &'a dyn Fn(&str),
    pub report_phase: &'a dyn Fn(AnswerPhase),
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AnswerPhase {
    Preparing,
    Searching,
    Generating,
    Verifying,
}

impl Answers {
    #[must_use]
    pub fn new(
        repository: Arc<dyn Repository>,
        evidence: Arc<dyn EvidenceStore>,
        retrieval: Option<Arc<Retrieval>>,
        generation: Arc<Generation>,
    ) -> Self {
        Self {
            repository,
            evidence,
            retrieval,
            history: None,
            actions: None,
            generation,
        }
    }

    #[must_use]
    pub fn with_history(mut self, history: Arc<dyn history::HistoryStore>) -> Self {
        self.history = Some(history);
        self
    }

    #[must_use]
    pub fn with_actions(mut self, actions: Arc<dyn actions::ActionsStore>) -> Self {
        self.actions = Some(actions);
        self
    }

    /// # Errors
    /// Returns a typed error if evidence or local generation is unavailable.
    pub fn ask(
        &self,
        query: &SearchQuery,
        metadata: &AnswerRequest<'_>,
    ) -> Result<Answer, AnswerError> {
        let request = self.begin_answer(metadata)?;
        let result = if actions_capability::needs_job_observation(query, false) {
            Ok(Answer::withheld(
                &request,
                AnswerMode::Selected,
                None,
                Vec::new(),
            ))
        } else {
            self.answer(query, &request, metadata, None)
        };
        request.finish()?;
        result
    }

    fn begin_answer(&self, metadata: &AnswerRequest<'_>) -> Result<Request<'_>, GenerationError> {
        let request = self.generation.begin(metadata.id)?;
        (metadata.record_model)(request.model());
        (metadata.report_phase)(AnswerPhase::Searching);
        Ok(request
            .with_context_capture(metadata.include_model_context)
            .with_line_citation_policy(&evidence_policy::EvidencePolicy))
    }

    /// # Errors
    /// Returns an error if generation state is unavailable.
    pub fn models(&self) -> Result<Models, GenerationError> {
        self.generation.models()
    }

    /// # Errors
    /// Returns an error if the requested profile cannot be activated.
    pub fn select_model(&self, profile: &str) -> Result<Models, GenerationError> {
        self.generation.select(profile)
    }

    /// # Errors
    /// Returns an error when setup cannot warm or commit the selected profile.
    pub fn select_setup_model(
        &self,
        profile: &str,
        commit: impl FnOnce(&str, &str) -> Result<(), ctxfab_inference::generation::SelectionStoreError>,
    ) -> Result<Models, GenerationError> {
        self.generation.select_with_commit(profile, commit)
    }

    /// # Errors
    /// Returns an error if the request ID no longer belongs to the active job.
    pub fn cancel(&self, id: Uuid) -> Result<(), GenerationError> {
        self.generation.cancel(id)
    }

    fn answer(
        &self,
        query: &SearchQuery,
        request: &Request<'_>,
        metadata: &AnswerRequest<'_>,
        selected: Option<&actions::Selection<'_>>,
    ) -> Result<Answer, AnswerError> {
        if let Some(answer) = self.answer_latest_workflow(query, request, metadata)? {
            return Ok(answer);
        }
        let detected = query
            .can_reformulate()
            .then(|| whichlang::detect_language(query.original()));
        if let Some(withheld) = self.withhold_missing_application(query, request, metadata)? {
            return Ok(withheld);
        }
        if let Some(answer) = self.answer_scoped_edge(query, request, metadata, detected)? {
            return Ok(answer);
        }
        if graph_context::asks_call_resolution(query.original()) {
            return self.answer_graph_call(query, request, detected);
        }
        self.answer_passages(query, request, metadata, detected, selected)
    }

    fn response_language(
        &self,
        detected: Option<Lang>,
    ) -> Result<(AnswerLanguage, &'static str), AnswerError> {
        let configured = self
            .repository
            .settings()
            .map_err(|_| AnswerError::Storage)?
            .preferred_answer_language();
        let language = configured.resolve(detected);
        Ok((language, answer_language(language)))
    }
}

fn observe_generation<T>(
    observer: Option<&dyn Observer>,
    trace: Option<TraceLink>,
    kind: GenerationEvidence,
    generate: impl FnOnce(
        &mut dyn FnMut(ctxfab_inference::generation::ContextBudget),
    ) -> Result<GenerationAttempt<T>, GenerationError>,
) -> Result<GenerationAttempt<T>, AnswerError> {
    let generation = observer.map(|observer| observer.start(Stage::AnswerGeneration, trace));
    let mut budget = None;
    let draft = generate(&mut |context| budget = Some(context));
    if let Some(mut generation) = generation {
        if let Some(budget) = budget {
            generation.context_budget(&GenerationContext { kind, budget });
        }
        let (event, success) = match &draft {
            Ok(GenerationAttempt::Completed(result)) => {
                if let Some(timing) = result.timing {
                    generation.generation_timing(timing);
                }
                (
                    budget
                        .is_some_and(|budget| budget.admitted < budget.proposed)
                        .then_some(Event::GenerationContextLimit),
                    true,
                )
            }
            Ok(GenerationAttempt::WithoutDraft(GenerationStop::ContextLimit)) => {
                (Some(Event::GenerationContextLimit), false)
            }
            Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline))
            | Err(GenerationError::Deadline) => (Some(Event::GenerationDeadline), false),
            Ok(GenerationAttempt::WithoutDraft(GenerationStop::WorkerUnavailable))
            | Err(GenerationError::Runtime) => (Some(Event::GenerationWorkerUnavailable), false),
            Ok(GenerationAttempt::WithoutDraft(GenerationStop::InvalidOutput))
            | Err(GenerationError::Output) => (Some(Event::GenerationInvalidOutput), false),
            Err(GenerationError::Busy) => (Some(Event::GenerationWorkerBusy), false),
            Err(GenerationError::Cancelled) => (Some(Event::GenerationCancelled), false),
            Err(_) => (None, false),
        };
        if let Some(event) = event {
            generation.event(event);
        }
        generation.finish(success);
    }
    Ok(draft?)
}

const fn answer_language(language: AnswerLanguage) -> &'static str {
    language.instruction()
}

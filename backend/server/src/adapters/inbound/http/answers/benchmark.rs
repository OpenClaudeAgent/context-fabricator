use axum::{
    Extension, Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use uuid::Uuid;

use super::{
    AnswerRequest, Api, Event, Observer, RequestTrace, SearchQuery, failure, generation_missing,
    present_answer, problem,
};
use crate::{
    application::{
        Failure,
        answers::benchmark::{
            BenchmarkError, BenchmarkReference as Reference,
            actions::Key as ActionKey,
            corpora::{LoadError, ReservationError},
            documents::Document,
            preparation::{EmbeddingError, embed_batch},
            submission::{Corpus, SearchMode, SourceError},
        },
        retrieval::RetrievalError,
    },
    domain::{corpus::snapshot::SnapshotError, github::Error as GitHubError},
};

pub(super) mod action_downloads;
pub(super) mod actions;
pub(in crate::adapters::inbound::http) mod preparation;

use super::super::retrieval::retrieval_rejection;
pub(super) const MAX_REQUEST_BYTES: usize = 3 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Input {
    query: String,
    request_id: Option<Uuid>,
    documents: Option<Vec<Document>>,
    reference: Option<Reference>,
    action: Option<ActionKey>,
    #[serde(default)]
    retrieval: SearchMode,
}

pub(super) async fn load(
    State(api): State<Api>,
    input: Result<Json<Reference>, JsonRejection>,
) -> Response {
    let Ok(Json(reference)) = input else {
        return invalid_reference();
    };
    match api
        .benchmark_storage
        .load(reference, api.github.as_deref())
        .await
    {
        Ok(info) => Json(info).into_response(),
        Err(LoadError::InvalidReference) => invalid_reference(),
        Err(LoadError::Capacity(limit)) => problem(
            StatusCode::CONFLICT,
            "benchmark_corpus_capacity",
            format!("{limit} test corpora are loaded. Deactivate a corpus before loading another."),
            None,
        ),
        Err(LoadError::Source(error)) => load_failed(error),
    }
}

pub(super) async fn list(State(api): State<Api>) -> Response {
    match api.benchmark_storage.list().await {
        Ok(entries) => Json(entries).into_response(),
        Err(error) => load_failed(error),
    }
}

pub(super) async fn unload(
    State(api): State<Api>,
    input: Result<Json<Reference>, JsonRejection>,
) -> Response {
    let Ok(Json(reference)) = input else {
        return invalid_reference();
    };
    if reference.name().is_none() {
        return invalid_reference();
    }
    match api.benchmark_storage.deactivate(&reference).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => reservation_rejection(error),
    }
}

pub(super) async fn embed(
    State(api): State<Api>,
    input: Result<Json<Reference>, JsonRejection>,
) -> Response {
    let Ok(Json(reference)) = input else {
        return invalid_reference();
    };
    match embed_batch(&api.benchmark_storage, &reference, api.retrieval).await {
        Ok(progress) => Json(progress).into_response(),
        Err(error) => embedding_rejection(error),
    }
}

fn embedding_rejection(error: EmbeddingError) -> Response {
    match error {
        EmbeddingError::InvalidReference => invalid_reference(),
        EmbeddingError::NotLoaded => corpus_not_loaded(),
        EmbeddingError::Reservation(error) => reservation_rejection(error),
        EmbeddingError::Retrieval(error) => retrieval_rejection(error),
        EmbeddingError::Worker => failure(Failure::Storage),
    }
}

fn reservation_rejection(error: ReservationError) -> Response {
    match error {
        ReservationError::Load(error) => load_failed(error),
        ReservationError::Busy => retrieval_rejection(RetrievalError::Busy),
    }
}

pub(super) async fn ask(
    State(api): State<Api>,
    Extension(request): Extension<RequestTrace>,
    input: Result<Json<Input>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = input else {
        request.event(Event::AnswerFailed);
        return invalid_documents();
    };
    let query = match SearchQuery::parse(&input.query) {
        Ok(query) => query,
        Err(error) => {
            request.event(Event::AnswerFailed);
            return failure(error);
        }
    };
    let corpus = match Corpus::resolve(
        &api.benchmark_storage,
        input.documents,
        input.reference,
        input.action,
        input.retrieval,
    )
    .await
    {
        Ok(corpus) => corpus,
        Err(error) => {
            if !matches!(error, SourceError::ActionStorage) {
                request.event(Event::AnswerFailed);
            }
            return match error {
                SourceError::Invalid => invalid_documents(),
                SourceError::NotLoaded => corpus_not_loaded(),
                SourceError::Load(error) => load_failed(error),
                SourceError::ActionNotFound => problem(
                    StatusCode::BAD_REQUEST,
                    "benchmark_action_not_found",
                    "Choose a recorded benchmark workflow attempt.".into(),
                    Some("action"),
                ),
                SourceError::ActionStorage => failure(Failure::Storage),
            };
        }
    };
    let id = input.request_id;
    let trace = request.clone();
    let (response, outcome) =
        tokio::task::spawn_blocking(move || execute(&api, &trace, query, id, corpus))
            .await
            .unwrap_or_else(|_| (failure(Failure::Storage), Event::AnswerFailed));
    request.event(outcome);
    response
}

fn execute(
    api: &Api,
    trace: &RequestTrace,
    query: SearchQuery,
    id: Option<Uuid>,
    corpus: Corpus,
) -> (Response, Event) {
    let Some(answers) = &api.answers else {
        return generation_missing();
    };
    let metadata = AnswerRequest {
        id,
        observer: api
            .telemetry
            .as_deref()
            .map(|observer| observer as &dyn Observer),
        trace: trace.link(),
        include_model_context: true,
        inspect_pipeline: true,
        review_evidence: false,
        record_model: &|model| trace.model_profile(model),
        report_phase: &|_| {},
    };
    match corpus.answer(
        answers,
        &api.benchmark_storage,
        api.retrieval.as_deref(),
        query,
        &metadata,
    ) {
        Ok(answer) => present_answer(Ok(answer)),
        Err(BenchmarkError::Snapshot(SnapshotError::Invalid)) => {
            (invalid_documents(), Event::AnswerFailed)
        }
        Err(BenchmarkError::Snapshot(_)) => (failure(Failure::Storage), Event::AnswerFailed),
        Err(BenchmarkError::Answer(error)) => present_answer(Err(error)),
        Err(BenchmarkError::Retrieval(error)) => (retrieval_rejection(error), Event::AnswerFailed),
    }
}

fn invalid_documents() -> Response {
    problem(
        StatusCode::BAD_REQUEST,
        "invalid_benchmark_corpus",
        "Use 1 to 64 UTF-8 documents with distinct relative paths, up to 256 KiB per file and 512 KiB in total."
            .into(),
        Some("documents"),
    )
}

fn invalid_reference() -> Response {
    problem(
        StatusCode::BAD_REQUEST,
        "invalid_benchmark_reference",
        "Choose a GitHub repository and a full commit ID.".into(),
        None,
    )
}

fn corpus_not_loaded() -> Response {
    problem(
        StatusCode::CONFLICT,
        "benchmark_corpus_not_loaded",
        "Load the reference corpus before running this question.".into(),
        None,
    )
}

fn load_failed(error: GitHubError) -> Response {
    let message = match error {
        GitHubError::CollectionLimit => {
            "This commit exceeds the benchmark corpus size or file limit.".into()
        }
        GitHubError::ExpiredPin | GitHubError::Access => {
            "GitHub did not provide access to this exact commit.".into()
        }
        GitHubError::Upstream => "GitHub could not deliver this commit. Retry the import.".into(),
        _ => error.to_string(),
    };
    problem(
        StatusCode::SERVICE_UNAVAILABLE,
        "benchmark_corpus_unavailable",
        message,
        None,
    )
}

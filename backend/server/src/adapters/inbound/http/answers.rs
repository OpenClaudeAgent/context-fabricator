use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use ctxfab_inference::generation::GenerationError;
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use super::{
    Api,
    request_trace::RequestTrace,
    response::{failure, problem},
};
use crate::application::{
    Failure, SearchQuery,
    answers::{
        Answer, AnswerError, AnswerRequest, EvidenceReview, InspectionFailure, ModelContext,
        Submission, active::ActiveAnswer, readiness::ReadinessQuery,
    },
    telemetry::{Event, Observer},
};
use crate::runtime::clock::Clock;

pub(super) mod benchmark;
mod control;

use control::{generation_failure, invalid_request_id};

pub(super) fn routes() -> Router<Api> {
    Router::new()
        .route("/v1/answers", post(ask))
        .route("/v1/answers/readiness", get(readiness))
        .route(
            "/v1/benchmarks/corpus",
            get(benchmark::list)
                .post(benchmark::load)
                .delete(benchmark::unload),
        )
        .route(
            "/v1/benchmarks/corpus/preparations",
            post(benchmark::preparation::start),
        )
        .route(
            "/v1/benchmarks/corpus/preparations/{id}",
            get(benchmark::preparation::read).delete(benchmark::preparation::cancel),
        )
        .route("/v1/benchmarks/corpus/embeddings", post(benchmark::embed))
        .route("/v1/benchmarks/actions", get(benchmark::actions::list))
        .route(
            "/v1/benchmarks/actions/downloads",
            get(benchmark::action_downloads::list).post(benchmark::action_downloads::download),
        )
        .route(
            "/v1/benchmarks/answers",
            post(benchmark::ask).layer(DefaultBodyLimit::max(benchmark::MAX_REQUEST_BYTES)),
        )
        .merge(control::routes())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadinessScope {
    repository_id: Option<i64>,
    branch: Option<String>,
    #[serde(default)]
    include_searchable_repositories: bool,
    #[serde(default)]
    include_source_freshness: bool,
}

async fn readiness(
    State(api): State<Api>,
    input: Result<Query<ReadinessScope>, QueryRejection>,
) -> Response {
    let Ok(Query(scope)) = input else {
        return failure(Failure::InvalidQuery);
    };
    let selected = match (scope.repository_id, scope.branch) {
        (Some(id), Some(branch)) => Some((id, branch)),
        (None, None) => None,
        _ => return failure(Failure::InvalidQuery),
    };
    let query = ReadinessQuery {
        scope: selected,
        include_repositories: scope.include_searchable_repositories,
        include_freshness: scope.include_source_freshness,
    };
    match query
        .execute(api.repository, api.github, api.answers, api.downloads)
        .await
    {
        Ok(readiness) => Json(readiness).into_response(),
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Question {
    query: String,
    request_id: Option<String>,
    #[serde(default)]
    include_model_context: bool,
    #[serde(default)]
    inspect_pipeline: bool,
    #[serde(default)]
    review_evidence: bool,
    #[serde(default, deserialize_with = "scope_value")]
    repository_id: Option<i64>,
    #[serde(default, deserialize_with = "scope_value")]
    branch: Option<String>,
    #[serde(default, deserialize_with = "scope_value")]
    history_commit: Option<String>,
    #[serde(default, deserialize_with = "scope_value")]
    actions_run_id: Option<i64>,
    #[serde(default, deserialize_with = "scope_value")]
    actions_run_attempt: Option<u32>,
}

fn scope_value<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

async fn ask(
    State(api): State<Api>,
    Extension(request): Extension<RequestTrace>,
    input: Result<Json<Question>, JsonRejection>,
) -> Response {
    let Ok(Json(mut question)) = input else {
        return failure(Failure::InvalidQuery);
    };
    let query = match SearchQuery::parse_scoped(
        &question.query,
        question.repository_id,
        question.branch.take(),
    ) {
        Ok(query) => query,
        Err(error) => return failure(error),
    };
    let Ok(id) = question
        .request_id
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
    else {
        return invalid_request_id();
    };
    let trace = request.clone();
    let active = if let Some(id) = id {
        let Some(active) = api.active_answers.register(id) else {
            return generation_failure(GenerationError::Busy);
        };
        Some(active)
    } else {
        None
    };
    let result = tokio::task::spawn_blocking(move || {
        match Submission::parse(
            &query,
            question.history_commit.as_deref(),
            question.actions_run_id,
            question.actions_run_attempt,
        ) {
            Ok(submission) => {
                answer_question(&api, &submission, active.as_ref(), &trace, &question)
            }
            Err(error) => (failure(error), Event::AnswerFailed),
        }
    })
    .await;
    let (response, outcome) =
        result.unwrap_or_else(|_| (failure(Failure::Storage), Event::AnswerFailed));
    request.event(outcome);
    response
}

fn answer_question(
    api: &Api,
    submission: &Submission<'_>,
    active: Option<&ActiveAnswer>,
    request_trace: &RequestTrace,
    question: &Question,
) -> (Response, Event) {
    let Some(answers) = &api.answers else {
        return generation_missing();
    };
    let observer = api
        .telemetry
        .as_deref()
        .map(|observer| observer as &dyn Observer);
    let metadata = AnswerRequest {
        id: active.map(ActiveAnswer::id),
        observer,
        trace: request_trace.link(),
        include_model_context: question.include_model_context || question.inspect_pipeline,
        inspect_pipeline: question.inspect_pipeline,
        review_evidence: question.review_evidence,
        record_model: &|model| request_trace.model_profile(model),
        report_phase: &|phase| {
            if let Some(answer) = active {
                answer.report(phase);
            }
        },
    };
    let journal = if question.inspect_pipeline {
        None
    } else {
        api.answer_history.as_deref()
    };
    let result = submission.execute(answers, &metadata, journal, || Clock::system().now());
    present_answer(result)
}

fn present_answer(result: Result<Answer, AnswerError>) -> (Response, Event) {
    match result {
        Ok(answer) => {
            let outcome = if answer.outcome == "answered" {
                Event::AnswerPublished
            } else {
                Event::AnswerAbstained
            };
            let response = PresentedAnswer {
                model_context: answer.model_context.as_ref(),
                evidence_review: answer.evidence_review.as_ref(),
                inspection_failure: if answer.outcome == "insufficientEvidence" {
                    answer
                        .evidence_review
                        .as_ref()
                        .and_then(EvidenceReview::inspection_failure)
                } else {
                    None
                },
                answer: &answer,
            };
            (
                ([(header::CACHE_CONTROL, "no-store")], Json(response)).into_response(),
                outcome,
            )
        }
        Err(error) => {
            let outcome = if matches!(error, AnswerError::Generation(GenerationError::Cancelled)) {
                Event::AnswerCancelled
            } else {
                Event::AnswerFailed
            };
            (answer_failure(error), outcome)
        }
    }
}

fn generation_missing() -> (Response, Event) {
    (
        problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "generation_not_configured",
            "The local generation model is not configured.".into(),
            None,
        ),
        Event::AnswerFailed,
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PresentedAnswer<'a> {
    #[serde(flatten)]
    answer: &'a Answer,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_context: Option<&'a ModelContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence_review: Option<&'a EvidenceReview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inspection_failure: Option<InspectionFailure<'a>>,
}

fn answer_failure(error: AnswerError) -> Response {
    match error {
        AnswerError::Storage => problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "answer_storage_unavailable",
            error.to_string(),
            None,
        ),
        AnswerError::Generation(error) => generation_failure(error),
    }
}

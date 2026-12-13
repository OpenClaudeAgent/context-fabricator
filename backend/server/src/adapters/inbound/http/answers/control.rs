use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use ctxfab_inference::generation::{GenerationError, Models};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Api, Failure, failure, problem};

pub(super) fn routes() -> Router<Api> {
    Router::new()
        .route(
            "/v1/answers/{requestId}",
            get(answer_progress).delete(cancel_answer),
        )
        .route(
            "/v1/generation/models",
            get(generation_models).put(select_model),
        )
}

pub(super) fn generation_failure(error: GenerationError) -> Response {
    let (status, code) = match error {
        GenerationError::Runtime | GenerationError::Deadline => (
            StatusCode::SERVICE_UNAVAILABLE,
            "generation_runtime_unavailable",
        ),
        GenerationError::Busy => (StatusCode::SERVICE_UNAVAILABLE, "generation_busy"),
        GenerationError::Output => (StatusCode::SERVICE_UNAVAILABLE, "generation_invalid_output"),
        GenerationError::Cancelled => (StatusCode::CONFLICT, "answer_cancelled"),
        GenerationError::UnknownRequest => (StatusCode::NOT_FOUND, "answer_not_active"),
        GenerationError::UnknownProfile => (StatusCode::NOT_FOUND, "generation_profile_unknown"),
        GenerationError::ProfileUnavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "generation_profile_unavailable",
        ),
    };
    problem(status, code, error.to_string(), None)
}

pub(super) fn invalid_request_id() -> Response {
    problem(
        StatusCode::BAD_REQUEST,
        "invalid_request_id",
        "Supply a UUID for the answer request.".into(),
        Some("requestId"),
    )
}

async fn cancel_answer(State(api): State<Api>, Path(request): Path<String>) -> Response {
    let Ok(id) = Uuid::parse_str(&request) else {
        return invalid_request_id();
    };
    let Some(answers) = api.answers else {
        return generation_failure(GenerationError::UnknownRequest);
    };
    inference_response(move || {
        answers.cancel(id)?;
        Ok(serde_json::json!({"requestId":id.to_string(),"status":"cancelled"}))
    })
    .await
}

async fn answer_progress(State(api): State<Api>, Path(request): Path<String>) -> Response {
    let Ok(id) = Uuid::parse_str(&request) else {
        return invalid_request_id();
    };
    match api.active_answers.phase(id) {
        Some(phase) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({"phase": phase})),
        )
            .into_response(),
        None => generation_failure(GenerationError::UnknownRequest),
    }
}

async fn generation_models(State(api): State<Api>) -> Response {
    inference_response(move || {
        api.answers
            .map_or_else(|| Ok(Models::default()), |answers| answers.models())
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    profile: String,
}

async fn select_model(
    State(api): State<Api>,
    input: Result<Json<Selection>, JsonRejection>,
) -> Response {
    let Ok(Json(selection)) = input else {
        return problem(
            StatusCode::BAD_REQUEST,
            "invalid_generation_profile",
            "Supply a generation profile ID.".into(),
            Some("profile"),
        );
    };
    let Some(answers) = api.answers else {
        return generation_failure(GenerationError::UnknownProfile);
    };
    inference_response(move || answers.select_model(&selection.profile)).await
}

async fn inference_response<T: Serialize + Send + 'static>(
    operation: impl FnOnce() -> Result<T, GenerationError> + Send + 'static,
) -> Response {
    match tokio::task::spawn_blocking(operation).await {
        Ok(Ok(payload)) => Json(payload).into_response(),
        Ok(Err(error)) => generation_failure(error),
        Err(_) => failure(Failure::Storage),
    }
}

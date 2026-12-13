use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use uuid::Uuid;

use super::{Api, Reference, embedding_rejection, invalid_reference, problem};
use crate::{
    adapters::inbound::http::retrieval::retrieval_problem_code,
    application::answers::benchmark::preparation::Preparation,
};

#[derive(Clone, Serialize)]
struct PreparationProblem {
    code: &'static str,
    message: String,
}

#[derive(Serialize)]
struct PreparationResponse {
    #[serde(flatten)]
    status: Preparation,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<PreparationProblem>,
}

pub(in crate::adapters::inbound::http) async fn start(
    State(api): State<Api>,
    input: Result<Json<Reference>, JsonRejection>,
) -> Response {
    let Ok(Json(reference)) = input else {
        return invalid_reference();
    };
    match api
        .benchmark_preparations
        .start(&api.benchmark_storage, &reference, api.retrieval)
        .await
    {
        Ok(status) => (StatusCode::ACCEPTED, Json(present(status))).into_response(),
        Err(error) => embedding_rejection(error),
    }
}

pub(in crate::adapters::inbound::http) async fn read(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Response {
    let status = match Uuid::parse_str(&id) {
        Ok(id) => api.benchmark_preparations.read(id).await,
        Err(_) => None,
    };
    status_response(status)
}

pub(in crate::adapters::inbound::http) async fn cancel(
    State(api): State<Api>,
    Path(id): Path<String>,
) -> Response {
    let status = match Uuid::parse_str(&id) {
        Ok(id) => api.benchmark_preparations.cancel(id).await,
        Err(_) => None,
    };
    status_response(status)
}

fn status_response(status: Option<Preparation>) -> Response {
    match status {
        Some(status) => Json(present(status)).into_response(),
        None => problem(
            StatusCode::NOT_FOUND,
            "benchmark_preparation_not_found",
            "Preparation is no longer available. Start again.".into(),
            None,
        ),
    }
}

fn present(status: Preparation) -> PreparationResponse {
    let problem = status.failure.map(|error| PreparationProblem {
        code: retrieval_problem_code(error),
        message: error.to_string(),
    });
    PreparationResponse { status, problem }
}

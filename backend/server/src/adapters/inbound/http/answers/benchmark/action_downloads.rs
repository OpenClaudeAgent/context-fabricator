//! Public commit-scoped observations downloaded explicitly by the user.
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    response::{IntoResponse, Response},
};

use super::{Api, Reference, invalid_reference, load_failed};

pub(in crate::adapters::inbound::http::answers) async fn list(State(api): State<Api>) -> Response {
    match api.benchmark_storage.action_downloads().await {
        Ok(downloads) => Json(downloads).into_response(),
        Err(error) => load_failed(error),
    }
}

pub(in crate::adapters::inbound::http::answers) async fn download(
    State(api): State<Api>,
    input: Result<Json<Reference>, JsonRejection>,
) -> Response {
    let Ok(Json(reference)) = input else {
        return invalid_reference();
    };
    if reference.name().is_none() {
        return invalid_reference();
    }
    match api
        .benchmark_storage
        .download_actions(reference, api.github.as_deref())
        .await
    {
        Ok(download) => Json(download).into_response(),
        Err(error) => load_failed(error),
    }
}

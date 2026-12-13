use axum::{
    Json,
    response::{IntoResponse, Response},
};

use crate::application::answers::benchmark::actions::snapshots;

pub(in crate::adapters::inbound::http::answers) async fn list() -> Response {
    match snapshots() {
        Ok(snapshots) => Json(snapshots).into_response(),
        Err(_) => super::failure(super::Failure::Storage),
    }
}

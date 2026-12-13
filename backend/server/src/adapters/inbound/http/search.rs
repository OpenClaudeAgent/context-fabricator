use axum::extract::{Query, State, rejection::QueryRejection};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use serde::Deserialize;

use super::{Api, request_trace::RequestTrace, response::failure, retrieval::retrieval_rejection};
use crate::application::{
    Failure, SearchQuery,
    retrieval::{Mode, SearchError, search_request},
    telemetry::Event,
};

pub(super) fn routes() -> Router<Api> {
    Router::new().route("/v1/search", get(search))
}

async fn search(
    State(api): State<Api>,
    Extension(request): Extension<RequestTrace>,
    input: Result<Query<Search>, QueryRejection>,
) -> Response {
    let input = input.map_err(|_| Failure::InvalidQuery).and_then(
        |Query(Search {
             query,
             mode,
             repository_id,
             branch,
         })| {
            SearchQuery::parse_scoped(&query, repository_id, branch).map(|query| (query, mode))
        },
    );
    request.event(match &input {
        Ok((_, Mode::Bm25)) => Event::Bm25Selected,
        Ok((_, Mode::Hybrid)) => Event::HybridSelected,
        Ok((_, Mode::Semantic)) => Event::SemanticSelected,
        Err(_) => Event::SearchRejected,
    });
    let (query, mode) = match input {
        Ok(value) => value,
        Err(error) => return failure(error),
    };
    match search_request(
        api.repository,
        api.retrieval,
        api.telemetry,
        request.link(),
        query,
        mode,
    )
    .await
    {
        Ok(hits) => Json(hits).into_response(),
        Err(SearchError::Storage(error)) => failure(error),
        Err(SearchError::Retrieval(error)) => retrieval_rejection(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    query: String,
    #[serde(default)]
    mode: Mode,
    repository_id: Option<i64>,
    branch: Option<String>,
}

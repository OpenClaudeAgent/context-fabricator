use crate::command::{Maintenance, RuntimeCommand};

use super::{Endpoint, RequestFailure, UNAVAILABLE};

pub(super) fn runtime_request(
    agent: &ureq::Agent,
    endpoint: &Endpoint,
    bearer: &str,
    operation: &RuntimeCommand<'_>,
) -> Result<ureq::http::Response<ureq::Body>, RequestFailure> {
    match operation {
        RuntimeCommand::Download => agent
            .post(format!("{}/v1/runtime/download", endpoint.url))
            .header("Authorization", bearer)
            .send_empty(),
        RuntimeCommand::Install(path) => {
            let archive = std::path::absolute(path)
                .map_err(|_| RequestFailure::InvalidSession("could not resolve the ZIP path"))?;
            agent
                .post(format!("{}/v1/runtime/install", endpoint.url))
                .header("Authorization", bearer)
                .send_json(serde_json::json!({"archivePath":archive}))
        }
    }
    .map_err(|_| UNAVAILABLE)
}

pub(super) fn maintain(
    agent: &ureq::Agent,
    origin: &str,
    bearer: &str,
    operation: &Maintenance<'_>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    match operation {
        Maintenance::SetIndex(enabled) => agent
            .put(format!("{origin}/v1/retrieval/index"))
            .header("Authorization", bearer)
            .send_json(serde_json::json!({"enabled":enabled})),
        Maintenance::DeleteIndex => agent
            .delete(format!("{origin}/v1/retrieval/index"))
            .header("Authorization", bearer)
            .call(),
        Maintenance::ModelPlan(profile) => agent
            .get(format!(
                "{origin}/v1/model-downloads/{profile}/removal-plan"
            ))
            .header("Authorization", bearer)
            .call(),
        Maintenance::DeleteModel(profile, identity) => agent
            .delete(format!("{origin}/v1/model-downloads/{profile}"))
            .header("Authorization", bearer)
            .force_send_body()
            .send_json(serde_json::json!({"identity":identity})),
    }
}

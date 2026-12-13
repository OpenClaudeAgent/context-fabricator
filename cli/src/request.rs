use crate::command::{Command, Maintenance, QueryOptions};

mod benchmark;
mod inference;
mod session;
mod setup;
mod transport;

use benchmark::{cancel_benchmark, prepare_benchmark};
use inference::{maintain, runtime_request};
use session::{Endpoint, discover_session};
use transport::{loopback_agent, read_response};

const UNAVAILABLE: RequestFailure =
    RequestFailure::Unavailable("the local backend could not serve the request");

pub(super) enum RequestFailure {
    Unavailable(&'static str),
    Incompatible,
    InvalidSession(&'static str),
    InvalidResponse,
    Rejected(String),
}

pub(super) fn call(
    command: Command<'_>,
    show_trace: bool,
) -> Result<serde_json::Value, RequestFailure> {
    let endpoint = discover_session()?;
    let agent = loopback_agent(match &command {
        Command::Read(_) => 3,
        Command::Search(_, options) if matches!(options.mode, None | Some("bm25")) => 3,
        Command::Search(..) => 60,
        _ => 90,
    });
    let report_problem = !matches!(command, Command::Read(_));
    let response_limit = response_limit(&command);
    let acknowledgement = empty_acknowledgement(&command);
    let bearer = format!("Bearer {}", endpoint.token);
    let mut response = match command {
        Command::PrepareBenchmark {
            repository,
            revision,
        } => {
            return prepare_benchmark(&agent, &endpoint, &bearer, repository, revision, show_trace);
        }
        Command::CancelBenchmarkPreparation(id) => {
            return cancel_benchmark(&agent, &endpoint, &bearer, id, show_trace);
        }
        command => send(command, &agent, &endpoint, &bearer)?,
    };
    if show_trace {
        report_trace(response.headers());
    }
    read_response(
        &mut response,
        report_problem,
        response_limit,
        acknowledgement,
    )
}

fn send(
    command: Command<'_>,
    agent: &ureq::Agent,
    endpoint: &Endpoint,
    bearer: &str,
) -> Result<ureq::http::Response<ureq::Body>, RequestFailure> {
    match command {
        Command::Ask(query, options) => agent
            .post(format!("{}/v1/answers", endpoint.url))
            .header("Authorization", bearer)
            .send_json(answer_payload(query, &options)),
        Command::Select(profile) => agent
            .put(format!("{}/v1/generation/models", endpoint.url))
            .header("Authorization", bearer)
            .send_json(serde_json::json!({"profile":profile})),
        Command::Install(profile) => agent
            .post(format!("{}/v1/model-downloads", endpoint.url))
            .header("Authorization", bearer)
            .send_json(serde_json::json!({"profile":profile})),
        Command::Runtime(operation) => return runtime_request(agent, endpoint, bearer, &operation),
        Command::Setup(operation) => {
            return setup::request(agent, &endpoint.url, bearer, &operation);
        }
        Command::Maintenance(operation) => maintain(agent, &endpoint.url, bearer, &operation),
        Command::ControlDownload(profile, action) => agent
            .post(format!(
                "{}/v1/model-downloads/{profile}/{action}",
                endpoint.url
            ))
            .header("Authorization", bearer)
            .send_empty(),
        Command::DiscardDownload(profile) => agent
            .delete(format!(
                "{}/v1/model-downloads/{profile}/partial",
                endpoint.url
            ))
            .header("Authorization", bearer)
            .call(),
        Command::Cancel(id) => agent
            .delete(format!("{}/v1/answers/{id}", endpoint.url))
            .header("Authorization", bearer)
            .call(),
        Command::GitHubGraph { id, branch, lookup } => {
            let mut request = agent
                .get(format!(
                    "{}/v1/github/repositories/{id}/graph",
                    endpoint.url
                ))
                .header("Authorization", bearer)
                .query("branch", branch);
            if let Some((root, symbol)) = lookup {
                request = request.query("root", root).query("symbol", symbol);
            }
            request.call()
        }
        Command::GitHubActions(id) => agent
            .get(format!(
                "{}/v1/github/repositories/{id}/actions",
                endpoint.url
            ))
            .header("Authorization", bearer)
            .call(),
        Command::Read(path) => agent
            .get(format!("{}{path}", endpoint.url))
            .header("Authorization", bearer)
            .call(),
        Command::Search(query, options) => {
            let mut request = agent
                .get(format!("{}/v1/search", endpoint.url))
                .header("Authorization", bearer)
                .query("query", query);
            if let Some(mode) = options.mode {
                request = request.query("mode", mode);
            }
            if let (Some(repository_id), Some(branch)) = (options.repository_id, options.branch) {
                request = request
                    .query("repositoryId", repository_id.to_string())
                    .query("branch", branch);
            }
            request.call()
        }
        Command::Help
        | Command::PrepareBenchmark { .. }
        | Command::CancelBenchmarkPreparation(_) => {
            unreachable!("not a single backend request")
        }
    }
    .map_err(|_| UNAVAILABLE)
}

fn report_trace(headers: &ureq::http::HeaderMap) {
    if let Some(id) = headers
        .get("x-context-trace-id")
        .and_then(|value| value.to_str().ok())
        && id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        eprintln!("ctxfab: trace {id}");
    }
}

fn response_limit(command: &Command<'_>) -> u64 {
    // Code results may include long source paths and their percent-encoded permalinks.
    match command {
        Command::GitHubActions(_) | Command::GitHubGraph { .. } => 2 * 1024 * 1024,
        Command::Ask(_, options) if options.inspect_pipeline == Some(true) => 16 * 1024 * 1024,
        Command::Search(..) | Command::Ask(..) => 512 * 1024,
        _ => 64 * 1024,
    }
}

fn empty_acknowledgement(command: &Command<'_>) -> Option<(u16, &'static str)> {
    match command {
        Command::ControlDownload(..) => Some((202, "accepted")),
        Command::DiscardDownload(_) => Some((204, "discarded")),
        Command::Maintenance(Maintenance::DeleteModel(..)) => Some((204, "deleted")),
        _ => None,
    }
}

fn answer_payload(query: &str, options: &QueryOptions<'_>) -> serde_json::Value {
    let mut payload = serde_json::json!({"query":query});
    if let Some(enabled) = options.review_evidence {
        payload["reviewEvidence"] = serde_json::json!(enabled);
    }
    if let Some(enabled) = options.inspect_pipeline {
        payload["inspectPipeline"] = serde_json::json!(enabled);
    }
    if let Some(id) = options.request_id {
        payload["requestId"] = serde_json::json!(id.to_string());
    }
    if let (Some(repository_id), Some(branch)) = (options.repository_id, options.branch) {
        payload["repositoryId"] = serde_json::json!(repository_id);
        payload["branch"] = serde_json::json!(branch);
    }
    if let Some(commit) = options.history_commit {
        payload["historyCommit"] = serde_json::json!(commit);
    }
    if let (Some(run), Some(attempt)) = (options.actions_run_id, options.actions_run_attempt) {
        payload["actionsRunId"] = serde_json::json!(run);
        payload["actionsRunAttempt"] = serde_json::json!(attempt);
    }
    payload
}

use std::time::Duration;

use super::{Endpoint, RequestFailure, UNAVAILABLE, report_trace, transport::read_response};

const PREPARATIONS: &str = "/v1/benchmarks/corpus/preparations";

pub(super) fn prepare_benchmark(
    agent: &ureq::Agent,
    endpoint: &Endpoint,
    bearer: &str,
    repository: &str,
    revision: &str,
    show_trace: bool,
) -> Result<serde_json::Value, RequestFailure> {
    let preparations = format!("{}{PREPARATIONS}", endpoint.url);
    let mut response = agent
        .post(&preparations)
        .header("Authorization", bearer)
        .send_json(serde_json::json!({"repository": repository, "revision": revision}))
        .map_err(|_| UNAVAILABLE)?;
    if show_trace {
        report_trace(response.headers());
    }
    let mut status = read_response(&mut response, true, 64 * 1024, None)?;
    let id = preparation_id(&status)?;
    let url = format!("{preparations}/{id}");
    eprintln!("ctxfab: benchmark preparation {id}");
    let mut last_progress = serde_json::Value::Null;
    loop {
        let progress = &status["progress"];
        if let (Some(indexed), Some(total)) =
            (progress["indexed"].as_i64(), progress["total"].as_i64())
            && *progress != last_progress
        {
            eprintln!("ctxfab: {indexed}/{total} passages indexed");
            last_progress = progress.clone();
        }
        match status["state"].as_str() {
            Some("ready") => return Ok(status),
            Some("failed") => {
                let problem = &status["problem"];
                let code = problem["code"]
                    .as_str()
                    .ok_or(RequestFailure::InvalidResponse)?;
                let message = problem["message"]
                    .as_str()
                    .ok_or(RequestFailure::InvalidResponse)?;
                let fallback = if status["canUseBm25"].as_bool() == Some(true) {
                    " BM25 is available."
                } else {
                    ""
                };
                return Err(RequestFailure::Rejected(format!(
                    "{message} [{code}]{fallback}"
                )));
            }
            Some("cancelled") => return Err(RequestFailure::Rejected("Benchmark stopped.".into())),
            Some("preparing" | "cancelling") => {}
            _ => return Err(RequestFailure::InvalidResponse),
        }
        std::thread::sleep(Duration::from_millis(250));
        let mut response = agent
            .get(&url)
            .header("Authorization", bearer)
            .call()
            .map_err(|_| UNAVAILABLE)?;
        status = read_response(&mut response, true, 64 * 1024, None)?;
        if preparation_id(&status)? != id {
            return Err(RequestFailure::InvalidResponse);
        }
    }
}

pub(super) fn cancel_benchmark(
    agent: &ureq::Agent,
    endpoint: &Endpoint,
    bearer: &str,
    id: uuid::Uuid,
    show_trace: bool,
) -> Result<serde_json::Value, RequestFailure> {
    let mut response = agent
        .delete(format!("{}{PREPARATIONS}/{id}", endpoint.url))
        .header("Authorization", bearer)
        .call()
        .map_err(|_| UNAVAILABLE)?;
    if show_trace {
        report_trace(response.headers());
    }
    let status = read_response(&mut response, true, 64 * 1024, None)?;
    if preparation_id(&status)? != id {
        return Err(RequestFailure::InvalidResponse);
    }
    Ok(status)
}

fn preparation_id(status: &serde_json::Value) -> Result<uuid::Uuid, RequestFailure> {
    status["id"]
        .as_str()
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
        .ok_or(RequestFailure::InvalidResponse)
}

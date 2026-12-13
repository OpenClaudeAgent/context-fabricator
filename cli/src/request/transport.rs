use std::time::Duration;

use super::RequestFailure;

pub(super) fn loopback_agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent("ctxfab")
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .into()
}

pub(super) fn read_response(
    response: &mut ureq::http::Response<ureq::Body>,
    report_problem: bool,
    response_limit: u64,
    acknowledgement: Option<(u16, &'static str)>,
) -> Result<serde_json::Value, RequestFailure> {
    if !response.status().is_success() {
        if report_problem {
            let problem = response
                .body_mut()
                .with_config()
                .limit(4096)
                .read_json::<serde_json::Value>()
                .map_err(|_| RequestFailure::InvalidResponse)?;
            let message = problem["message"]
                .as_str()
                .ok_or(RequestFailure::InvalidResponse)?;
            return Err(RequestFailure::Rejected(message.to_owned()));
        }
        return Err(RequestFailure::InvalidResponse);
    }
    if let Some((status, key)) = acknowledgement
        && response.status() == status
    {
        return Ok(serde_json::json!({key: true}));
    }
    response
        .body_mut()
        .with_config()
        .limit(response_limit)
        .read_json()
        .map_err(|_| RequestFailure::InvalidResponse)
}

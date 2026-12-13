use std::path::PathBuf;

use serde::Deserialize;
use ureq::http::Uri;

use super::RequestFailure;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Endpoint {
    api_version: u8,
    pub(super) url: String,
    pub(super) token: String,
}

#[cfg(target_os = "linux")]
fn default_data_directory() -> Option<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    data_home.map(|path| path.join("context-fabricator"))
}

#[cfg(not(target_os = "linux"))]
fn default_data_directory() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support/ContextFabricator"))
}

pub(super) fn discover_session() -> Result<Endpoint, RequestFailure> {
    let directory = std::env::var_os("CTXFAB_DATA_DIRECTORY")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(default_data_directory)
        .ok_or(RequestFailure::Unavailable(
            "could not locate the local application data directory",
        ))?;
    let metadata = std::fs::read(directory.join("endpoint.json")).map_err(|_| {
        RequestFailure::Unavailable("launch Context Fabricator to start a local backend session")
    })?;
    let endpoint: Endpoint = serde_json::from_slice(&metadata).map_err(|_| {
        RequestFailure::InvalidSession("the local endpoint metadata could not be read")
    })?;
    if endpoint.api_version != 1 {
        return Err(RequestFailure::Incompatible);
    }
    let address: Uri = endpoint
        .url
        .parse()
        .map_err(|_| RequestFailure::InvalidSession("the session address is not valid"))?;
    if address.scheme_str() != Some("http")
        || address.host() != Some("127.0.0.1")
        || address.port_u16().is_none()
        || address.path() != "/"
        || address.query().is_some()
    {
        return Err(RequestFailure::InvalidSession(
            "the local endpoint is not a loopback session",
        ));
    }

    Ok(endpoint)
}

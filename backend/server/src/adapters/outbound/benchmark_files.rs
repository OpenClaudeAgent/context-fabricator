use std::{
    fmt::Write as _,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{
    application::answers::benchmark::{
        BenchmarkReference as Reference,
        downloads::{ActionDownload, ActionDownloadStore},
    },
    domain::github::Error as GitHubError,
};

pub(super) struct ActionFiles {
    pub root: PathBuf,
}

impl ActionDownloadStore for ActionFiles {
    fn list(&self) -> Result<Vec<ActionDownload>, GitHubError> {
        saved(&self.root)
    }

    fn save(&self, download: &ActionDownload) -> Result<(), GitHubError> {
        persist(&self.root, download)
    }
}

fn saved(root: &Path) -> Result<Vec<ActionDownload>, GitHubError> {
    let files = match fs::read_dir(root) {
        Ok(files) => files,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(GitHubError::Storage),
    };
    let mut downloads = Vec::new();
    for file in files {
        let file = file.map_err(|_| GitHubError::Storage)?.path();
        if file.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let download = fs::read(&file).map_err(|_| GitHubError::Storage)?;
        downloads.push(
            serde_json::from_slice::<ActionDownload>(&download)
                .map_err(|_| GitHubError::Storage)?,
        );
    }
    downloads.sort_by(|a, b| a.reference.sort_key().cmp(&b.reference.sort_key()));
    Ok(downloads)
}

fn persist(root: &Path, download: &ActionDownload) -> Result<(), GitHubError> {
    fs::create_dir_all(root).map_err(|_| GitHubError::Storage)?;
    let path = root.join(format!("{}.json", storage_key(&download.reference)));
    let mut staging = tempfile::NamedTempFile::new_in(root).map_err(|_| GitHubError::Storage)?;
    serde_json::to_writer(&mut staging, download).map_err(|_| GitHubError::Storage)?;
    staging.flush().map_err(|_| GitHubError::Storage)?;
    staging
        .as_file()
        .sync_all()
        .map_err(|_| GitHubError::Storage)?;
    staging.persist(path).map_err(|_| GitHubError::Storage)?;
    Ok(())
}

pub(super) fn storage_key(reference: &Reference) -> String {
    let (repository, revision) = reference.sort_key();
    let mut digest = Sha256::new();
    digest.update(repository.as_bytes());
    digest.update([0]);
    digest.update(revision.as_bytes());
    hex(&digest.finalize())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_download_reopens_under_the_existing_storage_key()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let fixture = serde_json::json!({
            "reference": {"repository": "fixture/alpha", "revision": "a".repeat(40)},
            "snapshots": [],
        });
        let download = serde_json::from_value(fixture.clone())?;
        assert!(saved(directory.path())?.is_empty());
        persist(directory.path(), &download)?;
        let path = directory
            .path()
            .join("cdc8481f51b466f6893cf7afe22a5d1c4d66b3f79c083472ab4e56203dbb3cc3.json");
        let stored: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        assert_eq!(stored, fixture);
        assert_eq!(
            serde_json::to_value(saved(directory.path())?)?,
            serde_json::json!([fixture])
        );
        Ok(())
    }
}

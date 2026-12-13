use std::sync::Mutex;

use super::{Binding, Error, GitHub, Snapshot};
use crate::application::credentials::{CredentialError, CredentialStore};

static CREDENTIAL_OPERATIONS: Mutex<()> = Mutex::new(());

impl GitHub {
    /// # Errors
    /// Returns an error if GitHub cannot validate the token or the credential cannot be stored.
    pub async fn authorize(&self, revision: u32, token: &str) -> Result<Snapshot, Error> {
        if token.len() > 512 {
            return Err(Error::InvalidToken);
        }
        let token = token.trim();
        let fine_grained = token.strip_prefix("github_pat_");
        let suffix = fine_grained
            .or_else(|| token.strip_prefix("ghp_"))
            .ok_or(Error::InvalidToken)?;
        if suffix.is_empty()
            || !suffix.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || (fine_grained.is_some() && byte == b'_')
            })
        {
            return Err(Error::InvalidToken);
        }
        let keychain = self.credentials.as_deref().ok_or(Error::Credentials)?;
        self.at_revision(revision)?;
        let login = self
            .provider
            .verify(token.as_bytes())
            .await
            .map_err(|error| {
                if error == Error::Reconnect {
                    Error::InvalidToken
                } else {
                    error
                }
            })?;

        let _guard = CREDENTIAL_OPERATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.sweep_credentials();
        let reference = (self.create_reference)()?;
        if let Err(error) = self.store.stage_credential(&reference) {
            cleanup_warning();
            return Err(error);
        }
        if keychain.save(&reference, token.as_bytes()).is_err() {
            self.sweep_credentials();
            return Err(Error::Credentials);
        }
        if let Err(error) = self.store.bind(revision, Some((&reference, &login))) {
            if error == Error::Storage {
                cleanup_warning();
            }
            self.sweep_credentials();
            return Err(error);
        }
        self.collection_changed();
        self.sweep_credentials();
        self.snapshot()
    }

    /// # Errors
    /// Returns an error if the revision is stale or the stored binding cannot be removed.
    pub fn disconnect(&self, revision: u32) -> Result<Snapshot, Error> {
        let _guard = CREDENTIAL_OPERATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.sweep_credentials();
        let binding = self.at_revision(revision)?;
        if binding.reference.is_some() {
            if let Err(error) = self.store.bind(revision, None) {
                if error == Error::Storage {
                    cleanup_warning();
                }
                return Err(error);
            }
            self.collection_changed();
            self.sweep_credentials();
        }
        self.snapshot()
    }

    /// Retry durable credential cleanup during startup or after an interrupted operation.
    pub fn retry_credential_cleanup(&self) {
        let _guard = CREDENTIAL_OPERATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.sweep_credentials();
    }

    fn sweep_credentials(&self) {
        let Ok(references) = self.store.pending_credentials() else {
            cleanup_warning();
            return;
        };
        let Some(keychain) = self.credentials.as_deref() else {
            if !references.is_empty() {
                cleanup_warning();
            }
            return;
        };
        for reference in references {
            if remove_secret(keychain, &reference)
                && self.store.forget_credential(&reference).is_err()
            {
                cleanup_warning();
            }
        }
    }

    pub(super) fn at_revision(&self, revision: u32) -> Result<Binding, Error> {
        let binding = self.store.binding()?;
        if binding.revision != revision {
            return Err(Error::Conflict);
        }
        Ok(binding)
    }

    pub(super) fn secret(&self, binding: Binding) -> Result<(String, Vec<u8>), Error> {
        let reference = binding
            .reference
            .filter(|_| !binding.reconnect)
            .ok_or(Error::Reconnect)?;
        let keychain = self.credentials.as_deref().ok_or(Error::Credentials)?;
        match keychain.read(&reference) {
            Ok(secret) => Ok((reference, secret)),
            Err(CredentialError::Missing) => {
                self.store.expire(&reference)?;
                Err(Error::Reconnect)
            }
            Err(_) => Err(Error::Credentials),
        }
    }

    pub(super) fn observe<T>(&self, reference: &str, result: Result<T, Error>) -> Result<T, Error> {
        if matches!(result, Err(Error::Reconnect)) {
            self.store.expire(reference)?;
        }
        result
    }
}

fn remove_secret(keychain: &dyn CredentialStore, reference: &str) -> bool {
    let removed = matches!(
        keychain.delete(reference),
        Ok(()) | Err(CredentialError::Missing)
    );
    if !removed {
        cleanup_warning();
    }
    removed
}

fn cleanup_warning() {
    tracing::warn!(
        code = "github_keychain_cleanup",
        "A superseded GitHub credential could not be removed"
    );
}

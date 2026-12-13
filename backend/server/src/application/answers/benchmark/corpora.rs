use std::sync::Arc;

use tokio::sync::OwnedMutexGuard;

use super::{
    BenchmarkCorpus, BenchmarkReference as Reference,
    storage::{BenchmarkStorage, CorpusCache, CorpusEntry, CorpusInfo},
};
use crate::{
    application::github::GitHub,
    domain::github::{Error, RepositoryName},
};

const MAX_ACTIVE_CORPORA: usize = 12;

pub(crate) enum LoadError {
    InvalidReference,
    Capacity(usize),
    Source(Error),
}

#[derive(Clone, Copy)]
pub(crate) enum ReservationError {
    Load(Error),
    Busy,
}

type CorpusReservation = (Arc<dyn BenchmarkCorpus>, OwnedMutexGuard<()>);

impl BenchmarkStorage {
    pub(crate) async fn load(
        &self,
        reference: Reference,
        github: Option<&GitHub>,
    ) -> Result<CorpusInfo, LoadError> {
        let name = reference.name().ok_or(LoadError::InvalidReference)?;
        let mut cache = self.cache.clone().lock_owned().await;
        let lookup = reference.clone();
        let (cache, existing) = tokio::task::spawn_blocking(move || {
            let existing = activate_cached(cache.as_mut(), &lookup)?;
            Ok((cache, existing))
        })
        .await
        .map_err(|_| LoadError::Source(Error::Storage))??;
        if let Some(info) = existing {
            return Ok(info);
        }
        let mut cache = cache;
        let github = github.ok_or(LoadError::Source(Error::Storage))?;
        let fetch = || {
            github.public_snapshot(
                RepositoryName {
                    owner: name.owner,
                    name: name.name,
                },
                &reference.revision,
            )
        };
        let mut fetched = fetch().await;
        if matches!(fetched, Err(Error::Upstream)) {
            fetched = fetch().await;
        }
        let objects = fetched.map_err(LoadError::Source)?;
        tokio::task::spawn_blocking(move || cache.import(reference, objects.as_ref()))
            .await
            .map_err(|_| LoadError::Source(Error::Storage))?
            .map_err(LoadError::Source)
    }

    pub(crate) async fn list(&self) -> Result<Vec<CorpusEntry>, Error> {
        let cache = self.cache.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || cache.list())
            .await
            .map_err(|_| Error::Storage)?
    }

    pub(crate) async fn active(
        &self,
        reference: Reference,
    ) -> Result<Option<Arc<dyn BenchmarkCorpus>>, Error> {
        let mut cache = self.cache.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            cache
                .get(&reference, false)
                .map(|loaded| loaded.map(|loaded| loaded.store.clone()))
        })
        .await
        .map_err(|_| Error::Storage)?
    }

    pub(crate) async fn deactivate(&self, reference: &Reference) -> Result<(), ReservationError> {
        let mut cache = self.cache.clone().lock_owned().await;
        let reference = reference.clone();
        tokio::task::spawn_blocking(move || {
            let _lease = cache
                .get(&reference, false)
                .map_err(ReservationError::Load)?
                .map(|loaded| loaded.embedding_admission.clone().try_lock_owned())
                .transpose()
                .map_err(|_| ReservationError::Busy)?;
            cache.deactivate(&reference).map_err(ReservationError::Load)
        })
        .await
        .map_err(|_| ReservationError::Load(Error::Storage))?
    }

    pub(crate) async fn reserve(
        &self,
        reference: &Reference,
    ) -> Result<Option<CorpusReservation>, ReservationError> {
        let mut cache = self.cache.clone().lock_owned().await;
        let reference = reference.clone();
        tokio::task::spawn_blocking(move || {
            let loaded = cache
                .get(&reference, false)
                .map_err(ReservationError::Load)?;
            loaded
                .map(|loaded| {
                    let lease = loaded
                        .embedding_admission
                        .clone()
                        .try_lock_owned()
                        .map_err(|_| ReservationError::Busy)?;
                    Ok((loaded.store.clone(), lease))
                })
                .transpose()
        })
        .await
        .map_err(|_| ReservationError::Load(Error::Storage))?
    }
}

fn activate_cached(
    cache: &mut dyn CorpusCache,
    reference: &Reference,
) -> Result<Option<CorpusInfo>, LoadError> {
    if let Some(loaded) = cache.get(reference, false).map_err(LoadError::Source)? {
        return Ok(Some(loaded.info.clone()));
    }
    let entries = cache.list().map_err(LoadError::Source)?;
    if entries.iter().filter(|entry| entry.active).count() >= MAX_ACTIVE_CORPORA {
        return Err(LoadError::Capacity(MAX_ACTIVE_CORPORA));
    }
    Ok(cache
        .get(reference, true)
        .map_err(LoadError::Source)?
        .map(|loaded| loaded.info.clone()))
}

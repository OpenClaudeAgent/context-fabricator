use std::{collections::VecDeque, sync::Arc};

use serde::Serialize;
use tokio::sync::{Mutex, OwnedMutexGuard, watch};
use uuid::Uuid;

use super::{
    BenchmarkCorpus, BenchmarkReference, corpora::ReservationError, storage::BenchmarkStorage,
};
use crate::application::retrieval::{Progress, Retrieval, RetrievalError};

#[derive(Clone, Copy)]
pub(crate) enum EmbeddingError {
    InvalidReference,
    NotLoaded,
    Reservation(ReservationError),
    Retrieval(RetrievalError),
    Worker,
}

async fn reserve(
    storage: &BenchmarkStorage,
    reference: &BenchmarkReference,
) -> Result<(Arc<dyn BenchmarkCorpus>, OwnedMutexGuard<()>), EmbeddingError> {
    if reference.name().is_none() {
        return Err(EmbeddingError::InvalidReference);
    }
    storage
        .reserve(reference)
        .await
        .map_err(EmbeddingError::Reservation)?
        .ok_or(EmbeddingError::NotLoaded)
}

pub(crate) async fn embed_batch(
    storage: &BenchmarkStorage,
    reference: &BenchmarkReference,
    retrieval: Option<Arc<Retrieval>>,
) -> Result<Progress, EmbeddingError> {
    let (store, lease) = reserve(storage, reference).await?;
    tokio::task::spawn_blocking(move || {
        let _lease = lease;
        benchmark_retrieval(retrieval.as_deref(), &store)?.rebuild_benchmark_batch()
    })
    .await
    .map_err(|_| EmbeddingError::Worker)?
    .map_err(EmbeddingError::Retrieval)
}

fn benchmark_retrieval(
    retrieval: Option<&Retrieval>,
    store: &Arc<dyn BenchmarkCorpus>,
) -> Result<Retrieval, RetrievalError> {
    retrieval
        .ok_or(RetrievalError::NotConfigured)?
        .for_corpus(store.clone(), store.clone())
}

#[derive(Clone, Default)]
pub(crate) struct Preparations {
    jobs: Arc<Mutex<VecDeque<watch::Sender<Preparation>>>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Preparing,
    Cancelling,
    Ready,
    Failed,
    Cancelled,
}

impl Phase {
    fn active(self) -> bool {
        matches!(self, Self::Preparing | Self::Cancelling)
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preparation {
    id: Uuid,
    state: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<Progress>,
    #[serde(skip)]
    pub(crate) failure: Option<RetrievalError>,
    can_use_bm25: bool,
}

impl Preparations {
    pub(crate) async fn start(
        &self,
        storage: &BenchmarkStorage,
        reference: &BenchmarkReference,
        retrieval: Option<Arc<Retrieval>>,
    ) -> Result<Preparation, EmbeddingError> {
        let (store, lease) = reserve(storage, reference).await?;
        let id = crate::entropy::random_uuid()
            .map_err(|_| EmbeddingError::Retrieval(RetrievalError::Storage))?;
        let initial = Preparation {
            id,
            state: Phase::Preparing,
            progress: None,
            failure: None,
            can_use_bm25: false,
        };
        let (job, _) = watch::channel(initial.clone());
        {
            let mut jobs = self.jobs.lock().await;
            if jobs.len() >= 64 {
                let Some(index) = jobs.iter().position(|job| !job.borrow().state.active()) else {
                    return Err(EmbeddingError::Retrieval(RetrievalError::Busy));
                };
                jobs.remove(index);
            }
            jobs.push_back(job.clone());
        }
        tokio::spawn(async move {
            let worker = job.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _lease = lease;
                let retrieval = retrieval.ok_or(RetrievalError::NotConfigured)?;
                let corpus = benchmark_retrieval(Some(&retrieval), &store)?;
                retrieval.prepare_benchmark(&corpus, |progress| {
                    worker.send_modify(|status| status.progress = Some(progress));
                    worker.borrow().state == Phase::Preparing
                })
            })
            .await
            .unwrap_or(Err(RetrievalError::Storage));
            job.send_modify(|status| status.finish(result));
        });
        Ok(initial)
    }

    pub(crate) async fn read(&self, id: Uuid) -> Option<Preparation> {
        let jobs = self.jobs.lock().await;
        let job = jobs.iter().find(|job| job.borrow().id == id)?;
        Some(job.borrow().clone())
    }

    pub(crate) async fn cancel(&self, id: Uuid) -> Option<Preparation> {
        let jobs = self.jobs.lock().await;
        let job = jobs.iter().find(|job| job.borrow().id == id)?;
        job.send_if_modified(Preparation::request_cancellation);
        Some(job.borrow().clone())
    }
}

impl Preparation {
    fn request_cancellation(&mut self) -> bool {
        if self.state != Phase::Preparing {
            return false;
        }
        self.state = Phase::Cancelling;
        true
    }

    fn finish(&mut self, result: Result<bool, RetrievalError>) {
        if self.state == Phase::Cancelling {
            self.state = Phase::Cancelled;
            return;
        }
        match result {
            Ok(true) => self.state = Phase::Ready,
            Ok(false) => self.state = Phase::Cancelled,
            Err(error) => {
                self.state = Phase::Failed;
                self.can_use_bm25 = matches!(
                    error,
                    RetrievalError::NotConfigured
                        | RetrievalError::Runtime
                        | RetrievalError::Disabled
                );
                self.failure = Some(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn benchmark_preparation_cancellation_wins_over_a_late_worker_result() {
        let id = Uuid::nil();
        let (job, _) = watch::channel(Preparation {
            id,
            state: Phase::Preparing,
            progress: None,
            failure: None,
            can_use_bm25: false,
        });
        let jobs = Preparations::default();
        jobs.jobs.lock().await.push_back(job.clone());

        assert!(
            jobs.read(id)
                .await
                .is_some_and(|status| status.state == Phase::Preparing)
        );
        assert!(
            jobs.cancel(id)
                .await
                .is_some_and(|status| status.state == Phase::Cancelling)
        );
        job.send_modify(|status| status.finish(Err(RetrievalError::Disabled)));
        assert!(jobs.cancel(id).await.is_some_and(|status| {
            status.state == Phase::Cancelled && status.failure.is_none() && !status.can_use_bm25
        }));
    }
}

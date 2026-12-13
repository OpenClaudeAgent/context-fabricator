use std::{thread, time::Duration};

use super::{Progress, Retrieval, RetrievalError};

const BATCH_SIZE: u16 = 8;
const BUSY_RETRIES: usize = 8;

impl Retrieval {
    pub(crate) fn ready_for_benchmark(self) -> Result<Self, RetrievalError> {
        let progress = self.progress()?;
        if progress.state != "ready" || progress.total == 0 {
            return Err(RetrievalError::Incomplete);
        }
        Ok(self)
    }

    pub(crate) fn rebuild_benchmark_batch(&self) -> Result<Progress, RetrievalError> {
        self.rebuild(BATCH_SIZE)
    }

    /// Prepare the pinned corpus for the active profile, retaining completed batches on disk.
    /// Returns false when the caller cancelled before the next batch.
    pub(crate) fn prepare_benchmark(
        &self,
        corpus: &Self,
        publish: impl FnMut(Progress) -> bool,
    ) -> Result<bool, RetrievalError> {
        let ready = prepare(
            || corpus.progress(),
            || corpus.rebuild_benchmark_batch(),
            publish,
            || thread::sleep(Duration::from_millis(250)),
        )?;
        if ready {
            let active = self.index_state()?;
            if !active.enabled {
                return Err(RetrievalError::Disabled);
            }
            if active.profile != corpus.active_embedding()?.id {
                return Err(RetrievalError::Incomplete);
            }
        }
        Ok(ready)
    }
}

fn prepare(
    progress: impl FnOnce() -> Result<Progress, RetrievalError>,
    mut rebuild: impl FnMut() -> Result<Progress, RetrievalError>,
    mut publish: impl FnMut(Progress) -> bool,
    mut wait: impl FnMut(),
) -> Result<bool, RetrievalError> {
    let mut current = progress()?;
    loop {
        let ready = current.state == "ready" && current.total > 0;
        let previous = current.indexed;
        let error = match current.state {
            "disabled" => Some(RetrievalError::Disabled),
            "notConfigured" => Some(RetrievalError::Runtime),
            _ if current.total == 0 => Some(RetrievalError::Incomplete),
            _ => None,
        };
        let mut retries = 0;
        // Reporting before each attempt lets cancellation interrupt a busy wait too.
        loop {
            if !publish(current.clone()) {
                return Ok(false);
            }
            if let Some(error) = error {
                return Err(error);
            }
            if ready {
                return Ok(true);
            }
            match rebuild() {
                Ok(next) => {
                    if next.state == "incomplete" && next.indexed <= previous {
                        return Err(RetrievalError::Incomplete);
                    }
                    current = next;
                    break;
                }
                Err(RetrievalError::Busy) if retries < BUSY_RETRIES => {
                    retries += 1;
                    wait();
                }
                Err(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_then_publishes_until_ready_and_reuses_completed_index() {
        let mut batches = [
            Err(RetrievalError::Busy),
            Ok(Progress::new("test", 8, 9)),
            Ok(Progress::new("test", 9, 9)),
        ]
        .into_iter();
        let mut reported = Vec::new();
        assert_eq!(
            prepare(
                || Ok(Progress::new("test", 0, 9)),
                || batches.next().unwrap_or(Err(RetrievalError::Storage)),
                |value| {
                    reported.push(value.indexed);
                    true
                },
                || {},
            ),
            Ok(true)
        );
        assert_eq!(reported, [0, 0, 8, 9]);
        assert_eq!(
            prepare(
                || Ok(Progress::new("test", 9, 9)),
                || Err(RetrievalError::Storage),
                |_| true,
                || {}
            ),
            Ok(true)
        );
    }

    #[test]
    fn stops_on_cancellation_empty_corpus_or_a_stalled_rebuild() {
        assert_eq!(
            prepare(
                || Ok(Progress::new("test", 0, 9)),
                || Err(RetrievalError::Storage),
                |_| false,
                || {}
            ),
            Ok(false)
        );
        assert_eq!(
            prepare(
                || Ok(Progress::new("test", 0, 0)),
                || Err(RetrievalError::Storage),
                |_| true,
                || {}
            ),
            Err(RetrievalError::Incomplete)
        );
        assert_eq!(
            prepare(
                || Ok(Progress::new("test", 0, 9)),
                || Ok(Progress::new("test", 0, 9)),
                |_| true,
                || {}
            ),
            Err(RetrievalError::Incomplete)
        );
    }
}

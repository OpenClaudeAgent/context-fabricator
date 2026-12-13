use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use ctxfab_inference::Input;

use super::{
    EmbeddingCapture, Mode, RankedSearch, Retrieval, RetrievalError, SearchHit, SearchQuery,
    inspection::EmbeddingQuery, ranking,
};

use crate::application::{
    Failure,
    ports::Repository,
    telemetry::{Stage, Telemetry, TraceLink},
};

pub(crate) enum SearchError {
    Storage(Failure),
    Retrieval(RetrievalError),
}

pub(crate) async fn search_request(
    repository: Arc<dyn Repository>,
    retrieval: Option<Arc<Retrieval>>,
    telemetry: Option<Arc<dyn Telemetry>>,
    link: Option<TraceLink>,
    query: SearchQuery,
    mode: Mode,
) -> Result<Vec<SearchHit>, SearchError> {
    if mode == Mode::Bm25 {
        tokio::task::spawn_blocking(move || {
            let lookup = telemetry
                .as_ref()
                .map(|observer| observer.start(Stage::LexicalLookup, link));
            let result = repository.search(&query);
            if let Some(lookup) = lookup {
                lookup.finish(result.is_ok());
            }
            result.map_err(SearchError::Storage)
        })
        .await
        .map_err(|_| SearchError::Storage(Failure::Storage))?
    } else {
        let span = telemetry
            .as_ref()
            .map(|observer| observer.start(Stage::VectorRetrieval, link));
        tokio::task::spawn_blocking(move || {
            let ranked = retrieval
                .ok_or(RetrievalError::NotConfigured)
                .and_then(|retrieval| {
                    retrieval.search_ranked(&query, mode, span.is_some(), false, || None)
                });
            if let Some(mut span) = span {
                if let Ok(result) = &ranked
                    && let Some(ranking) = &result.fusion
                {
                    span.fusion_ranking(ranking);
                }
                span.finish(ranked.is_ok());
            }
            ranked
                .map(|result| result.original)
                .map_err(SearchError::Retrieval)
        })
        .await
        .map_err(|_| SearchError::Storage(Failure::Storage))?
    }
}

impl Retrieval {
    /// # Errors
    /// Returns a typed error if the chosen mode cannot use complete current evidence.
    pub fn search(
        &self,
        query: &SearchQuery,
        mode: Mode,
    ) -> Result<Vec<SearchHit>, RetrievalError> {
        self.search_ranked(query, mode, false, false, || None)
            .map(|ranking| ranking.original)
    }

    pub(crate) fn search_ranked(
        &self,
        query: &SearchQuery,
        mode: Mode,
        observe: bool,
        inspect: bool,
        formulate: impl FnOnce() -> Option<String>,
    ) -> Result<RankedSearch, RetrievalError> {
        let bm25 = || {
            self.lexical
                .search(query)
                .map_err(|_| RetrievalError::Storage)
        };
        if mode == Mode::Bm25 {
            return bm25().map(|original| RankedSearch {
                original,
                auxiliary: Vec::new(),
                fusion: None,
                embedding: None,
            });
        }
        let profile = self.active_embedding()?;
        self.ensure_embedding_available(&profile)?;
        let progress = self.index.progress(&profile.id, query.scope())?;
        if progress.indexed != progress.total {
            return Err(RetrievalError::Incomplete);
        }
        if progress.total == 0 {
            return Ok(RankedSearch {
                original: Vec::new(),
                auxiliary: Vec::new(),
                fusion: None,
                embedding: None,
            });
        }
        let vector = profile.worker.embed(Input::Query(query.original()))?;
        let formulation = formulate()
            .filter(|alternate| !alternate.eq_ignore_ascii_case(query.original().trim()))
            .and_then(|alternate| {
                let alternate = SearchQuery::parse(&alternate).ok()?;
                let deadline = Instant::now() + Duration::from_secs(1);
                let vector = profile
                    .worker
                    .embed_warm(Input::Query(alternate.original()), deadline)
                    .ok()?;
                Some((vector, deadline, alternate))
            });
        if !self.index.state(&profile.id)?.enabled {
            return Err(RetrievalError::Disabled);
        }
        let lexical = if mode == Mode::Hybrid {
            bm25()?
        } else {
            Vec::new()
        };
        let ranking = self.index.rank(
            &profile.id,
            &vector,
            lexical,
            query.scope(),
            formulation
                .as_ref()
                .map(|(vector, deadline, _)| (vector, *deadline)),
            inspect,
        )?;
        let (original, fusion) = if mode == Mode::Hybrid {
            ranking::fuse(query, ranking.lexical, ranking.dense, observe)
        } else {
            (ranking.dense, None)
        };
        let embedding = if inspect {
            let reformulation = formulation
                .map(|(vector, _, query)| {
                    EmbeddingQuery::capture(query.original(), &vector, ranking.reformulated_nearest)
                })
                .transpose()?;
            let query = EmbeddingQuery::capture(query.original(), &vector, ranking.nearest)?;
            Some(EmbeddingCapture::new(
                profile.id,
                &progress,
                query,
                reformulation,
            ))
        } else {
            None
        };
        Ok(RankedSearch {
            original,
            auxiliary: ranking.formulation,
            fusion,
            embedding,
        })
    }
}

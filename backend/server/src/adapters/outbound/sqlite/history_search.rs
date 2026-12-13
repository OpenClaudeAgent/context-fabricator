//! Paired history search uses its own FTS5 population and active-lineage scope.

use rusqlite::{OptionalExtension, named_params};

use super::SqliteStore;
use crate::{
    application::{
        CodeScope, SearchQuery,
        answers::{
            AnswerError,
            history::{
                HistoryStore, HunkKey, LocatedPair, MAX_PAIRS, Pair, PinnedCandidates, Selection,
            },
        },
        github::history::{Reopen, Reopened, Store},
    },
    domain::github::history::{HistoryEvidence, hunks::Hunk},
};

impl HistoryStore for SqliteStore {
    fn pairs(
        &self,
        query: &SearchQuery,
        selection: Selection<'_>,
    ) -> Result<Vec<Pair>, AnswerError> {
        Ok(search_pairs(self, query, Some(selection))?
            .into_iter()
            .map(|located| located.pair)
            .collect())
    }

    fn discover(&self, query: &SearchQuery) -> Result<Vec<LocatedPair>, AnswerError> {
        search_pairs(self, query, None)
    }

    fn pinned_candidates(
        &self,
        selection: Selection<'_>,
    ) -> Result<Option<PinnedCandidates>, AnswerError> {
        let db = self.read().map_err(|_| AnswerError::Storage)?;
        let comparison: Option<String> = db
            .query_row(
                "SELECT evidence.document
                 FROM github_history_evidence evidence
                 JOIN github_history_lineage lineage USING (repository_id, branch)
                 JOIN json_each(lineage.snapshot, '$.commits') commit_row
                   ON json_extract(commit_row.value, '$.id') = evidence.child
                   AND json_extract(commit_row.value, '$.parents[0]') = evidence.parent
                 WHERE evidence.repository_id = ?1 AND evidence.branch = ?2
                   AND evidence.child = ?3 AND evidence.projection_version = 1
                   AND NOT EXISTS (SELECT 1 FROM github_data_paused p
                                   WHERE p.repository_id = evidence.repository_id)",
                rusqlite::params![
                    selection.scope.repository_id,
                    selection.scope.branch,
                    selection.child
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| AnswerError::Storage)?;
        let Some(comparison) = comparison else {
            return Ok(None);
        };
        let document: HistoryEvidence =
            serde_json::from_str(&comparison).map_err(|_| AnswerError::Storage)?;
        let Some(parent) = document.parent else {
            return Ok(None);
        };
        if document.repository_id != selection.scope.repository_id
            || document.branch != selection.scope.branch
            || document.child != selection.child
        {
            return Ok(None);
        }

        let mut hunks = Vec::new();
        for (change, file) in document.changes.into_iter().enumerate() {
            if file.projection.coverage == "complete" {
                for (hunk, candidate) in file.projection.hunks.into_iter().enumerate() {
                    let key = HunkKey {
                        change: u32::try_from(change).map_err(|_| AnswerError::Storage)?,
                        hunk: u32::try_from(hunk).map_err(|_| AnswerError::Storage)?,
                    };
                    hunks.push((key, candidate));
                }
            }
        }
        Ok(Some(PinnedCandidates {
            repository: document.repository,
            parent,
            hunks,
        }))
    }

    fn reopen(
        &self,
        selection: Selection<'_>,
        parent: &str,
        key: HunkKey,
    ) -> Result<Option<Reopened>, AnswerError> {
        self.read_answer_hunk(selection, parent, key, false)
    }

    fn reopen_sources(
        &self,
        selection: Selection<'_>,
        parent: &str,
        key: HunkKey,
    ) -> Result<Option<Reopened>, AnswerError> {
        self.read_answer_hunk(selection, parent, key, true)
    }
}

impl SqliteStore {
    fn read_answer_hunk(
        &self,
        selection: Selection<'_>,
        parent: &str,
        key: HunkKey,
        include_sources: bool,
    ) -> Result<Option<Reopened>, AnswerError> {
        self.reopen_hunk(&Reopen {
            repository_id: selection.scope.repository_id,
            branch: &selection.scope.branch,
            child: selection.child,
            parent: Some(parent),
            change: usize::try_from(key.change).map_err(|_| AnswerError::Storage)?,
            hunk: usize::try_from(key.hunk).map_err(|_| AnswerError::Storage)?,
            include_sources,
        })
        .map_err(|_| AnswerError::Storage)
    }
}

fn search_pairs(
    store: &SqliteStore,
    query: &SearchQuery,
    selection: Option<Selection<'_>>,
) -> Result<Vec<LocatedPair>, AnswerError> {
    let expression = super::search::fts_terms(query);
    let scope = selection.map(|s| s.scope).or_else(|| query.scope());
    let db = store.read().map_err(|_| AnswerError::Storage)?;
    let mut statement = db.prepare(
            "SELECT json_extract(evidence.document, '$.repository'), evidence.parent,
                keys.change_index, keys.hunk_index,
                json_extract(evidence.document, format('$.changes[%d].projection.hunks[%d]',
                                                        keys.change_index, keys.hunk_index)), evidence.repository_id, evidence.branch, evidence.child
             FROM github_history_hunks_fts
             JOIN github_history_hunk_keys keys ON keys.id = github_history_hunks_fts.rowid
             JOIN github_history_evidence evidence ON evidence.rowid = keys.evidence_id
             JOIN github_history_lineage lineage
                  ON (lineage.repository_id, lineage.branch) = (evidence.repository_id, evidence.branch)
             JOIN json_each(lineage.snapshot, '$.commits') commit_row
                  ON json_extract(commit_row.value, '$.id') = evidence.child
                  AND json_extract(commit_row.value, '$.parents[0]') = evidence.parent
             WHERE github_history_hunks_fts MATCH :expression
               AND (:id IS NULL OR (evidence.repository_id = :id AND evidence.branch = :branch))
               AND (:child IS NULL OR evidence.child = :child)
               AND evidence.projection_version = 1
               AND NOT EXISTS (SELECT 1 FROM github_data_paused p WHERE p.repository_id = evidence.repository_id)
             ORDER BY bm25(github_history_hunks_fts, 2.0, 1.0, 1.0), evidence.repository_id, evidence.branch, evidence.child, keys.change_index, keys.hunk_index
             LIMIT :limit",
        ).map_err(|_| AnswerError::Storage)?;
    let rows = statement
        .query_map(
            named_params! {
                ":expression": expression, ":limit": MAX_PAIRS,
                ":id": scope.map(|s| s.repository_id), ":branch": scope.map(|s| &s.branch),
                ":child": selection.map(|s| s.child),
            },
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    HunkKey {
                        change: row.get(2)?,
                        hunk: row.get(3)?,
                    },
                    row.get::<_, String>(4)?,
                    CodeScope {
                        repository_id: row.get(5)?,
                        branch: row.get(6)?,
                    },
                    row.get::<_, String>(7)?,
                ))
            },
        )
        .map_err(|_| AnswerError::Storage)?;
    rows.map(|row| {
        let (repository, parent, key, json, scope, child) =
            row.map_err(|_| AnswerError::Storage)?;
        let Hunk {
            before: Some(before),
            after: Some(after),
        } = serde_json::from_str(&json).map_err(|_| AnswerError::Storage)?
        else {
            return Err(AnswerError::Storage);
        };
        Ok(LocatedPair {
            scope,
            child,
            pair: Pair {
                key,
                repository,
                parent,
                before,
                after,
            },
        })
    })
    .collect()
}

pub(super) fn upgrade_limited(tx: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    use crate::domain::github::history::{HistoryEvidence, hunks};

    let ids = tx.prepare("SELECT rowid FROM github_history_evidence e WHERE EXISTS (SELECT 1 FROM json_each(e.document,'$.changes') c WHERE json_extract(c.value,'$.projection.coverage')='limit')")?
        .query_map([], |r| r.get::<_,i64>(0))?.collect::<Result<Vec<_>,_>>()?;
    for id in ids {
        let raw: String = tx.query_row(
            "SELECT document FROM github_history_evidence WHERE rowid=?1",
            [id],
            |r| r.get(0),
        )?;
        let mut doc: HistoryEvidence =
            serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut changed = false;
        for item in doc
            .changes
            .iter_mut()
            .filter(|item| item.projection.coverage == "limit")
        {
            let mut change = item.change.clone();
            for side in [&mut change.before, &mut change.after]
                .into_iter()
                .flatten()
            {
                let bytes:Option<Vec<u8>>=tx.query_row("SELECT b.bytes FROM github_history_blobs b JOIN github_history_evidence_blobs l USING(blob) JOIN github_history_evidence e USING(repository_id,branch,child,parent,projection_version) WHERE e.rowid=?1 AND b.blob=?2",rusqlite::params![id,side.blob],|r|r.get(0)).optional()?;
                side.text = bytes.and_then(|b| String::from_utf8(b).ok());
            }
            if let Ok(projection) = hunks::project(&change)
                && projection.coverage == "complete"
            {
                item.projection = projection;
                changed = true;
            }
        }
        if changed {
            tx.execute(
                "UPDATE github_history_evidence SET document=?1 WHERE rowid=?2",
                rusqlite::params![
                    serde_json::to_string(&doc).map_err(|_| rusqlite::Error::InvalidQuery)?,
                    id
                ],
            )?;
        }
    }
    Ok(())
}

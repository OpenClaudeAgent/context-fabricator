use rusqlite::OptionalExtension;

use super::{
    CANDIDATE_COLUMNS, Connection, Failure, SearchQuery, SqliteStore, hit, storage_failure,
};
use crate::application::{
    answers::{Excerpt, JavaEvidence},
    java_reference::{Mention, mention, method::analyze},
};

const MAX_SOURCE_BYTES: u32 = 256 * 1024;
const MAX_PASSAGES: usize = 2;

pub(in crate::adapters::outbound::sqlite) fn resolve(
    store: &SqliteStore,
    query: &SearchQuery,
    allow_class_local: bool,
) -> Result<JavaEvidence, Failure> {
    let Some(mention) = mention(query) else {
        return Ok(JavaEvidence::default());
    };
    let names = serde_json::json!(mention.owners).to_string();
    let mut db = store.read()?;
    let tx = db.transaction().map_err(storage_failure)?;
    let owners = super::resolve_publications(
        &tx,
        query,
        &names,
        "scope.repository_id IS NOT NULL AND s.tracked_ref = 'refs/heads/' || scope.branch
         AND EXISTS (
             SELECT 1 FROM json_each(:names) n
             WHERE f.path = n.value || '.java'
                OR substr(f.path, -(length(n.value) + 6)) = '/' || n.value || '.java'
         )",
    )
    .map_err(storage_failure)?;
    let [(publication, source)] = owners.as_slice() else {
        return Ok(JavaEvidence::default());
    };
    read_method(
        &tx,
        *publication,
        source,
        query,
        &mention,
        allow_class_local,
    )
    .map_err(storage_failure)
}

struct Source {
    path: String,
    blob: String,
    text: String,
    owner: i64,
}

fn read_method(
    db: &Connection,
    publication: i64,
    source: &str,
    query: &SearchQuery,
    mention: &Mention<'_>,
    allow_class_local: bool,
) -> rusqlite::Result<JavaEvidence> {
    let file = db
        .query_row(
            "SELECT f.path, f.blob, b.content, scope.repository_id
         FROM source_snapshot_files f JOIN source_blobs b USING (collection, blob)
         JOIN github_code_scopes scope ON scope.collection = f.collection
         WHERE f.snapshot_id = ?1 AND f.source = ?2 AND length(CAST(b.content AS BLOB)) <= ?3",
            (publication, source, MAX_SOURCE_BYTES),
            |row| {
                Ok(Source {
                    path: row.get(0)?,
                    blob: row.get(1)?,
                    text: row.get(2)?,
                    owner: row.get(3)?,
                })
            },
        )
        .optional()?;
    let Some(file) = file else {
        return Ok(JavaEvidence::default());
    };
    let Some(analysis) = analyze(&file.path, &file.text, query, mention, allow_class_local) else {
        return Ok(JavaEvidence::default());
    };
    if let Some(delegation) = analysis.delegated {
        let target = delegation.target;
        let mut passages = read_passages(db, publication, source, target.start, target.end, &file)?;
        if !passages.is_empty() {
            let wrapper = delegation.wrapper;
            let mut caller =
                read_passages(db, publication, source, wrapper.start, wrapper.end, &file)?;
            caller.retain(|p| {
                !passages
                    .iter()
                    .any(|existing| p.evidence.same_evidence(&existing.evidence))
            });
            passages.extend(caller);
            return Ok(JavaEvidence {
                passages,
                class_local: false,
                implementation_lines: Some(delegation.implementation_lines),
            });
        }
    }
    let Some((method, class_local)) = analysis.selected else {
        return Ok(JavaEvidence::default());
    };
    let passages = read_passages(db, publication, source, method.start, method.end, &file)?;
    Ok(JavaEvidence {
        passages,
        class_local,
        implementation_lines: None,
    })
}

fn read_passages(
    db: &Connection,
    publication: i64,
    source: &str,
    start: u32,
    end: u32,
    file: &Source,
) -> rusqlite::Result<Vec<Excerpt>> {
    let mut stmt = db.prepare(&format!(
        "SELECT {CANDIDATE_COLUMNS}, d.content
         FROM documents d JOIN collections c ON c.name = d.collection
         WHERE d.publication_id = ?1 AND d.source = ?2 AND d.kind = 'current'
           AND d.passage_start < ?4 AND d.passage_start >= (
               SELECT max(anchor.passage_start) FROM documents anchor
               WHERE anchor.publication_id = ?1 AND anchor.source = ?2 AND anchor.kind = 'current'
                 AND anchor.passage_start <= ?3
           )
         ORDER BY d.passage_start LIMIT {}",
        MAX_PASSAGES + 1
    ))?;
    let mut rows = stmt.query((publication, source, start, end))?;
    let mut excerpts = Vec::new();
    let mut next = start;
    while let Some(row) = rows.next()? {
        let evidence = hit(row)?;
        let text: String = row.get(7)?;
        let Some(loc) = &evidence.location else {
            return Ok(Vec::new());
        };
        if excerpts.len() == MAX_PASSAGES
            || loc.path != file.path
            || loc.blob != file.blob
            || loc.start_byte.max(start) != next
            || loc.end_byte <= next
            || file
                .text
                .get(loc.start_byte as usize..loc.end_byte as usize)
                != Some(text.as_str())
        {
            return Ok(Vec::new());
        }
        next = loc.end_byte;
        excerpts.push(Excerpt {
            evidence,
            text,
            repository_id: Some(file.owner),
        });
    }
    Ok(if next >= end { excerpts } else { Vec::new() })
}

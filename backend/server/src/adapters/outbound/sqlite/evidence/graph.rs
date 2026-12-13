//! Resolve structural hints and current-code passage ownership in one read snapshot.
use rusqlite::{Connection, OptionalExtension, params};

use super::{AnswerError, CodeScope, Excerpt, SqliteStore};
use crate::adapters::outbound::sqlite::retrieval::{CANDIDATE_COLUMNS, hit};
use crate::application::answers::EdgeScope;
use crate::application::github::graph::Hit;
use crate::domain::corpus::snapshot::Location;
use crate::domain::github::graph::PROFILE;

struct Owner {
    repository: i64,
    branch: String,
    root: String,
    revision: String,
    publication: i64,
    record: Hit,
}

fn storage(_: rusqlite::Error) -> AnswerError {
    AnswerError::Storage
}

pub(super) fn resolve(
    store: &SqliteStore,
    symbol: &str,
    root: Option<&str>,
    scope: Option<&CodeScope>,
) -> Result<Vec<Excerpt>, AnswerError> {
    let mut db = store.read().map_err(|_| AnswerError::Storage)?;
    let tx = db.transaction().map_err(storage)?;
    let mut q = tx.prepare(
        "SELECT e.repository_id,e.branch,k.value->>'path',p.revision,s.id,o.record
         FROM github_current_eligible e JOIN github_repositories r ON r.id=e.repository_id
         JOIN github_graph_publications p ON (p.repository_id,p.branch)=(e.repository_id,e.branch)
         JOIN source_snapshots s ON s.collection=e.collection AND s.phase='published' AND s.revision=p.revision
         CROSS JOIN json_each(p.roots) k
         JOIN github_graph_occurrences o ON (o.repository_id,o.branch,o.root,o.qualified_name)
             =(e.repository_id,e.branch,k.value->>'path',?1)
         WHERE r.current_code AND r.code_graph AND (?2 IS NULL OR k.value->>'path'=?2)
         AND (?3 IS NULL OR (e.repository_id,e.branch)=(?3,?4))
         AND p.profile=?5 AND o.record->>'role'='definition' LIMIT 2"
    ).map_err(storage)?;
    let mut rows = q
        .query(params![
            symbol,
            root,
            scope.map(|s| s.repository_id),
            scope.map(|s| s.branch.as_str()),
            PROFILE,
        ])
        .map_err(storage)?;
    let Some(row) = rows.next().map_err(storage)? else {
        return Ok(vec![]);
    };
    let owner = Owner {
        repository: row.get(0).map_err(storage)?,
        branch: row.get(1).map_err(storage)?,
        root: row.get(2).map_err(storage)?,
        revision: row.get(3).map_err(storage)?,
        publication: row.get(4).map_err(storage)?,
        record: parse(&row.get::<_, String>(5).map_err(storage)?)?,
    };
    if rows.next().map_err(storage)?.is_some() {
        return Ok(vec![]);
    }
    let definition = &owner.record;
    if definition.resolution != "definition" || definition.qualified_name.as_deref() != Some(symbol)
    {
        return Ok(vec![]);
    }
    let Some(head) = passage(&tx, &owner, &definition.site, &definition.name)? else {
        return Ok(vec![]);
    };
    let mut passages = vec![head];
    // A single call and import plus their definition leave slots for textual retrieval.
    for role in ["call", "import"] {
        let record: Option<String> = tx.query_row(
            "SELECT record FROM github_graph_occurrences WHERE repository_id=?1 AND branch=?2 AND root=?3 AND qualified_name=?4
             AND record->>'role'=?5 AND record->>'resolution'='resolved' ORDER BY ordinal LIMIT 1",
            params![owner.repository,owner.branch,owner.root,symbol,role], |row|row.get(0)).optional().map_err(storage)?;
        if let Some(record) = record {
            let edge = parse(&record)?;
            if edge
                .target
                .as_ref()
                .is_some_and(|target| target.same_range(&definition.site))
                && let Some(site) = passage(&tx, &owner, &edge.site, &edge.name)?
                && !passages
                    .iter()
                    .any(|p| p.evidence.same_evidence(&site.evidence))
            {
                passages.push(site);
            }
        }
    }
    Ok(passages)
}

fn parse(record: &str) -> Result<Hit, AnswerError> {
    serde_json::from_str(record).map_err(|_| AnswerError::Storage)
}

fn passage(
    db: &Connection,
    owner: &Owner,
    site: &Location,
    name: &str,
) -> Result<Option<Excerpt>, AnswerError> {
    let sql = format!("SELECT {CANDIDATE_COLUMNS},d.content FROM documents d JOIN collections c ON c.name=d.collection
        WHERE d.publication_id=?1 AND d.source=?2 AND d.revision=?3 AND d.kind='current' AND d.tracked_ref=?4
        AND d.passage_start<=?5 ORDER BY d.passage_start DESC LIMIT 1");
    let excerpt = db
        .query_row(
            &sql,
            params![
                owner.publication,
                format!("github:{}:{}", owner.repository, site.path),
                owner.revision,
                format!("refs/heads/{}", owner.branch),
                site.start_byte
            ],
            |row| {
                Ok(Excerpt {
                    evidence: hit(row)?,
                    text: row.get(7)?,
                    repository_id: Some(owner.repository),
                })
            },
        )
        .optional()
        .map_err(storage)?;
    Ok(excerpt.filter(|e| {
        e.evidence.location.as_ref().is_some_and(|loc| {
            loc.blob == site.blob
                && loc.path == site.path
                && loc.file_url == site.file_url
                && loc.start_byte <= site.start_byte
                && site.end_byte <= loc.end_byte
                && loc.start_line <= site.start_line
                && site.end_line <= loc.end_line
                && e.text.get(
                    (site.start_byte - loc.start_byte) as usize
                        ..(site.end_byte - loc.start_byte) as usize,
                ) == Some(name)
        })
    }))
}

/// Match an argument expression only inside the selected invocation. Unsupported
/// syntax (including literals and comments) is not interpreted as an argument.
fn call_quote<'a>(passage: &'a Excerpt, hit: &Hit) -> Option<&'a str> {
    let start = usize::try_from(
        hit.site
            .start_byte
            .checked_sub(passage.evidence.location.as_ref()?.start_byte)?,
    )
    .ok()?;
    let tail = passage.text.get(start..)?.lines().next()?;
    let args = tail.strip_prefix(&hit.name)?.trim_start();
    if !args.starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    for (index, ch) in args.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            c if c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || "._&,:".contains(c) => {}
            _ => return None,
        }
        if depth == 0 {
            return tail.get(..tail.len() - args.len() + index + 1);
        }
    }
    None
}

fn argument_matches(call: &str, argument: &str) -> bool {
    let Some((_, args)) = call.split_once('(') else {
        return false;
    };
    let Some(args) = args.strip_suffix(')') else {
        return false;
    };
    !argument.is_empty()
        && args.match_indices(argument).any(|(i, _)| {
            let boundary = |c: char| !c.is_alphanumeric() && c != '_';
            args[..i].chars().next_back().is_none_or(boundary)
                && args[i + argument.len()..]
                    .chars()
                    .next()
                    .is_none_or(boundary)
        })
}

fn inside_caller(db: &Connection, owner: &Owner, caller: &str) -> Result<bool, AnswerError> {
    let site = &owner.record.site;
    let source:Option<String>=db.query_row("SELECT b.content FROM source_snapshot_files f JOIN source_blobs b USING(collection,blob) WHERE f.snapshot_id=?1 AND f.path=?2 AND f.blob=?3 AND length(CAST(b.content AS BLOB))<=262144",params![owner.publication,site.path,site.blob],|r|r.get(0)).optional().map_err(storage)?;
    let Some(source) = source else {
        return Ok(false);
    };
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .map_err(|_| AnswerError::Storage)?;
    let Some(tree) = parser.parse(&source, None) else {
        return Ok(false);
    };
    let mut at = tree
        .root_node()
        .descendant_for_byte_range(site.start_byte as usize, site.end_byte as usize);
    while let Some(node) = at {
        if node.kind() == "function_item" {
            return Ok(node
                .child_by_field_name("name")
                .and_then(|n| source.get(n.byte_range()))
                == Some(caller));
        }
        at = node.parent();
    }
    Ok(false)
}

fn matches_scope(
    db: &Connection,
    owner: &Owner,
    edge: Option<EdgeScope<'_>>,
) -> Result<bool, AnswerError> {
    match edge {
        Some(EdgeScope::ImportIn(module)) => Ok(module.split_whitespace().all(|word| {
            owner
                .record
                .site
                .path
                .split(|c: char| !c.is_alphanumeric())
                .any(|part| part.eq_ignore_ascii_case(word))
        })),
        Some(EdgeScope::CallInside(caller)) => inside_caller(db, owner, caller),
        None => Ok(true),
    }
}

pub(super) fn edge_citation(
    store: &SqliteStore,
    scope: &CodeScope,
    name: &str,
    argument: Option<&str>,
    edge: Option<crate::application::answers::EdgeScope<'_>>,
) -> Result<Option<crate::application::answers::Citation>, AnswerError> {
    use crate::application::answers::{Citation, GraphCitation};
    use crate::domain::github::source::pinned_line_url;
    let role = if matches!(edge, Some(EdgeScope::ImportIn(_))) {
        "import"
    } else {
        "call"
    };
    let mut db = store.read().map_err(|_| AnswerError::Storage)?;
    let tx = db.transaction().map_err(storage)?;
    let mut stmt = tx
        .prepare(
            "SELECT o.root,p.revision,s.id,o.record
        FROM github_current_eligible e JOIN github_repositories r ON r.id=e.repository_id
        JOIN github_graph_publications p ON (p.repository_id,p.branch)=(e.repository_id,e.branch)
        JOIN source_snapshots s ON s.collection=e.collection AND s.revision=p.revision
            AND s.tracked_ref='refs/heads/' || e.branch AND s.phase='published'
        JOIN github_graph_occurrences o ON (o.repository_id,o.branch)=(p.repository_id,p.branch)
        WHERE (e.repository_id,e.branch)=(?1,?2) AND r.current_code AND r.code_graph
        AND EXISTS (SELECT 1 FROM json_each(p.roots) root WHERE root.value->>'path'=o.root)
        AND p.profile=?3 AND p.coverage='published' AND o.name=?4 AND o.record->>'role'=?5
        ORDER BY o.root,o.ordinal LIMIT 129",
        )
        .map_err(storage)?;
    let mut rows = stmt
        .query(params![
            scope.repository_id,
            scope.branch,
            PROFILE,
            name,
            role
        ])
        .map_err(storage)?;
    let mut found = None;
    let mut count = 0;
    while let Some(row) = rows.next().map_err(storage)? {
        count += 1;
        if count > 128 {
            return Ok(None);
        }
        let owner = Owner {
            repository: scope.repository_id,
            branch: scope.branch.clone(),
            root: row.get(0).map_err(storage)?,
            revision: row.get(1).map_err(storage)?,
            publication: row.get(2).map_err(storage)?,
            record: parse(&row.get::<_, String>(3).map_err(storage)?)?,
        };
        let occurrence = &owner.record;
        if occurrence.name != name || occurrence.role != role {
            return Ok(None);
        }
        let Some(excerpt) = passage(&tx, &owner, &occurrence.site, name)? else {
            return Ok(None);
        };
        if !matches_scope(&tx, &owner, edge)? {
            continue;
        }
        let quote = if role == "import" {
            occurrence.name.clone()
        } else {
            let Some(quote) = call_quote(&excerpt, occurrence) else {
                return Ok(None);
            };
            quote.to_owned()
        };
        if argument.is_some_and(|arg| !argument_matches(&quote, arg)) {
            continue;
        }
        let verified = match (occurrence.resolution.as_str(), &occurrence.target) {
            ("unresolved", None) => true,
            ("resolved", Some(target)) => passage(&tx, &owner, target, name)?.is_some(),
            _ => false,
        };
        if found.is_some() || !verified {
            return Ok(None);
        }
        let line_url = pinned_line_url(
            &occurrence.site,
            &owner.revision,
            occurrence.site.start_line,
            occurrence.site.end_line,
        );
        found = Some(Citation {
            evidence: excerpt.evidence,
            quote,
            line_url,
            workflow_run: None,
            comparison: None,
            graph: Some(GraphCitation {
                root: owner.root,
                profile: PROFILE.into(),
                hit: owner.record,
            }),
        });
    }
    Ok(found)
}

#[cfg(test)]
mod call_tests {
    use super::argument_matches;
    #[test]
    fn selector_matches_only_inside_the_arguments_at_identifier_boundaries() {
        assert!(argument_matches(
            "search(&input.into().earliest(true))",
            "earliest(true)"
        ));
        assert!(!argument_matches("earliest(true)", "earliest(true)"));
        assert!(!argument_matches(
            "search(&input.not_earliest(true))",
            "earliest(true)"
        ));
        assert!(!argument_matches("search(&self.input)", "earliest(true)"));
    }
}

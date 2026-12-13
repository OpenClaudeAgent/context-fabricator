//! Deduplicate and diversify the prioritized pool using immutable document ranges.
use crate::application::answers::{AnswerError, EvidenceStore, Excerpt, MAX_SOURCES, SearchQuery};

pub(super) fn assemble(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    ranked: &[Excerpt],
    formulated: bool,
) -> Result<Vec<Excerpt>, AnswerError> {
    let diversify = formulated || query.is_scoped_prose();
    let mut selected = Vec::with_capacity(MAX_SOURCES);
    let mut remaining = ranked.iter();
    for candidate in remaining.by_ref() {
        if covered(&selected, candidate) {
            continue;
        }
        selected.push(candidate.clone());
        if selected.len() == MAX_SOURCES {
            break;
        }
    }
    // A signature at a chunk boundary can leave its body outside the shortlist.
    // Reserve at most one slot for that continuation before varying file order.
    if query.is_scoped_prose() {
        let body = selected
            .iter()
            .take(MAX_SOURCES - 1)
            .filter(|head| super::anchors::ends_at_named_signature(query, head))
            .find_map(|head| {
                remaining
                    .as_slice()
                    .iter()
                    .find(|next| adjacent(head, next) && !covered(&selected, next))
            })
            .cloned();
        if let Some(body) = body {
            selected.truncate(MAX_SOURCES - 1);
            selected.push(body);
        }
    }
    if diversify {
        selected = diversify_order(selected);
        if selected.len() == MAX_SOURCES {
            return Ok(selected);
        }
    }

    // Literal searches keep adjacent lines near the first two hits. For prose,
    // neighbors fill only otherwise unused slots.
    let anchors: Vec<_> = selected
        .iter()
        .take(2)
        .filter(|e| e.evidence.location.is_some())
        .map(|e| e.evidence.clone())
        .collect();
    if !anchors.is_empty() {
        let mut at = if diversify {
            selected.len()
        } else {
            selected.len().min(2)
        };
        for neighbor in store.following(&anchors, query.scope())? {
            if at == MAX_SOURCES {
                break;
            }
            if !covered(&selected, &neighbor) {
                selected.insert(at, neighbor);
                at += 1;
            }
        }
    }
    selected.truncate(MAX_SOURCES);
    Ok(selected)
}

// Diversify the presentation of the selected evidence. A lower-ranked file
// must never evict a distinct range just because it is in the same file.
fn diversify_order(shortlist: Vec<Excerpt>) -> Vec<Excerpt> {
    let mut front = Vec::with_capacity(shortlist.len());
    let mut deferred = Vec::new();
    for candidate in shortlist {
        if front
            .iter()
            .filter(|other| same_document(other, &candidate))
            .count()
            >= 2
        {
            deferred.push(candidate);
        } else {
            front.push(candidate);
        }
    }
    front.extend(deferred);
    front
}

pub(super) fn same_document(a: &Excerpt, b: &Excerpt) -> bool {
    let (x, y) = (&a.evidence, &b.evidence);
    a.repository_id == b.repository_id
        && x.source == y.source
        && x.revision == y.revision
        && x.tracked_ref == y.tracked_ref
        && x.kind == y.kind
}

pub(super) fn covered(kept: &[Excerpt], candidate: &Excerpt) -> bool {
    kept.iter().any(|other| {
        if !same_document(other, candidate) {
            return false;
        }
        match (&other.evidence.location, &candidate.evidence.location) {
            (Some(left), Some(right)) => {
                left.blob == right.blob
                    && left.path == right.path
                    && left.start_byte <= right.start_byte
                    && right.end_byte <= left.end_byte
            }
            (None, None) => true,
            _ => false,
        }
    })
}

pub(super) fn adjacent(a: &Excerpt, b: &Excerpt) -> bool {
    same_document(a, b)
        && matches!((&a.evidence.location, &b.evidence.location), (Some(x),Some(y))
        if x.path == y.path && x.blob == y.blob && x.end_byte == y.start_byte && y.end_byte > y.start_byte)
}

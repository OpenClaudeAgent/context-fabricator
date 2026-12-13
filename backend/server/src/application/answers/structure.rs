//! Add structural code evidence before the shared passage selection.

use crate::application::telemetry::Event;

use super::{AnswerError, EvidenceStore, Excerpt, JavaEvidence, SearchQuery};
use super::{graph_context, python_definition};

#[derive(Default)]
pub(super) struct Enrichment {
    pub(super) event: Option<Event>,
    pub(super) implementation_lines: Option<[(usize, usize); 2]>,
}

pub(super) fn enrich(
    evidence: &dyn EvidenceStore,
    query: &SearchQuery,
    ranked: &mut Vec<Excerpt>,
) -> Result<Enrichment, AnswerError> {
    if let Some(section) = evidence.readme_section(query)? {
        if let Some(index) = ranked
            .iter()
            .position(|p| p.evidence.same_evidence(&section))
        {
            ranked[..=index].rotate_right(1);
        } else if let Some(extra) = evidence.excerpts(&[section], query.scope())?.pop() {
            ranked.insert(0, extra);
        }
    }
    let graph = graph_context::resolve_passages(evidence, query)?;
    let (additions, enrichment) = if graph.is_empty() {
        java(evidence, query)?
    } else {
        (
            graph,
            Enrichment {
                event: Some(Event::RustGraphPassagesSelected),
                implementation_lines: None,
            },
        )
    };
    python_definition::prioritize(evidence, query, ranked)?;

    if additions.is_empty() {
        return Ok(enrichment);
    }
    let mut combined: Vec<Excerpt> = Vec::with_capacity(additions.len() + ranked.len());
    for passage in additions.into_iter().chain(ranked.drain(..)) {
        if !combined.iter().any(|earlier| {
            earlier.repository_id == passage.repository_id
                && earlier.evidence.same_evidence(&passage.evidence)
        }) {
            combined.push(passage);
        }
    }
    *ranked = combined;
    Ok(enrichment)
}

fn java(
    evidence: &dyn EvidenceStore,
    query: &SearchQuery,
) -> Result<(Vec<Excerpt>, Enrichment), AnswerError> {
    let JavaEvidence {
        passages,
        class_local,
        implementation_lines,
    } = evidence.java_evidence(query)?;
    if passages.is_empty() {
        return Ok((passages, Enrichment::default()));
    }
    let event = if class_local {
        Event::NamedJavaClassPassagesSelected
    } else {
        Event::ExactJavaMethodPassagesSelected
    };
    Ok((
        passages,
        Enrichment {
            event: Some(event),
            implementation_lines,
        },
    ))
}

#[cfg(test)]
mod tests;

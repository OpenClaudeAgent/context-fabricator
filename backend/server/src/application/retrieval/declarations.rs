use crate::{
    application::SearchHit,
    domain::declarations::{declares_identifier, supports_declaration_scan},
};

/// Select one recognized declaration per explicit identifier in question order.
pub(crate) fn preferred_declarations<'a>(
    candidates: &'a [(SearchHit, String)],
    identifiers: &[&str],
) -> Vec<&'a SearchHit> {
    let supported: Vec<_> = candidates
        .iter()
        .filter(|(hit, _)| {
            hit.location
                .as_ref()
                .is_some_and(|location| supports_declaration_scan(&location.path))
        })
        .collect();
    identifiers
        .iter()
        .filter_map(|identifier| {
            supported
                .iter()
                .find(|(_, content)| declares_identifier(content, identifier))
                .map(|(hit, _)| hit)
        })
        .collect()
}

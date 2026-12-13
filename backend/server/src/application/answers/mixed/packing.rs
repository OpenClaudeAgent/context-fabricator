use ctxfab_inference::generation::{GenerationResult, PassagePacking};

use super::{ContextScope, Sources};
use crate::application::answers::{Draft, EvidenceReview};

impl Sources {
    pub(in crate::application::answers) fn passage_packing(&self) -> PassagePacking {
        let count = self.order.len();
        if matches!(
            self.context_scope,
            ContextScope::Ordinary | ContextScope::Pinned
        ) && self.current_code_head().is_some()
        {
            PassagePacking::RankPrefixFirst(count)
        } else {
            PassagePacking::Compact(count)
        }
    }

    // Only current code from one immutable scope can be repacked. Mixed families
    // retain their fair interleave and comparison-specific admission rules.
    pub(super) fn packing_order(&self, count: usize) -> Vec<usize> {
        let mut indices: Vec<_> = (0..self.order.len()).collect();
        if self.context_scope == ContextScope::RootReadme {
            indices[..count]
                .sort_unstable_by_key(|&index| self.code[index].evidence.passage_start());
            return indices;
        }
        if count == indices.len() || self.current_code_head().is_none() {
            return indices;
        }
        let sizes: Vec<_> = self.code.iter().map(|excerpt| excerpt.text.len()).collect();
        pack_indices(&sizes, count)
    }

    pub(in crate::application::answers) fn apply_packing(
        &mut self,
        result: &GenerationResult<Draft>,
        review: Option<&mut EvidenceReview>,
    ) -> usize {
        let count = result.evidence_count;
        if result.optional_context {
            count
        } else {
            self.apply_compaction(count, review)
        }
    }

    pub(super) fn apply_compaction(
        &mut self,
        count: usize,
        review: Option<&mut EvidenceReview>,
    ) -> usize {
        let indices = self.packing_order(count);
        if indices.iter().copied().eq(0..indices.len()) {
            return count;
        }
        if let Some(review) = review {
            review.reorder_slots(&indices);
        }
        let mut original: Vec<_> = self.code.drain(..).map(Some).collect();
        self.code = indices
            .iter()
            .filter_map(|&index| original[index].take())
            .collect();
        // All entries are Code(0..n), now pointing at the exact rendered order.
        count
    }
}

fn pack_indices(sizes: &[usize], count: usize) -> Vec<usize> {
    let mut remaining: Vec<_> = (0..sizes.len()).collect();
    let mut omitted = Vec::new();
    while remaining.len() > count.max(1) {
        let position = (1..remaining.len())
            .max_by_key(|&i| (sizes[remaining[i]], i))
            .unwrap_or(0);
        omitted.push(remaining.remove(position));
    }
    remaining.extend(omitted);
    remaining
}

#[cfg(test)]
mod tests {
    use super::super::Source;
    use super::*;
    use crate::application::{SearchHit, SearchQuery, answers::Excerpt};
    use serde_json::Value;

    #[test]
    fn rendered_compact_ids_and_validation_order_refer_to_the_same_passages()
    -> Result<(), Box<dyn std::error::Error>> {
        let code = ["top", "long secondary passage", "tail"]
            .into_iter()
            .map(|text| Excerpt {
                evidence: SearchHit {
                    source: text.into(),
                    title: text.into(),
                    revision: "pin".into(),
                    kind: "current".into(),
                    tracked_ref: Some("refs/heads/main".into()),
                    access: "available",
                    location: None,
                },
                text: text.into(),
                repository_id: Some(7),
            })
            .collect();
        let mut sources = Sources {
            code,
            changes: vec![],
            runs: vec![],
            searched_history: false,
            searched_actions: false,
            implementation_lines: None,
            context_scope: ContextScope::Ordinary,
            requires_attempt: false,
            order: (0..3).map(Source::Code).collect(),
        };
        let query =
            SearchQuery::parse_scoped("What does the tail show?", Some(7), Some("main".into()))?;
        let mut review = sources.review(&query, Vec::new(), false);
        let prompt: Value = serde_json::from_str(
            &sources
                .prompt(&query, "en", 2, false, false)
                .ok_or("distinct compact layout")?
                .text,
        )?;
        assert_eq!(prompt["passages"][1]["id"], 2);
        assert_eq!(prompt["passages"][1]["text"], "tail");
        assert_eq!(sources.apply_compaction(2, Some(&mut review)), 2);
        assert_eq!(sources.code[1].text, "tail");
        review.unverified(2, &[2].into_iter());
        let value = serde_json::to_value(review)?;
        assert_eq!(value["candidates"][1]["slot"], 3);
        assert_eq!(value["candidates"][2]["slot"], 2);
        Ok(())
    }

    #[test]
    fn a_large_middle_passage_can_yield_to_two_later_passages() {
        assert_eq!(pack_indices(&[100, 900, 190, 140], 3), [0, 2, 3, 1]);
        assert_eq!(pack_indices(&[100, 900, 190, 140], 4), [0, 1, 2, 3]);
        assert_eq!(pack_indices(&[10, 10, 10], 2), [0, 1, 2]);
    }
}

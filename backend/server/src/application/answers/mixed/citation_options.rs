//! Keep execution policy outside the user message. Structural ranges can
//! restrict only passages from the same pinned file as the selected head.
use std::ops::RangeInclusive;

use ctxfab_inference::generation::LineCitationOptions;
use serde_json::Value;

pub(super) fn line_citation_options(
    passages: &[Value],
    implementation: Option<[(usize, usize); 2]>,
    review: bool,
) -> LineCitationOptions {
    let mut options = LineCitationOptions::default();
    options.resolution.review_findings = review;
    options.resolution.relocate_within_file = implementation.is_some() || review;
    if let (Some(ranges), Some(head)) = (implementation, passages.first()) {
        options.windows = passages
            .iter()
            .map(|p| window(&head["source"], &p["source"], ranges))
            .collect();
    }
    options
}

fn window(
    head: &Value,
    source: &Value,
    ranges: [(usize, usize); 2],
) -> Option<RangeInclusive<u64>> {
    if source["path"].as_str()? != head["path"].as_str()?
        || source["revision"].as_str()? != head["revision"].as_str()?
    {
        return None;
    }
    let first = source["startLine"].as_u64()?;
    let last = source["endLine"].as_u64()?;
    let mut visible: Option<RangeInclusive<u64>> = None;
    for (start, end) in ranges {
        let start = u64::try_from(start).ok()?;
        let end = u64::try_from(end).ok()?;
        if first <= end && last >= start {
            visible = Some(match visible {
                Some(previous) => start.min(*previous.start())..=end.max(*previous.end()),
                None => start..=end,
            });
        }
    }
    visible
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn delegated_windows_preserve_both_spans_and_respect_the_pinned_file() {
        let source = |path, revision, first, last| json!({"source":{"path":path,"revision":revision,"startLine":first,"endLine":last}});
        let passages = [
            source("service.kt", "a", 10, 12),
            source("service.kt", "a", 20, 26),
            source("service.kt", "a", 13, 14),
            source("other.kt", "a", 11, 13),
            source("service.kt", "a", 32, 37),
            source("service.kt", "b", 11, 13),
            source("service.kt", "a", 1, 32),
        ];
        let options = line_citation_options(&passages, Some([(11, 13), (23, 25)]), false);
        assert_eq!(
            options.windows,
            [
                Some(11..=13),
                Some(23..=25),
                Some(11..=13),
                None,
                None,
                None,
                Some(11..=25)
            ]
        );
        assert!(options.resolution.relocate_within_file);
        assert!(!options.resolution.review_findings);
    }
}

//! Source ranges for visible Markdown headings.

use std::ops::Range;

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

pub(crate) fn matching_heading(terms: &[String], text: &str) -> Option<Range<usize>> {
    let terms: Vec<_> = terms.iter().map(|term| term.to_lowercase()).collect();
    let mut seen_heading = false;
    let mut active = false;
    let mut rendered = String::new();
    let mut best = None;
    let mut best_score = 0;
    for (event, span) in Parser::new(text).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                active = seen_heading || level != HeadingLevel::H1;
                seen_heading = true;
                rendered.clear();
            }
            Event::Text(text) | Event::Code(text) if active => rendered.push_str(&text),
            Event::SoftBreak | Event::HardBreak if active => rendered.push(' '),
            Event::End(TagEnd::Heading(_)) if active => {
                active = false;
                let words: Vec<_> = rendered
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|word| !word.is_empty())
                    .collect();
                // Require the complete heading. A common word such as "the" alone
                // does not make an unrelated section relevant.
                if words.iter().any(|word| word.chars().count() >= 4)
                    && words
                        .iter()
                        .all(|word| terms.contains(&word.to_lowercase()))
                {
                    match words.len().cmp(&best_score) {
                        std::cmp::Ordering::Greater => {
                            best_score = words.len();
                            best = Some(span);
                        }
                        std::cmp::Ordering::Equal => best = None,
                        std::cmp::Ordering::Less => {}
                    }
                }
            }
            _ => {}
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn locates_the_complete_visible_heading_and_ignores_title_and_fenced_text() {
        let text = "# Project Guide\n\nPréface\n\n```md\n## Install locally\n```\n\n## Install `Locally`\n";
        let section = matching_heading(&terms(&["INSTALL", "locally"]), text);
        assert_eq!(
            section.and_then(|span| text.get(span)),
            Some("## Install `Locally`\n")
        );
        assert!(matching_heading(&terms(&["project", "guide"]), text).is_none());
        assert!(matching_heading(&terms(&["install"]), text).is_none());
    }

    #[test]
    fn requires_a_unique_top_scoring_heading() {
        let text = "## Search index\n\n## Search cache\n\n## Offline search index\n";
        assert!(matching_heading(&terms(&["search", "index", "cache"]), text).is_none());
        let section = matching_heading(&terms(&["offline", "search", "index", "cache"]), text);
        assert_eq!(
            section.and_then(|span| text.get(span)),
            Some("## Offline search index\n")
        );
    }
}

//! Choose a contiguous source window with several independent lexical matches.
use std::{collections::BTreeSet, ops::Range};

pub(super) struct Window {
    pub bytes: Range<usize>,
}

// Only used after the worker rejects the full ranked context.
const WINDOW_LINES: usize = 42;

fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_lowercase)
}

pub(super) fn window(question: &str, text: &str) -> Option<Window> {
    let lines: Vec<_> = text.split_inclusive('\n').collect();
    if lines.len() <= WINDOW_LINES {
        return None;
    }
    let terms: BTreeSet<_> = tokens(question).collect();
    let mut offsets = vec![0];
    let mut matches = Vec::new();
    for line in lines {
        offsets.push(offsets.last()? + line.len());
        matches.push(
            tokens(line)
                .filter(|term| terms.contains(term))
                .collect::<BTreeSet<_>>(),
        );
    }
    // Prefer distinct matches, then the window that keeps more context on
    // both sides of them. Ties stay in source order.
    let mut best = None;
    for (start, slice) in matches.windows(WINDOW_LINES).enumerate() {
        let distinct: BTreeSet<_> = slice.iter().flatten().collect();
        if distinct.is_empty() {
            continue;
        }
        let margin = slice.iter().take_while(|line| line.is_empty()).count().min(
            slice
                .iter()
                .rev()
                .take_while(|line| line.is_empty())
                .count(),
        );
        let score = (distinct.len(), margin);
        if best.is_none_or(|(previous, _)| score > previous) {
            best = Some((score, start));
        }
    }
    let (_, start) = best?;
    Some(Window {
        bytes: offsets[start]..offsets[start + WINDOW_LINES],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_source_range_preserves_utf8_and_neighbouring_lines() -> Result<(), &'static str> {
        let mut lines = vec!["é\r\n"; 90];
        lines[44] = "threshold = 5\r\n";
        lines[45] = "interval = threshold\r\n";
        lines[46] = "emit(interval)\r\n";
        let text = lines.concat();
        let window = window("threshold interval", &text).ok_or("two matching terms")?;
        let first = text[..window.bytes.start].lines().count();
        let end = text[..window.bytes.end].lines().count();
        assert!(first > 0);
        assert_eq!(&text[window.bytes], lines[first..end].concat());
        assert!(end > 46);
        assert!(super::window("unrelated", &text).is_none());
        Ok(())
    }
}

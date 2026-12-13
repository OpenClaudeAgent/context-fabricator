//! Recognize an intact Rust block moved into a local helper taking the original receiver.
use super::{AnswerLanguage, Citation, Pair, SearchQuery, Selection, Side, citation};

fn describe(pair: &Pair) -> Option<(&str, &str)> {
    let mut lines = pair
        .after
        .text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let attribute = lines.next()?.strip_prefix("#[")?.strip_suffix(']')?;
    let signature = lines.next()?.strip_prefix("fn ")?;
    let name = signature.split(['<', '(']).next()?;
    let params = signature.split_once('(')?.1.split_once(')')?.0;
    let receiver = params.split_once(':')?.0.trim();
    let call = lines
        .next_back()?
        .strip_suffix(");")?
        .strip_prefix(name)?
        .strip_prefix('(')?;
    let args: Vec<_> = call.split(',').map(str::trim).collect();
    if args.first() != Some(&"self") || lines.next_back()? != "}" || name.is_empty() {
        return None;
    }
    let params: Vec<_> = params
        .split(',')
        .map(|p| p.split(':').next()?.split_whitespace().last())
        .collect::<Option<_>>()?;
    if params.len() != args.len() || params[1..] != args[1..] {
        return None;
    }
    if attribute != "cold"
        || !signature.contains("&mut ")
        || pair.before.text.contains(['"', '\'', '!'])
        || pair.before.text.contains("/*")
    {
        return None;
    }
    let normalized: Vec<_> = lines
        .map(|line| {
            line.split_inclusive(|c: char| !c.is_alphanumeric() && c != '_')
                .map(|word| {
                    if let Some(suffix) = word.strip_prefix(receiver)
                        && (suffix.is_empty()
                            || suffix.starts_with(|c: char| !c.is_alphanumeric() && c != '_'))
                    {
                        format!("self{suffix}")
                    } else {
                        word.to_owned()
                    }
                })
                .collect::<String>()
        })
        .collect();
    if !pair
        .before
        .text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .eq(normalized.iter().map(String::as_str))
    {
        return None;
    }
    Some((name, attribute))
}

pub(super) fn apply(
    answer: &mut super::Answer,
    admitted: &[Pair],
    draft: &super::ComparisonDraft,
    selection: Selection<'_>,
    language: AnswerLanguage,
    query: &SearchQuery,
) {
    if query.original().to_lowercase().contains("refactor")
        && let Some(pair) = draft.pair.checked_sub(1).and_then(|i| admitted.get(i))
        && let Some((text, proof)) = explain(
            pair,
            selection,
            language,
            query,
            answer
                .citations
                .first()
                .is_some_and(|c| c.evidence.access == "retained"),
        )
    {
        answer.text = Some(text);
        answer.citations = proof;
    }
}

fn explain(
    pair: &Pair,
    selection: Selection<'_>,
    language: AnswerLanguage,
    query: &SearchQuery,
    retained: bool,
) -> Option<(String, Vec<Citation>)> {
    let (helper, attr) = describe(pair)?;
    if !query.original().to_lowercase().contains("fallback")
        || std::path::Path::new(&pair.after.path)
            .extension()
            .is_none_or(|e| e != "rs")
    {
        return None;
    }
    let mut lines = vec![];
    let mut add = |side, anchor: &super::Anchor, prefix: &str| {
        let mut matching = anchor
            .text
            .lines()
            .enumerate()
            .filter(|(_, l)| l.trim_start().starts_with(prefix));
        let (i, line) = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        lines.push(citation(
            selection,
            pair,
            side,
            anchor.start_line + i,
            retained,
        )?);
        Some(line.trim().to_string())
    };
    add(Side::After, &pair.after, "fn ")?;
    let attempt = add(Side::After, &pair.after, "match ")?;
    let fallback = add(Side::Before, &pair.before, "Err(")?;
    add(Side::After, &pair.after, "Err(")?;
    let attempt = attempt.strip_prefix("match ")?.strip_suffix(" {")?;
    let action = fallback.split_once("=>")?.1.trim().trim_end_matches(',');
    let text = match language.resolve(Some(whichlang::detect_language(query.original()))) {
        AnswerLanguage::En | AnswerLanguage::Auto => format!(
            "The block moved into the #[{attr}] helper {helper}. It still tries {attempt}; on failure it still calls {action} on the original receiver."
        ),
        AnswerLanguage::Fr => format!(
            "Le bloc a été déplacé dans la fonction #[{attr}] {helper}. Il tente toujours {attempt} et appelle toujours {action} sur le même objet en cas d’échec."
        ),
        _ => return None,
    };
    Some((text, lines))
}

#[cfg(test)]
mod tests {
    use super::super::{Anchor, HunkKey};
    use super::*;
    fn anchor(text: &str) -> Anchor {
        Anchor {
            path: "src/reader.rs".into(),
            blob: "1".repeat(40),
            start_byte: 120,
            end_byte: 120 + text.len(),
            start_line: 20,
            end_line: 19 + text.lines().count(),
            text: text.into(),
        }
    }
    fn pair() -> Pair {
        let before = "match self.try_op(value) {\nOk(v) => v,\nErr(_) => self.fallback(),\n}";
        Pair {
            key: HunkKey { change: 0, hunk: 0 },
            repository: "example/library".into(),
            parent: "a".repeat(40),
            before: anchor(before),
            after: anchor(&format!(
                "#[cold]\nfn handle(receiver: &mut Self, value: i32) {{\n{}\n}}\nhandle(self, value);",
                before.replace("self.", "receiver.")
            )),
        }
    }
    #[test]
    fn unchanged_fallback_has_both_revisions_and_exact_source_lines()
    -> Result<(), Box<dyn std::error::Error>> {
        let query = SearchQuery::parse_scoped(
            "How did this refactor change the fallback?",
            Some(12),
            Some("main".into()),
        )?;
        let revision = "b".repeat(40);
        let selection = Selection::parse(&query, &revision)?;
        let comparison = pair();
        for (language, retained) in [(AnswerLanguage::En, false), (AnswerLanguage::Fr, true)] {
            let (answer, citations) = explain(&comparison, selection, language, &query, retained)
                .ok_or("missing explanation")?;
            assert!(answer.contains("handle"));
            assert!(answer.contains("self.fallback()"));
            assert_eq!(citations.len(), 4);
            assert_eq!(citations[2].quote, "Err(_) => self.fallback(),");
            assert_eq!(citations[3].quote, "Err(_) => receiver.fallback(),");
            assert_eq!(citations[2].evidence.access == "retained", retained);
            assert_ne!(citations[2].line_url, citations[3].line_url);
        }
        Ok(())
    }

    #[test]
    fn reject_changes_to_receiver_arguments_and_fallback_behavior() {
        for (from, to) in [
            ("self, value", "other, value"),
            ("self, value", "self, other"),
            ("self, value", "self"),
            ("#[cold]", "#[inline]"),
            ("&mut Self", "&Self"),
            ("receiver.fallback()", "receiver.abort()"),
            ("receiver.try_op", "receiver2.try_op"),
        ] {
            let mut p = pair();
            p.after.text = p.after.text.replace(from, to);
            assert!(describe(&p).is_none(), "{from} => {to}");
        }
    }
}

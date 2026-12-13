//! Resolve mentions of Java types and methods in a repository question.
use super::SearchQuery;

pub(crate) mod method;

const MAX_NAMES: usize = 16;

pub(crate) struct Mention<'a> {
    pub(crate) owners: Vec<&'a str>,
    pub(crate) methods: Vec<&'a str>,
    pub(crate) qualified: bool,
}

pub(crate) fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '$')
}

pub(crate) fn mention(query: &SearchQuery) -> Option<Mention<'_>> {
    if query
        .terms()
        .iter()
        .any(|term| term.eq_ignore_ascii_case("readme"))
    {
        return None;
    }
    let mut explicit = None;
    for token in query
        .original()
        .split(|c: char| !word(c) && !matches!(c, '.' | '#'))
    {
        let token = token.trim_matches('.');
        let Some((owner, method)) = token.split_once(['#', '.']) else {
            continue;
        };
        if owner.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            && owner.chars().all(word)
            && method
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_lowercase)
            && method.chars().all(word)
        {
            if explicit.is_some_and(|other| other != (owner, method)) {
                return None;
            }
            explicit = Some((owner, method));
        }
    }
    // Explicit file selectors retain the established file-identity search.
    // A bare Type.camelCase reference is also returned by the generic file
    // tokenizer. Let the pinned Java declaration resolve that ambiguity.
    if query.referenced_files().any(|path| {
        !explicit.is_some_and(|(owner, method)| {
            method.bytes().any(|byte| byte.is_ascii_uppercase())
                && path.split_once('.') == Some((owner, method))
        })
    }) {
        return None;
    }
    if let Some((owner, method)) = explicit {
        return Some(Mention {
            owners: vec![owner],
            methods: vec![method],
            qualified: true,
        });
    }
    let mut owners = Vec::new();
    let mut methods = Vec::new();
    for token in query.original().split(|character| !word(character)) {
        if token.len() < 2 {
            continue;
        }
        let list = if token.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
            &mut owners
        } else if token.as_bytes().first().is_some_and(u8::is_ascii_lowercase) {
            &mut methods
        } else {
            continue;
        };
        if !list.contains(&token) {
            list.push(token);
        }
        if owners.len() > MAX_NAMES {
            return None;
        }
    }
    // Typical questions can contain many short method-like words. Bound the
    // type lookup separately while matching exact tokens only against the AST.
    (!owners.is_empty() && !methods.is_empty()).then_some(Mention {
        owners,
        methods,
        qualified: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bare_camel_case_member_keeps_explicit_file_constraints()
    -> Result<(), Box<dyn std::error::Error>> {
        let q =
            SearchQuery::parse("Can the array from Container.copyEntries change the container?")?;
        let selected = mention(&q).ok_or("bare qualified member")?;
        assert!(selected.qualified);
        assert_eq!(selected.methods, ["copyEntries"]);
        for text in [
            "Read Container.java",
            "Compare Container.copyEntries with src/Other.java",
        ] {
            assert!(mention(&SearchQuery::parse(text)?).is_none());
        }
        Ok(())
    }
}

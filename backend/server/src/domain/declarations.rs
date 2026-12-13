//! Lexical recognition of simple source declarations in indexed passages.

fn identifier_character(character: char) -> bool {
    character == '_' || character.is_alphanumeric()
}

pub(crate) fn supports_declaration_scan(path: &str) -> bool {
    matches!(
        std::path::Path::new(path)
            .extension()
            .and_then(std::ffi::OsStr::to_str),
        Some("rs" | "swift" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "go" | "zig")
    )
}

pub(crate) fn declares_identifier(content: &str, identifier: &str) -> bool {
    content.lines().any(|line| {
        let line = line.trim_start();
        let line = line
            .strip_prefix("pub(")
            .and_then(|visibility| visibility.split_once(')'))
            .map_or(line, |(_, definition)| definition.trim_start());
        let prefix_end = line
            .find(['"', '\'', '/', '*', '=', '{', '}', '#'])
            .unwrap_or(line.len());
        let mut terms = line[..prefix_end]
            .split(|character: char| !identifier_character(character))
            .filter(|term| !term.is_empty());
        terms
            .find(|term| {
                !matches!(
                    *term,
                    "pub"
                        | "private"
                        | "internal"
                        | "public"
                        | "package"
                        | "fileprivate"
                        | "export"
                        | "declare"
                        | "async"
                        | "unsafe"
                        | "final"
                )
            })
            .is_some_and(|term| {
                matches!(
                    term,
                    "const"
                        | "static"
                        | "let"
                        | "var"
                        | "fn"
                        | "func"
                        | "function"
                        | "struct"
                        | "class"
                        | "enum"
                        | "trait"
                        | "interface"
                )
            })
            && terms.next().is_some_and(|term| term == identifier)
    })
}

/// Lexical hint for ranking only. Recognize a single-line function signature
/// including a possible receiver. Never use this to establish a citation.
pub(crate) fn callable(line: &str) -> Option<&str> {
    let mut line = line.trim_start();
    while let Some((modifier, rest)) = line.split_once(char::is_whitespace) {
        if !matches!(
            modifier,
            "pub" | "public" | "private" | "export" | "default" | "async" | "static"
        ) {
            break;
        }
        line = rest.trim_start();
    }
    let (keyword, mut rest) = line.split_once(char::is_whitespace)?;
    if !matches!(keyword, "def" | "fn" | "func" | "function") {
        return None;
    }
    rest = rest.trim_start();
    if keyword == "func" && rest.starts_with('(') {
        rest = rest.split_once(')')?.1.trim_start();
    }
    let (name, signature) = rest.split_once('(')?;
    let name = name.trim_end();
    signature.split_once(')')?;
    (!name.is_empty() && name.chars().all(identifier_character)).then_some(name)
}

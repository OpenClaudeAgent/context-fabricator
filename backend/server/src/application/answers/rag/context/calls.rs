//! One-hop calls within a single indexed file. A matching spelling in a
//! comment, a string or another revision cannot establish a link.
use super::{Excerpt, SearchQuery, anchors, selection};
use crate::application::answers::rust_syntax::nodes;
use tree_sitter::{Node, Parser, Tree};

fn parse(p: &Excerpt, text: &str) -> Option<Tree> {
    // Bound work for enriched passages and partially parsed fragments.
    if text.len() > 32 * 1024 {
        return None;
    }
    let path = &p.evidence.location.as_ref()?.path;
    let language = match path.rsplit_once('.')?.1 {
        "rs" => tree_sitter_rust::LANGUAGE,
        "py" => tree_sitter_python::LANGUAGE,
        "ts" | "js" | "mjs" | "cjs" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        "tsx" | "jsx" => tree_sitter_typescript::LANGUAGE_TSX,
        _ => return None,
    };
    let mut parser = Parser::new();
    parser.set_language(&language.into()).ok()?;
    let tree = parser.parse(text, None)?;
    (tree.root_node().descendant_count() <= 65536).then_some(tree)
}

fn field<'a>(node: Node<'_>, text: &'a str, name: &str) -> Option<&'a str> {
    text.get(node.child_by_field_name(name)?.byte_range())
}

fn definition(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "function_item" | "function_definition" | "function_declaration" | "method_definition"
    ) && node.child_by_field_name("body").is_some()
}

fn call<'a>(node: Node<'_>, text: &'a str) -> Option<&'a str> {
    if !matches!(node.kind(), "call_expression" | "call") {
        return None;
    }
    let callee = node.child_by_field_name("function")?;
    (callee.kind() == "identifier")
        .then(|| text.get(callee.byte_range()))
        .flatten()
}

fn same_file(a: &Excerpt, b: &Excerpt) -> bool {
    selection::same_document(a, b)
        && matches!((&a.evidence.location,&b.evidence.location),(Some(x),Some(y)) if x.blob == y.blob && x.path == y.path)
}

fn unique<'a>(mut hits: impl Iterator<Item = &'a Excerpt>) -> Option<&'a Excerpt> {
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

fn companion<'a>(
    head: &Excerpt,
    name: &str,
    body: Node<'_>,
    pool: &'a [Excerpt],
) -> Option<&'a Excerpt> {
    let calls: Vec<_> = nodes(body)
        .into_iter()
        .filter_map(|n| call(n, &head.text))
        .filter(|&other| other != name)
        .collect();
    let others = pool
        .iter()
        .filter(|p| same_file(head, p) && !head.evidence.same_evidence(&p.evidence));
    unique(others.clone().filter(|p| {
        calls.iter().any(|c| p.text.contains(c))
            && parse(p, &p.text).is_some_and(|tree| {
                nodes(tree.root_node()).into_iter().any(|node| {
                    definition(node)
                        && field(node, &p.text, "name").is_some_and(|n| calls.contains(&n))
                })
            })
    }))
    .or_else(|| {
        unique(others.filter(|p| {
            p.text.contains(name)
                && parse(p, &p.text).is_some_and(|tree| {
                    nodes(tree.root_node())
                        .into_iter()
                        .any(|node| call(node, &p.text) == Some(name))
                })
        }))
    })
}

// An enclosing implementation may close beyond the chunk. Only extend
// the parser input through consecutive retrieved ranges of the same blob.
// The matched declaration must still start inside the original passage.
fn with_followers(head: &Excerpt, pool: &[Excerpt]) -> String {
    let mut text = head.text.clone();
    let mut last = head;
    for _ in 0..2 {
        let Some(next) = pool.iter().find(|p| selection::adjacent(last, p)) else {
            break;
        };
        text.push_str(&next.text);
        last = next;
    }
    text
}

struct Symbol<'a> {
    owner: Option<&'a str>,
    name: String,
}

impl<'a> Symbol<'a> {
    fn from_word(question: &str, word: &'a str) -> Option<Self> {
        if word.len() < 3 {
            return None;
        }
        let (owner, name) = match word.rsplit_once("::") {
            Some((owner, method)) if !owner.is_empty() => (Some(owner), method),
            _ if word.contains('-') || anchors::named(question, word, false) => (None, word),
            _ => return None,
        };
        (name.len() >= 3).then(|| Self {
            owner,
            name: name.replace('-', "_"),
        })
    }

    fn matches(&self, node: Node<'_>, name: &str, text: &str) -> bool {
        if let Some(owner) = self.owner {
            return self.name == name
                && node.parent().and_then(|p| p.parent()).is_some_and(|item| {
                    item.kind() == "impl_item" && field(item, text, "type") == Some(owner)
                });
        }
        self.name == name || (self.name.contains('_') && self.name == name.trim_start_matches('_'))
    }
}

pub(super) fn related<'a>(
    query: &SearchQuery,
    pool: &'a [Excerpt],
) -> Option<(&'a Excerpt, Option<&'a Excerpt>)> {
    let question = query.original();
    let names: Vec<_> = question
        .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | ':'))
        .filter_map(|word| Symbol::from_word(question, word))
        .collect();
    let mut found = None;
    for (index, head) in pool.iter().enumerate() {
        if !names.iter().any(|n| head.text.contains(&n.name)) || !anchors::implementation(head) {
            continue;
        }
        let extended;
        let text = if names.iter().any(|n| n.owner.is_some()) {
            extended = with_followers(head, pool);
            extended.as_str()
        } else {
            &head.text
        };
        let Some(tree) = parse(head, text) else {
            continue;
        };
        for node in nodes(tree.root_node())
            .into_iter()
            .filter(|n| definition(*n) && n.start_byte() < head.text.len())
        {
            let Some(name) = field(node, &head.text, "name") else {
                continue;
            };
            if !names.iter().any(|n| n.matches(node, name, text)) {
                continue;
            }
            // The lead declaration can supply its own local helper even if
            // another file defines a homonym. Never pick a helper across files.
            let other = companion(head, name, node.child_by_field_name("body")?, pool);
            if index == 0 && other.is_some() {
                return Some((head, other));
            }
            if found.is_some() {
                return None;
            }
            found = Some((head, other));
        }
    }
    found
}

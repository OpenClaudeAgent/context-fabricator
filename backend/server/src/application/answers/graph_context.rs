//! Exact Rust names opt into structural candidate discovery on the local publications.
use super::{
    Answer, AnswerError, AnswerLanguage, AnswerMode, Answers, EvidenceStore, Excerpt, Request,
    SearchQuery,
};
use whichlang::Lang;

#[derive(Clone, Copy)]
pub enum EdgeScope<'a> {
    CallInside(&'a str),
    ImportIn(&'a str),
}

pub(super) fn scoped_edge(question: &str) -> Option<(&str, EdgeScope<'_>)> {
    let identifier =
        |name: &str| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    let mut parts = question.split('`');
    let prefix = parts.next()?.to_lowercase();
    let name = parts.next()?;
    if !identifier(name) {
        return None;
    }
    let tail = parts.next()?;
    if let Some(caller) = parts.next() {
        let ending = parts.next()?.to_lowercase();
        return (parts.next().is_none()
            && identifier(caller)
            && matches!(
                tail.trim().to_lowercase().as_str(),
                "call inside" | "call in" | "called from" | "invoked by"
            )
            && ["lead", "target", "definition", "resolve"]
                .iter()
                .any(|w| ending.contains(w)))
        .then_some((name, EdgeScope::CallInside(caller)));
    }
    let tail = tail.trim();
    let module = ["import used by ", "import in ", "import from "]
        .iter()
        .find_map(|prefix| tail.strip_prefix(prefix))?
        .trim_end_matches(['?', '.'])
        .trim()
        .trim_start_matches("the ");
    (prefix.contains("definition")
        && !module.is_empty()
        && module.split_whitespace().all(identifier))
    .then_some((name, EdgeScope::ImportIn(module)))
}

pub(super) fn describe_edge(
    citation: &super::Citation,
    scope: EdgeScope<'_>,
    language: AnswerLanguage,
) -> Option<String> {
    let edge = &citation.graph.as_ref()?.hit;
    let target = edge.target.as_ref()?;
    let symbol = edge.qualified_name.as_ref()?;
    let site = format!("{}:{}", edge.site.path, edge.site.start_line);
    let definition = format!("{}:{}", target.path, target.start_line);
    match (language, scope) {
        (AnswerLanguage::Fr, EdgeScope::CallInside(caller)) => Some(format!(
            "Dans {caller}, l’appel à {site} cible {symbol}, défini à {definition}."
        )),
        (AnswerLanguage::Fr, EdgeScope::ImportIn(_)) => Some(format!(
            "L’import à {site} cible {symbol}, défini à {definition}."
        )),
        (AnswerLanguage::En | AnswerLanguage::Auto, EdgeScope::CallInside(caller)) => {
            Some(format!(
                "Inside {caller}, the call at {site} resolves to {symbol}, defined at {definition}."
            ))
        }
        (AnswerLanguage::En | AnswerLanguage::Auto, EdgeScope::ImportIn(_)) => Some(format!(
            "The import at {site} resolves to {symbol}, defined at {definition}."
        )),
        _ => None,
    }
}

impl Answers {
    pub(super) fn answer_scoped_edge(
        &self,
        query: &SearchQuery,
        request: &Request<'_>,
        metadata: &super::AnswerRequest<'_>,
        detected: Option<Lang>,
    ) -> Result<Option<Answer>, AnswerError> {
        if let Some((name, edge)) = scoped_edge(query.original())
            && let Some(scope) = query.scope()
            && let Some(citation) = self.evidence.scoped_graph_edge(scope, name, edge)?
            && let Some(text) = describe_edge(&citation, edge, self.response_language(detected)?.0)
        {
            let mut answer = Answer::withheld(
                request,
                AnswerMode::Selected,
                None,
                vec![scope.repository_id],
            );
            answer.outcome = "answered";
            answer.text = Some(text);
            answer.evidence_repository_ids.push(scope.repository_id);
            answer.citations.push(citation);
            if let Some(observer) = metadata.observer {
                let mut lookup = observer.start(super::Stage::AnswerRetrieval, metadata.trace);
                lookup.event(super::Event::RustGraphPassagesSelected);
                lookup.finish(true);
            }
            return Ok(Some(answer));
        }
        Ok(None)
    }

    pub(super) fn withhold_missing_application(
        &self,
        query: &SearchQuery,
        request: &Request<'_>,
        metadata: &super::AnswerRequest<'_>,
    ) -> Result<Option<Answer>, AnswerError> {
        let question = query.original().to_lowercase();
        let local_search = [
            "my last search",
            "my last invocation",
            "ma dernière recherche",
        ]
        .iter()
        .any(|term| question.contains(term))
            && ["ignore", "ignoré", "skip", "exclu"]
                .iter()
                .any(|term| question.contains(term));
        if !local_search && !asks_application_call_sites(query.original()) {
            return Ok(None);
        }
        if !local_search
            && let Some(scope) = query.scope()
            && self.evidence.has_application_source(scope)?
        {
            return Ok(None);
        }
        if let Some(observer) = metadata.observer {
            let mut lookup = observer.start(super::Stage::AnswerRetrieval, metadata.trace);
            lookup.event(if local_search {
                super::Event::LocalSearchTraceMissing
            } else {
                super::Event::ApplicationSourceMissing
            });
            lookup.finish(true);
        }
        Ok(Some(Answer::withheld(
            request,
            AnswerMode::Selected,
            None,
            query.scope().map(|s| s.repository_id).into_iter().collect(),
        )))
    }
    pub(super) fn answer_graph_call(
        &self,
        query: &SearchQuery,
        request: &Request<'_>,
        detected: Option<Lang>,
    ) -> Result<Answer, AnswerError> {
        let mut answer = Answer::withheld(request, AnswerMode::Selected, None, Vec::new());
        if let Some(scope) = query.scope() {
            answer.journal_repository_ids.push(scope.repository_id);
            if let Some((name, argument)) = call_selector(query.original())
                && let Some(citation) = self.evidence.graph_call(scope, name, argument)?
                && let Some(graph) = &citation.graph
            {
                let site = &graph.hit.site;
                let location = format!("{}:{}", site.path, site.start_line);
                let fr = self.response_language(detected)?.0 == AnswerLanguage::Fr;
                let text = match (&graph.hit.target, fr) {
                    (None, false) => format!(
                        "The published graph marks the {name} call at {location} as unresolved and records no definition target."
                    ),
                    (None, true) => format!(
                        "Le graphe publié marque l’appel à {name} en {location} comme non résolu et ne lui associe aucune cible."
                    ),
                    (Some(target), false) => format!(
                        "The published graph resolves the {name} call at {location} to {}:{}.",
                        target.path, target.start_line
                    ),
                    (Some(target), true) => format!(
                        "Le graphe publié relie l’appel à {name} en {location} à la définition en {}:{}.",
                        target.path, target.start_line
                    ),
                };
                answer.text = Some(text);
                answer.outcome = "answered";
                answer.evidence_repository_ids.push(scope.repository_id);
                answer.citations.push(citation);
            }
        }
        Ok(answer)
    }
}

pub(super) fn asks_application_call_sites(question: &str) -> bool {
    let q = question.to_lowercase();
    let words: Vec<_> = q
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    q.contains("::")
        && words.windows(2).any(|pair| {
            matches!(
                pair,
                ["my" | "our", "application" | "app"] | ["mon" | "notre", "application"]
            )
        })
        && ["call", "invoke", "appel", "utilise"]
            .iter()
            .any(|s| q.contains(s))
}

pub(super) fn asks_call_resolution(question: &str) -> bool {
    // A graph lookup needs a concrete symbol. Ordinary prose about graphs
    // must still reach full-text and semantic retrieval.
    if call_selector(question).is_none() {
        return false;
    }
    let q = question.to_lowercase();
    q.split(|c: char| !c.is_alphabetic())
        .any(|word| matches!(word, "graph" | "graphe"))
        && (q.contains("call") || q.contains("appel"))
        && [
            "definition",
            "définition",
            "resolv",
            "résol",
            "target",
            "cible",
        ]
        .iter()
        .any(|term| q.contains(term))
}

pub(super) fn call_selector(question: &str) -> Option<(&str, Option<&str>)> {
    let mut parts = question.split('`');
    parts.next()?;
    let name = parts.next()?;
    parts.next()?;
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let argument = parts.next();
    if argument.is_some() {
        parts.next()?;
    }
    parts.next().is_none().then_some((name, argument))
}

fn selector(question: &str) -> Option<(&str, Option<&str>)> {
    let mut names = question
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
        .filter(|word| word.starts_with("crate::"));
    let symbol = names.next()?;
    if symbol.len() > 256
        || names.any(|other| other != symbol)
        || !symbol
            .split("::")
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_'))
    {
        return None;
    }
    let mut roots = question.split('`').skip(1).step_by(2).filter(|part| {
        std::path::Path::new(part)
            .extension()
            .is_some_and(|ext| ext == "rs")
    });
    let root = roots.next();
    if roots.any(|other| Some(other) != root) {
        return None;
    }
    Some((symbol, root))
}

pub(super) fn resolve_passages(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
) -> Result<Vec<Excerpt>, AnswerError> {
    let Some((symbol, root)) = selector(query.original()) else {
        return Ok(Vec::new());
    };
    store.graph_passages(symbol, root, query.scope())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_graph_vocabulary_does_not_force_a_symbol_lookup() {
        assert!(!asks_call_resolution(
            "How does the graph resolve callbacks to the target?"
        ));
        assert!(asks_call_resolution(
            "Can the graph resolve the call to `attach`?"
        ));
    }

    #[test]
    fn caller_scope_requires_an_application_reference() {
        assert!(asks_application_call_sites(
            "Where does our app call serde_json::from_str?"
        ));
        assert!(asks_application_call_sites(
            "Où mon application appelle-t-elle crate::parse ?"
        ));
        assert!(!asks_application_call_sites(
            "Which examples call serde_json::from_str?"
        ));
        assert!(!asks_application_call_sites(
            "How do I configure my application?"
        ));
    }

    #[test]
    fn explicit_symbol_and_optional_root_work_in_plain_questions() {
        assert_eq!(
            selector("Where is crate::orders::submit called?"),
            Some(("crate::orders::submit", None))
        );
        assert_eq!(
            selector("Qui appelle `crate::orders::submit` dans `shop/src/lib.rs` ?"),
            Some(("crate::orders::submit", Some("shop/src/lib.rs")))
        );
        assert_eq!(selector("compare crate::a and crate::b"), None);
        assert_eq!(selector("Where is submit called?"), None);
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;
    #[test]
    fn scoped_queries_keep_the_caller_or_module_and_reject_ambiguous_names() {
        assert!(matches!(
            scoped_edge("Where does the `flush` call inside `save` resolve?"),
            Some(("flush", EdgeScope::CallInside("save")))
        ));
        assert!(matches!(
            scoped_edge("Which definition supplies the `flush` import in the storage module?"),
            Some(("flush", EdgeScope::ImportIn("storage module")))
        ));
        for invalid in [
            "Which definition supplies the `flush` import in x/y?",
            "Where does the `flush` call inside `save` or `close` resolve?",
            "What does `flush` called from `save` do?",
            "Where does the `flush()` call in `save` resolve?",
        ] {
            assert!(scoped_edge(invalid).is_none(), "{invalid}");
        }
    }
    #[test]
    fn graph_routing_requires_a_single_fully_specified_target() {
        assert!(asks_application_call_sites(
            "Where does my app invoke crate::store::write?"
        ));
        assert!(asks_application_call_sites(
            "Où notre application appelle crate::store::write ?"
        ));
        assert!(!asks_application_call_sites(
            "Where does my app invoke write?"
        ));
        assert!(asks_call_resolution(
            "In the graph what is the target of the call `flush`?"
        ));
        assert!(!asks_call_resolution(
            "How does the graph resolve call targets?"
        ));
        assert!(!asks_call_resolution("What is the call `flush` doing?"));
        assert_eq!(
            call_selector("Which call to `flush` passes `data`?"),
            Some(("flush", Some("data")))
        );
        for invalid in ["`f` with `x", "`f` with `x` or `y`", "`f()`"] {
            assert!(call_selector(invalid).is_none());
        }
        assert_eq!(
            selector("Use `src/bin.rs` for crate::store::write"),
            Some(("crate::store::write", Some("src/bin.rs")))
        );
        for invalid in [
            "crate::x or crate::y",
            "crate::::x",
            "crate::x in `a.rs` and `b.rs`",
        ] {
            assert!(selector(invalid).is_none());
        }
    }
}

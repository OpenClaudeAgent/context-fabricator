//! Evidence for a workflow observation paired with behavior in the tested checkout.
use super::{
    AnswerError, EvidenceStore, Excerpt, SearchQuery,
    actions::{CheckoutField, LocatedRun},
};

pub(super) struct Task<'a> {
    question: &'a str,
    field: CheckoutField,
    method: Option<&'a str>,
}

impl<'a> Task<'a> {
    pub(super) fn parse(query: &'a SearchQuery) -> Option<Self> {
        let (run, question) = query.original().split_once('?')?;
        let lower = question.to_lowercase();
        if !run.to_lowercase().contains("selected") || !lower.contains("checkout") {
            return None;
        }
        let field = if run.to_lowercase().contains("branch") {
            CheckoutField::HeadBranch
        } else if run.to_lowercase().contains("trigger") {
            CheckoutField::Event
        } else {
            return None;
        };
        let method = question.split('`').nth(1).and_then(|call| {
            call.split_once('.')?
                .1
                .split_once('(')
                .map(|(name, _)| name)
        });
        (method.is_some() || lower.contains("flag")).then_some(Self {
            question,
            field,
            method,
        })
    }

    pub(super) fn is_method(&self) -> bool {
        self.method.is_some()
    }

    pub(super) fn observation_line(&self, run: &LocatedRun) -> Option<String> {
        self.field.line(&run.observation.run)
    }

    pub(super) fn select(
        &self,
        store: &dyn EvidenceStore,
        query: &SearchQuery,
        run: &LocatedRun,
    ) -> Result<Option<Excerpt>, AnswerError> {
        let Some(scope) = query.scope() else {
            return Ok(None);
        };
        let observed = &run.observation.run;
        if observed.commit_provenance != "verifiedRepositoryCommit"
            || observed.head_repository_id != Some(scope.repository_id)
            || self.field.value(observed).is_none()
        {
            return Ok(None);
        }
        let sub = SearchQuery::parse_scoped(
            self.question.trim(),
            Some(scope.repository_id),
            Some(scope.branch.clone()),
        )
        .map_err(|_| AnswerError::Storage)?;
        let passages = if self.method.is_some() {
            store.java_method_passages(&sub)?
        } else {
            store.option_guides(&sub)?
        };
        Ok(passages
            .into_iter()
            .filter(|p| {
                p.repository_id == Some(scope.repository_id)
                    && p.evidence.revision == observed.head_sha
            })
            .filter_map(|p| Some((self.snippet(&p.text)?.0, p)))
            .max_by_key(|(score, _)| *score)
            .map(|(_, p)| p))
    }

    pub(super) fn snippet(&self, text: &str) -> Option<(usize, String)> {
        if let Some(method) = self.method {
            let needle = format!(" {method}(");
            let start = text
                .lines()
                .find(|l| l.trim_start().starts_with("public ") && l.contains(&needle))?;
            let tail = &text[text.find(start)?..];
            let indent = start.len() - start.trim_start().len();
            let end = tail
                .split_inclusive('\n')
                .scan(0, |n, l| {
                    *n += l.len();
                    Some((*n, l))
                })
                .find(|(_, l)| l.trim() == "}" && l.len() - l.trim_start().len() == indent)?
                .0;
            return Some((1, tail[..end].trim_end().to_owned()));
        }
        let words: Vec<_> = self
            .question
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| {
                w.len() >= 3
                    && ![
                        "the", "checkout", "tested", "which", "flag", "lets", "search", "for",
                        "text",
                    ]
                    .contains(&w.to_ascii_lowercase().as_str())
            })
            .map(str::to_lowercase)
            .collect();
        let mut best = None;
        let mut lines = text.split_inclusive('\n').peekable();
        while let Some(line) = lines.next() {
            let entry = line
                .trim_start()
                .trim_start_matches(['*', '-'])
                .trim_start();
            if !entry.starts_with("`-")
                || !entry
                    .split_once(':')
                    .is_some_and(|(label, _)| label.contains("--"))
            {
                continue;
            }
            let mut block = line.to_owned();
            while lines
                .peek()
                .is_some_and(|next| next.starts_with(' ') && !next.trim().is_empty())
            {
                block.push_str(lines.next()?);
            }
            let lower = block.to_lowercase();
            let score = words.iter().filter(|w| lower.contains(w.as_str())).count();
            if score > 0 && best.as_ref().is_none_or(|(prior, _)| score > *prior) {
                best = Some((score, block.trim_end().to_owned()));
            }
        }
        best
    }
}

pub(super) fn contains_quote(snippet: &str, quote: &str) -> bool {
    let quote = quote.trim();
    if quote.len() < super::MIN_QUOTE_BYTES {
        return false;
    }
    if snippet.contains(quote) {
        return true;
    }
    let folded = snippet.split_whitespace().collect::<Vec<_>>().join(" ");
    let restored = quote.replace("\\n", "\n");
    let restored = restored.split_whitespace().collect::<Vec<_>>().join(" ");
    restored.len() >= super::MIN_QUOTE_BYTES && folded.contains(&restored)
}

fn flags(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| {
            word.trim_start_matches('-')
                .starts_with(|c: char| c.is_ascii_alphabetic())
                && word.starts_with('-')
        })
}

pub(super) fn flags_supported(snippet: &str, answer: &str) -> bool {
    let Some((label, _)) = snippet.split_once(':') else {
        return false;
    };
    let allowed: Vec<_> = flags(label).collect();
    let mut reported = flags(answer).peekable();
    reported.peek().is_some() && reported.all(|flag| allowed.contains(&flag))
}

#[cfg(test)]
mod tests {
    use super::{contains_quote, flags_supported};

    #[test]
    fn usage_of_an_unrelated_flag_cannot_support_an_option_answer() {
        let definition = "* `-F/--fixed-strings`: Treat the pattern\n  as a literal.";
        assert!(flags_supported(definition, "Use -F or --fixed-strings."));
        assert!(!flags_supported(definition, "Use -n."));
        assert!(!flags_supported(definition, "Use --fixed-strings and -n."));
        assert!(contains_quote(
            definition,
            "Treat the pattern as a literal."
        ));
        assert!(!contains_quote(definition, "Treat the pattern as a regex."));
        assert!(!contains_quote(definition, r"\n\n\n\n\n\n\n\n"));
    }
}

#[cfg(test)]
mod checkout_tests {
    use super::{SearchQuery, Task, flags_supported};
    #[test]
    fn checkout_is_bound_to_an_explicit_branch_or_trigger_question()
    -> Result<(), Box<dyn std::error::Error>> {
        for question in [
            "Which branch? Which flag enables tracing in the checkout?",
            "Which selected job? Which flag enables tracing in the checkout?",
            "Which selected branch? Which flag enables tracing?",
            "Which selected branch? What is in the checkout?",
        ] {
            assert!(Task::parse(&SearchQuery::parse(question)?).is_none());
        }
        let query = SearchQuery::parse(
            "Which branch was selected? In the checkout what does `Options.parse(input)` do?",
        )?;
        let task = Task::parse(&query).ok_or("missing task")?;
        let body = "public void parse(String input) {\n    if (input.isEmpty()) {\n        return;\n    }\n    accept(input);\n}";
        let class = format!("private void parse() {{}}\n{body}\npublic void reset() {{}}");
        assert_eq!(task.snippet(&class), Some((1, body.to_owned())));
        assert!(task.snippet("public void parse(String input) {").is_none());
        assert!(task.snippet("public void reparse() {\n}").is_none());
        Ok(())
    }

    #[test]
    fn flag_citations_include_continuations_and_exclude_neighbouring_options()
    -> Result<(), Box<dyn std::error::Error>> {
        let query = SearchQuery::parse(
            "What triggered the selected run? In the checkout which flag enables verbose logging?",
        )?;
        let task = Task::parse(&query).ok_or("missing flag task")?;
        let entry = "* `-v/--verbose`: enables verbose\n  logging";
        let guide = format!("Overview\n* `--debug`: logging\n{entry}\n* `-q/--quiet`: silence");
        let (_, snippet) = task.snippet(&guide).ok_or("no snippet")?;
        assert_eq!(snippet, entry);
        assert!(flags_supported(&snippet, "Use --verbose"));
        assert!(!flags_supported(&snippet, "Use --debug"));
        assert!(!flags_supported("Use --verbose", "Use --verbose"));
        assert!(task.snippet("logging\n* `--quiet`: silence").is_none());
        Ok(())
    }
}

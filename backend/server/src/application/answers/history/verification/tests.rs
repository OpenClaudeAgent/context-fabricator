use super::{
    Anchor, AnswerError, ComparisonDraft, ComparisonEvidence, HistoryStore, HunkKey, Pair,
    Reopened, SearchQuery, Selection, Verified, verify,
};
use crate::application::answers::history::{LocatedPair, PinnedCandidates};
use crate::domain::github::history::hunks::{AlignedLine, Hunk};

const CHILD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PARENT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OLD: &str = "const LIMIT: u32 = 60;";
const NEW: &str = "const LIMIT: u32 = 90;";

struct VerifiedStore(Option<Hunk>, Vec<AlignedLine>);

impl HistoryStore for VerifiedStore {
    fn discover(&self, _: &SearchQuery) -> Result<Vec<LocatedPair>, AnswerError> {
        Ok(Vec::new())
    }

    fn pairs(&self, _: &SearchQuery, _: Selection<'_>) -> Result<Vec<Pair>, AnswerError> {
        Ok(Vec::new())
    }

    fn pinned_candidates(&self, _: Selection<'_>) -> Result<Option<PinnedCandidates>, AnswerError> {
        Ok(None)
    }

    fn reopen_sources(
        &self,
        _: Selection<'_>,
        _: &str,
        _: HunkKey,
    ) -> Result<Option<Reopened>, AnswerError> {
        Ok(None)
    }

    fn reopen(
        &self,
        selection: Selection<'_>,
        parent: &str,
        _: HunkKey,
    ) -> Result<Option<Reopened>, AnswerError> {
        assert_eq!(selection.child, CHILD);
        assert_eq!(selection.scope.branch, "main");
        assert_eq!(parent, PARENT);
        Ok(self.0.as_ref().map(|hunk| Reopened {
            hunk: hunk.clone(),
            retained: true,
            adjacent: self.1.clone(),
            sources: None,
        }))
    }
}

fn pair() -> Pair {
    let anchor = |text: &str| Anchor {
        path: "src/limit file.rs".into(),
        blob: CHILD.into(),
        start_byte: 20,
        end_byte: 20 + text.len() + 2,
        start_line: 4,
        end_line: 4,
        text: format!(" {text}\n"),
    };
    Pair {
        key: HunkKey { change: 0, hunk: 2 },
        repository: "owner/repo".into(),
        parent: PARENT.into(),
        before: anchor(OLD),
        after: anchor(NEW),
    }
}

fn draft(pair: usize, before_line: usize, after_line: usize) -> ComparisonDraft {
    ComparisonDraft {
        supported: true,
        evidence_kind: ComparisonEvidence::Changed,
        pair,
        before_line,
        after_line,
        answer: "The limit increased from 60 to 90.".into(),
    }
}

#[test]
fn history_requires_one_coherent_pair_and_reopens_quoted_source_bytes()
-> Result<(), Box<dyn std::error::Error>> {
    let query = SearchQuery::parse_scoped("What changed?", Some(41), Some("main".into()))?;
    let selection = Selection::parse(&query, CHILD)?;
    let pairs = [pair(), pair()];
    let store = VerifiedStore(
        Some(Hunk {
            before: Some(pairs[0].before.clone()),
            after: Some(pairs[0].after.clone()),
        }),
        Vec::new(),
    );
    let result = verify(&store, selection, &pairs, None, &draft(1, 4, 4))?;
    let Verified::Cited {
        citations,
        kind: ComparisonEvidence::Changed,
    } = result
    else {
        return Err("expected both changed citations".into());
    };
    assert_eq!(citations[0].evidence.revision, PARENT);
    assert_eq!(citations[1].evidence.revision, CHILD);
    assert_eq!(citations[0].evidence.access, "retained");
    let location = citations[0]
        .evidence
        .location
        .as_ref()
        .ok_or("exact location")?;
    assert_eq!(location.start_byte, 20);
    assert_eq!(location.start_line, 4);
    assert_eq!(citations[0].quote, format!(" {OLD}"));
    assert!(location.file_url.ends_with("/src/limit%20file.rs"));
    assert!(matches!(
        verify(&store, selection, &pairs, None, &draft(3, 4, 4))?,
        Verified::MissingPair
    ));
    assert!(matches!(
        verify(
            &store,
            selection,
            &pairs,
            None,
            &ComparisonDraft {
                supported: false,
                ..draft(1, 4, 4)
            }
        )?,
        Verified::MissingPair
    ));
    assert!(matches!(
        verify(&store, selection, &pairs, None, &draft(1, 4, 5))?,
        Verified::QuoteMismatch
    ));
    assert!(matches!(
        verify(
            &VerifiedStore(None, Vec::new()),
            selection,
            &pairs,
            None,
            &draft(1, 4, 4)
        )?,
        Verified::ScopeChanged
    ));
    Ok(())
}

#[test]
fn captured_selector_reopens_the_admitted_witness() -> Result<(), Box<dyn std::error::Error>> {
    // Exact comparison draft captured on both ordinary and selected sender requests.
    let raw = r#"{"afterLine":3,"answer":"payload","beforeLine":3,"evidenceKind":"changed","pair":1,"supported":true}"#;
    let draft: ComparisonDraft = serde_json::from_str(raw)?;
    let query = SearchQuery::parse_scoped(
        "In src/sender.rs, what argument appears on the write_all call line next to the revised sender comment in the parent and child?",
        Some(41),
        Some("main".into()),
    )?;
    let selection = Selection::parse(&query, CHILD)?;
    let signature = "fn send(writer: &mut impl Write, payload: &[u8]) -> io::Result<()> {\n";
    let old = "    // write_all sends the packet from the sender.\n";
    let new = "    // write_all sends the entire packet from the sender before returning.\n";
    let line = "    writer.write_all(payload)?;\n";
    let anchor = |blob: &str, preceding: &[&str], text: &str| {
        let start_byte = preceding.iter().map(|line| line.len()).sum::<usize>();
        let line = preceding.len() + 1;
        Anchor {
            path: "src/sender.rs".into(),
            blob: blob.into(),
            start_byte,
            end_byte: start_byte + text.len(),
            start_line: line,
            end_line: line,
            text: text.into(),
        }
    };
    let pair = Pair {
        before: anchor(PARENT, &[signature], old),
        after: anchor(CHILD, &[signature], new),
        ..pair()
    };
    let lines = vec![AlignedLine {
        before: anchor(PARENT, &[signature, old], line),
        after: anchor(CHILD, &[signature, new], line),
    }];
    let store = VerifiedStore(
        Some(Hunk {
            before: Some(pair.before.clone()),
            after: Some(pair.after.clone()),
        }),
        lines.clone(),
    );
    let windows = [Some(super::Window {
        witness: super::unchanged_witness(&pair, &lines, &["write_all"])
            .ok_or("eligible sender witness")?,
        lines,
    })];
    let pairs = [pair];
    for rejected in [
        ComparisonDraft {
            before_line: 2,
            ..serde_json::from_str(raw)?
        },
        ComparisonDraft {
            after_line: 4,
            ..serde_json::from_str(raw)?
        },
        ComparisonDraft {
            evidence_kind: ComparisonEvidence::Unchanged,
            before_line: 2,
            after_line: 2,
            ..serde_json::from_str(raw)?
        },
    ] {
        assert!(matches!(
            verify(&store, selection, &pairs, Some(&windows), &rejected)?,
            Verified::QuoteMismatch
        ));
    }
    assert!(matches!(
        verify(&store, selection, &pairs, None, &draft)?,
        Verified::QuoteMismatch
    ));
    let result = verify(&store, selection, &pairs, Some(&windows), &draft)?;
    let Verified::Cited {
        citations,
        kind: ComparisonEvidence::Unchanged,
    } = result
    else {
        return Err("captured exact selectors were rejected".into());
    };
    let quotes = citations
        .iter()
        .map(|citation| citation.quote.as_str())
        .collect::<Vec<_>>();
    assert_eq!(quotes, [line.trim_end(), line.trim_end()]);
    assert_eq!(citations[0].evidence.revision, PARENT);
    assert_eq!(citations[1].evidence.revision, CHILD);
    Ok(())
}

#[test]
fn an_equal_line_cannot_certify_another_changed_call() {
    let mut pair = pair();
    let mut aligned = AlignedLine {
        before: pair.before.clone(),
        after: pair.after.clone(),
    };
    for text in [
        "    }",
        "    // write_all(payload);",
        "    log(\"write_all(payload)\");",
        "    write_all(",
        "    store(payload);",
    ] {
        aligned.before.text = text.into();
        aligned.after.text = text.into();
        assert_eq!(
            super::unchanged_witness(&pair, std::slice::from_ref(&aligned), &["write_all"]),
            None
        );
    }
    aligned.before.text = "    write_all(payload);".into();
    aligned.after.text = aligned.before.text.clone();
    assert_eq!(
        super::unchanged_witness(&pair, std::slice::from_ref(&aligned), &["write_all"]),
        Some(0)
    );
    pair.before.text = "    write_all(\"old\");".into();
    pair.after.text = "    write_all(\"new\");".into();
    assert_eq!(
        super::unchanged_witness(&pair, std::slice::from_ref(&aligned), &["write_all"]),
        None
    );
}

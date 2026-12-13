use super::*;
use crate::application::{CodeScope, SearchHit};
use crate::domain::corpus::snapshot::Location;

#[derive(Default)]
struct RecordedEvidence {
    java: JavaEvidence,
    graph: Vec<Excerpt>,
    python: Option<&'static str>,
}

impl EvidenceStore for RecordedEvidence {
    fn java_evidence(&self, _: &SearchQuery) -> Result<JavaEvidence, AnswerError> {
        Ok(JavaEvidence {
            passages: self.java.passages.clone(),
            class_local: self.java.class_local,
            implementation_lines: self.java.implementation_lines,
        })
    }

    fn graph_passages(
        &self,
        _: &str,
        _: Option<&str>,
        _: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(self.graph.clone())
    }

    fn current_document(
        &self,
        _: &Excerpt,
        _: Option<&CodeScope>,
    ) -> Result<Option<String>, AnswerError> {
        Ok(self.python.map(str::to_owned))
    }

    fn excerpts(
        &self,
        _: &[SearchHit],
        _: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(Vec::new())
    }

    fn following(
        &self,
        _: &[SearchHit],
        _: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(Vec::new())
    }
}

fn excerpt(path: &str, start: u32, end: u32) -> Excerpt {
    Excerpt {
        evidence: SearchHit {
            source: format!("github:7:{path}"),
            revision: "pin".into(),
            kind: "current".into(),
            tracked_ref: Some("refs/heads/main".into()),
            title: path.into(),
            access: "available",
            location: Some(Location {
                path: path.into(),
                blob: format!("blob-{path}"),
                file_url: "url".into(),
                start_byte: start,
                end_byte: end,
                start_line: 1,
                end_line: 1,
            }),
        },
        text: "fixture text".into(),
        repository_id: Some(7),
    }
}

#[test]
fn delegated_java_passages_deduplicate_exact_ranges_and_keep_other_evidence()
-> Result<(), Box<dyn std::error::Error>> {
    let target = excerpt("Feature.java", 0, 20);
    let mut duplicate = target.clone();
    if let Some(location) = duplicate.evidence.location.as_mut() {
        location.file_url = "same-bytes-different-url".into();
    }
    let wrapper = excerpt("Feature.java", 20, 40);
    let overlapping = excerpt("Feature.java", 12, 30);
    let mut other_revision = target.clone();
    other_revision.evidence.revision = "another-pin".into();
    let supplementary = excerpt("notes.unknown", 0, 12);
    let mut ranked = vec![supplementary, duplicate, other_revision, overlapping];
    let ranges = Some([(1, 3), (4, 6)]);
    let evidence = RecordedEvidence {
        java: JavaEvidence {
            passages: vec![target, wrapper],
            implementation_lines: ranges,
            ..JavaEvidence::default()
        },
        ..RecordedEvidence::default()
    };

    let query = SearchQuery::parse("What does Feature.run call?")?;
    let result = enrich(&evidence, &query, &mut ranked)?;
    assert!(matches!(
        result.event,
        Some(Event::ExactJavaMethodPassagesSelected)
    ));
    assert_eq!(result.implementation_lines, ranges);
    assert_eq!(ranked.len(), 5);
    assert_eq!(ranked[0].evidence.passage_start(), Some(0));
    assert_eq!(ranked[1].evidence.passage_start(), Some(20));
    assert_eq!(ranked[2].evidence.title, "notes.unknown");
    assert_eq!(ranked[3].evidence.revision, "another-pin");
    assert_eq!(ranked[4].evidence.passage_start(), Some(12));
    Ok(())
}

#[test]
fn graph_evidence_does_not_drop_ranked_passages_from_other_publications()
-> Result<(), Box<dyn std::error::Error>> {
    let graph = excerpt("src/lib.rs", 0, 10);
    let mut ranked = vec![excerpt("guide.unknown", 0, 10), graph.clone()];
    ranked[0].repository_id = Some(8);
    ranked[0].evidence.revision = "different-pin".into();
    let evidence = RecordedEvidence {
        graph: vec![graph],
        ..RecordedEvidence::default()
    };

    let query = SearchQuery::parse("Where is crate::orders::submit called?")?;
    let result = enrich(&evidence, &query, &mut ranked)?;
    assert!(matches!(
        result.event,
        Some(Event::RustGraphPassagesSelected)
    ));
    assert!(result.implementation_lines.is_none());
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0].evidence.title, "src/lib.rs");
    assert_eq!(ranked[1].evidence.revision, "different-pin");
    Ok(())
}

#[test]
fn python_declaration_moves_a_matching_passage_ahead_of_an_unparsed_file()
-> Result<(), Box<dyn std::error::Error>> {
    let evidence = RecordedEvidence {
        python: Some("def convert_value(x):\n    return x\n"),
        ..RecordedEvidence::default()
    };
    let mut ranked = vec![
        excerpt("guide.unknown", 0, 10),
        excerpt("convert.py", 0, 32),
    ];

    let query = SearchQuery::parse_scoped(
        "What does `convert_value` return?",
        Some(7),
        Some("main".into()),
    )?;
    let result = enrich(&evidence, &query, &mut ranked)?;
    assert!(result.event.is_none());
    assert_eq!(ranked.len(), 2);
    assert_eq!(ranked[0].evidence.title, "convert.py");
    assert_eq!(ranked[1].evidence.title, "guide.unknown");
    Ok(())
}

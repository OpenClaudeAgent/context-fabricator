use super::{ranking::merge_formulation, *};

fn select(
    store: &dyn EvidenceStore,
    query: &SearchQuery,
    hits: &[SearchHit],
    formulated: bool,
    audit: Option<&mut [RankedCandidate]>,
) -> Result<Vec<Excerpt>, AnswerError> {
    let (code, _) = prepare_context(
        store,
        query,
        hits,
        formulated,
        audit.unwrap_or_default(),
        None,
        true,
    )?;
    Ok(code)
}

use crate::application::CodeScope;
use crate::domain::corpus::snapshot::Location;

struct Fixture {
    missing: &'static str,
}

impl EvidenceStore for Fixture {
    fn excerpts(
        &self,
        hits: &[SearchHit],
        scope: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(hits
            .iter()
            .filter(|hit| hit.title != self.missing)
            .map(|hit| Excerpt {
                evidence: hit.clone(),
                text: hit.title.clone(),
                repository_id: scope.map(|scope| scope.repository_id),
            })
            .collect())
    }

    fn following(
        &self,
        hits: &[SearchHit],
        scope: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError> {
        let followers: Vec<_> = hits
            .iter()
            .map(|hit| {
                let mut next = hit.clone();
                next.title = format!("{} continuation", hit.title);
                if let Some(location) = &mut next.location {
                    location.start_byte = location.end_byte;
                    location.end_byte += 10;
                    location.start_line = location.end_line + 1;
                    location.end_line += 1;
                }
                next
            })
            .collect();
        self.excerpts(&followers, scope)
    }
}

fn hits() -> Vec<SearchHit> {
    (1..=6)
        .map(|rank| SearchHit {
            source: format!("github:42:source-{rank}.rs"),
            title: rank.to_string(),
            revision: "pin".into(),
            kind: "current".into(),
            tracked_ref: Some("refs/heads/main".into()),
            access: "available",
            location: Some(Location {
                path: format!("source-{rank}.rs"),
                blob: format!("file-{rank}"),
                file_url: String::new(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                end_line: 1,
            }),
        })
        .collect()
}

fn titles(excerpts: &[Excerpt]) -> Vec<&str> {
    excerpts
        .iter()
        .map(|excerpt| excerpt.evidence.title.as_str())
        .collect()
}

#[test]
fn literal_lookup_skips_duplicates_and_backfills_unavailable_hits()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    ranked[1] = ranked[0].clone();
    let query = SearchQuery::parse("CACHE_POLICY")?;
    let context = select(&Fixture { missing: "3" }, &query, &ranked, false, None)?;
    assert_eq!(
        titles(&context),
        ["1", "4", "1 continuation", "4 continuation", "5"]
    );
    Ok(())
}

#[test]
fn protocol_vocabulary_does_not_override_ranked_evidence() -> Result<(), Box<dyn std::error::Error>>
{
    let mut ranked = hits();
    let tail = &mut ranked[5];
    tail.title = "if status_code in (301, 308)".into();
    tail.location.as_mut().ok_or("location")?.path = "src/unrelated.py".into();
    for question in [
        "Compare HTTP status codes 308 and 301",
        "Compare ledger entries 308 and 301",
    ] {
        let query = SearchQuery::parse_scoped(question, Some(42), Some("main".into()))?;
        let context = select(&Fixture { missing: "" }, &query, &ranked, true, None)?;
        assert_eq!(titles(&context), ["1", "2", "3", "4", "5"]);
    }
    Ok(())
}

#[test]
fn reformulation_keeps_two_original_hits_and_reaches_the_third_auxiliary_hit()
-> Result<(), Box<dyn std::error::Error>> {
    let original = hits();
    let auxiliary: Vec<_> = original
        .iter()
        .cloned()
        .map(|mut hit| {
            hit.source = format!("alternative-{}", hit.source);
            hit.title = format!("alternative-{}", hit.title);
            hit
        })
        .collect();
    let query = SearchQuery::parse("Quel délai suit une livraison incertaine ?")?;
    let fixture = Fixture { missing: "" };
    let merged = merge_formulation(&query, original.clone(), auxiliary.clone(), None);
    let context = select(&fixture, &query, &merged, true, None)?;
    assert_eq!(
        titles(&context),
        ["alternative-1", "1", "alternative-2", "2", "alternative-3"]
    );
    let mut repeated_file = auxiliary;
    repeated_file[1].source = repeated_file[0].source.clone();
    let diversified = merge_formulation(&query, original.clone(), repeated_file, None);
    let context = select(&fixture, &query, &diversified, true, None)?;
    assert_eq!(
        titles(&context),
        ["alternative-1", "1", "alternative-3", "2", "alternative-4"]
    );
    let fallback = merge_formulation(&query, original.clone(), Vec::new(), None);
    assert!(
        fallback
            .iter()
            .zip(original)
            .all(|(a, b)| a.same_evidence(&b))
    );
    Ok(())
}

#[test]
fn reformulation_admits_fixtures_for_explicit_test_questions()
-> Result<(), Box<dyn std::error::Error>> {
    let mut auxiliary = hits();
    for (hit, path) in auxiliary.iter_mut().zip([
        "backend/tests/outbound.rs",
        "backend/tests/outbound.rs",
        "Client/Tests/Answers.swift",
        "testdata/response.json",
        "backend/domain/sync.rs",
    ]) {
        hit.location
            .as_mut()
            .ok_or("missing fixture location")?
            .path = path.to_owned();
    }
    let fixture = SearchQuery::parse("What does the retry test fixture report?")?;
    let fixture_hits = merge_formulation(&fixture, Vec::new(), auxiliary.clone(), None);
    assert_eq!(fixture_hits[0].title, "1");
    let production = SearchQuery::parse("Quel délai applique le service ?")?;
    let production_hits = merge_formulation(&production, Vec::new(), auxiliary.clone(), None);
    let ranked: Vec<_> = production_hits
        .iter()
        .map(|hit| hit.title.as_str())
        .collect();
    assert_eq!(ranked, ["5", "6"]);
    auxiliary.truncate(4);
    assert!(merge_formulation(&production, Vec::new(), auxiliary, None).is_empty());
    Ok(())
}

#[test]
fn scoped_prose_prioritizes_ranked_passages_and_backfills_a_missing_hit()
-> Result<(), Box<dyn std::error::Error>> {
    let question = SearchQuery::parse_scoped(
        "What delay applies after an uncertain request?",
        Some(42),
        Some("main".into()),
    )?;
    let hits = hits();
    let context = select(&Fixture { missing: "" }, &question, &hits, false, None)?;
    assert_eq!(titles(&context), ["1", "2", "3", "4", "5"]);
    let mut audit: Vec<_> = hits
        .iter()
        .enumerate()
        .map(|(i, hit)| RankedCandidate::new(hit, i + 1))
        .collect();
    let context = select(
        &Fixture { missing: "2" },
        &question,
        &hits,
        false,
        Some(&mut audit),
    )?;
    assert_eq!(
        serde_json::to_value(&audit[1].review)?["disposition"],
        "passageUnavailable"
    );
    assert_eq!(
        serde_json::to_value(&audit[5].review)?["text"],
        context[4].text
    );
    assert_eq!(titles(&context), ["1", "3", "4", "5", "6"]);
    assert!(
        context
            .iter()
            .all(|excerpt| excerpt.repository_id == Some(42))
    );
    let pinned = SearchQuery::parse(question.original())?.for_pinned_corpus();
    let pinned_context = select(&Fixture { missing: "2" }, &pinned, &hits, false, None)?;
    assert_eq!(titles(&pinned_context), titles(&context));
    assert!(
        pinned_context
            .iter()
            .all(|excerpt| excerpt.repository_id.is_none())
    );
    let context = select(&Fixture { missing: "" }, &question, &hits[..4], false, None)?;
    assert_eq!(titles(&context), ["1", "2", "3", "4", "1 continuation"]);
    Ok(())
}

#[test]
fn scoped_prose_preserves_adjacent_evidence_and_defers_file_dominance()
-> Result<(), Box<dyn std::error::Error>> {
    let query = SearchQuery::parse_scoped(
        "Which delay applies after a request?",
        Some(42),
        Some("main".into()),
    )?;
    let mut ranked = hits();
    for index in 1..4 {
        let mut same = ranked[0].clone();
        same.title = (index + 1).to_string();
        let location = same.location.as_mut().ok_or("missing test location")?;
        // One contained hit, then two distinct adjacent intervals on the same line.
        let (start, end) = [(0, 0), (2, 6), (10, 20), (20, 30)][index];
        location.start_byte = start;
        location.end_byte = end;
        ranked[index] = same;
    }
    let context = select(&Fixture { missing: "" }, &query, &ranked, false, None)?;
    assert_eq!(titles(&context), ["1", "3", "5", "6", "4"]);
    Ok(())
}

#[test]
fn explicit_source_and_global_queries_keep_contiguous_followers()
-> Result<(), Box<dyn std::error::Error>> {
    let literal = SearchQuery::parse_scoped(
        "Explain UNCERTAIN_COOLDOWN_MS",
        Some(42),
        Some("main".into()),
    )?;
    let global = SearchQuery::parse("What delay applies after an uncertain request?")?;
    let hits = hits();
    for question in [literal, global] {
        let context = select(&Fixture { missing: "" }, &question, &hits, false, None)?;
        assert_eq!(
            titles(&context),
            ["1", "2", "1 continuation", "2 continuation", "3"]
        );
    }
    Ok(())
}

#[test]
fn reformulation_cannot_erase_the_only_original_evidence() -> Result<(), Box<dyn std::error::Error>>
{
    let mut original = hits();
    original.truncate(1);
    original[0].location.as_mut().ok_or("fixture")?.path = "tests/protocol.rs".into();
    let query = SearchQuery::parse("Comment se comporte le protocole ?")?;
    let mut excluded = Vec::new();
    let merged = merge_formulation(&query, original.clone(), original, Some(&mut excluded));
    assert_eq!(merged.len(), 1);
    assert!(excluded.is_empty());
    Ok(())
}

#[test]
fn scoped_query_finds_a_method_behind_repeated_call_sites() -> Result<(), Box<dyn std::error::Error>>
{
    let mut ranked = hits();
    ranked[5].title = "func (s *Store) FlushAll() {\n    s.reset()\n}".into();
    let question =
        SearchQuery::parse_scoped("What does FlushAll do?", Some(42), Some("main".into()))?;
    let context = select(&Fixture { missing: "" }, &question, &ranked, false, None)?;
    assert_eq!(context[0].evidence.source, ranked[5].source);
    assert_eq!(context[1].evidence.source, ranked[0].source);
    for q in [
        "Which tests call FlushAll?",
        "What does Other.FlushAll do?",
        "Where does source-1.rs use FlushAll?",
    ] {
        let query = SearchQuery::parse_scoped(q, Some(42), Some("main".into()))?;
        let result = select(&Fixture { missing: "" }, &query, &ranked, false, None)?;
        assert_eq!(result[0].evidence.source, ranked[0].source);
    }
    Ok(())
}

#[test]
fn split_definition_must_continue_in_the_same_immutable_blob()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    ranked[0].title = "pub fn load_data() {\n    begin();".into();
    let mut continuation = ranked[0].clone();
    continuation.title = "    finish();\n}".into();
    let loc = continuation.location.as_mut().ok_or("missing range")?;
    loc.start_byte = 10;
    loc.end_byte = 20;
    loc.start_line = 2;
    loc.end_line = 3;
    ranked[5] = continuation;
    let query =
        SearchQuery::parse_scoped("How does load_data work?", Some(42), Some("main".into()))?;
    let context = select(&Fixture { missing: "" }, &query, &ranked, false, None)?;
    assert_eq!(context[1].text, ranked[5].title);
    {
        let mut other = context[1].clone();
        other.repository_id = None;
        assert!(!selection::adjacent(&context[0], &other));
        other.repository_id = context[0].repository_id;
        other.evidence.location.as_mut().ok_or("range")?.blob = "other".into();
        assert!(!selection::adjacent(&context[0], &other));
    }
    Ok(())
}

#[test]
fn ambiguous_definitions_and_incidental_parameter_keep_original_order()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    ranked[3].title = "fn open(path: &Path) {}".into();
    ranked[4].title = ranked[3].title.clone();
    ranked[5].title = "function logVisits(visits) { return visits; }".into();
    for q in [
        "What does `open` do?",
        "How many visits happened yesterday?",
    ] {
        let query = SearchQuery::parse(q)?.for_pinned_corpus();
        let context = select(&Fixture { missing: "" }, &query, &ranked, false, None)?;
        assert_eq!(context[0].text, "1");
        assert_eq!(context[1].text, "2");
    }
    Ok(())
}

#[test]
fn cooccurring_terms_recover_support_without_replacing_the_first_hit()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    ranked[5].title = "raise InvalidQuota(\"storage limit exceeded\")".into();
    let query =
        SearchQuery::parse("Where is an invalid quota for storage reported?")?.for_pinned_corpus();
    let context = select(&Fixture { missing: "" }, &query, &ranked, false, None)?;
    assert_eq!(context[0].text, "1");
    assert_eq!(context[1].text, ranked[5].title);
    Ok(())
}

#[test]
fn a_qualified_method_cannot_displace_the_other_owner_with_a_continuation()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    ranked[0].title = "func (b *Beta) Run() {\n    start()".into();
    ranked[1].title = "func (a *Alpha) Run() {\n    validate()\n}".into();
    let mut tail = ranked[0].clone();
    tail.title = "    stop()\n}".into();
    let loc = tail.location.as_mut().ok_or("missing range")?;
    loc.start_byte = 10;
    loc.end_byte = 20;
    ranked[5] = tail;
    let query =
        SearchQuery::parse_scoped("How does Alpha.Run work?", Some(42), Some("main".into()))?;
    let context = select(&Fixture { missing: "" }, &query, &ranked, false, None)?;
    assert_eq!(context[1].text, ranked[1].title);
    Ok(())
}

#[test]
fn scoped_behavior_keeps_the_leading_example_and_recovers_a_split_implementation()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    for (hit, path) in ranked.iter_mut().zip([
        "examples.md",
        "tests/demo.rs",
        "client_test.go",
        "usage.rst",
        "src/cache.py",
        "src/cache.py",
    ]) {
        hit.location.as_mut().ok_or("missing path")?.path = path.into();
    }
    ranked[4].title = "def expire(entry):\n    if entry.stale:".into();
    let mut tail = ranked[4].clone();
    tail.title = "        return None".into();
    let loc = tail.location.as_mut().ok_or("missing range")?;
    loc.start_byte = 10;
    loc.end_byte = 20;
    ranked[5] = tail;
    let fixture = Fixture { missing: "" };
    let q = SearchQuery::parse("What happens to a stale entry?")?.for_pinned_corpus();
    let selected = select(&fixture, &q, &ranked, false, None)?;
    assert_eq!(selected[0].text, "1");
    assert_eq!(selected[1].text, ranked[4].title);
    assert_eq!(selected[2].text, ranked[5].title);
    for prompt in [
        "Which tests cover a stale entry?",
        "How do the docs describe a stale entry?",
    ] {
        let q = SearchQuery::parse(prompt)?.for_pinned_corpus();
        let selected = select(&fixture, &q, &ranked, false, None)?;
        assert_eq!(selected[1].text, "2");
    }
    Ok(())
}

#[test]
fn a_comparison_keeps_the_body_after_a_second_signature_cut_at_the_boundary()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    ranked[0].title = "func Encode() { return }".into();
    for (i, start, text) in [(2, 10, "func Decode() {"), (5, 20, "    check()\n}")] {
        let mut part = ranked[0].clone();
        part.title = text.into();
        let range = part.location.as_mut().ok_or("range")?;
        range.start_byte = start;
        range.end_byte = start + 10;
        ranked[i] = part;
    }
    let q = SearchQuery::parse("How do Encode and Decode differ?")?.for_pinned_corpus();
    let run = |hits: &[SearchHit]| select(&Fixture { missing: "" }, &q, hits, false, None);
    let context = run(&ranked)?;
    assert_eq!(context.len(), 5);
    assert!(context.iter().any(|x| x.text == ranked[5].title));
    ranked[5].location.as_mut().ok_or("range")?.blob = "another blob".into();
    assert!(!run(&ranked)?.iter().any(|x| x.text == ranked[5].title));
    Ok(())
}

#[test]
fn diversity_cannot_replace_distinct_evidence_with_a_lower_ranked_file()
-> Result<(), Box<dyn std::error::Error>> {
    let query = SearchQuery::parse("What happens to expired entries?")?.for_pinned_corpus();
    let mut ranked = hits();
    for index in 1..4 {
        let mut part = ranked[0].clone();
        part.title = (index + 1).to_string();
        let loc = part.location.as_mut().ok_or("range")?;
        loc.start_byte = u32::try_from(index)? * 30;
        loc.end_byte = loc.start_byte + 10;
        ranked[index] = part;
    }
    let context = select(&Fixture { missing: "" }, &query, &ranked, false, None)?;
    assert_eq!(titles(&context), ["1", "2", "5", "3", "4"]);
    Ok(())
}

#[test]
fn behavior_question_reaches_code_behind_examples_and_type_stubs()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    for (hit, path) in ranked.iter_mut().zip([
        "README.md",
        "test.js",
        "tests/demo.ts",
        "index.d.ts",
        "spec.js",
        "src/queue.js",
    ]) {
        hit.location.as_mut().ok_or("missing path")?.path = path.into();
    }
    ranked[5].title = "if (queue.closed) return false;".into();
    let run = |prompt: &str| -> Result<Vec<Excerpt>, Box<dyn std::error::Error>> {
        let query = SearchQuery::parse(prompt)?.for_pinned_corpus();
        Ok(select(
            &Fixture { missing: "" },
            &query,
            &ranked,
            false,
            None,
        )?)
    };
    let selected = run("What happens when the queue is closed?")?;
    assert_eq!(selected[0].text, "1");
    assert_eq!(selected[1].text, ranked[5].title);
    for prompt in [
        "Which tests cover the closed queue?",
        "What do the docs say about the queue?",
        "What is in test.js?",
    ] {
        assert_eq!(run(prompt)?[1].text, "2");
    }
    Ok(())
}

#[test]
fn support_prefers_whole_identifiers_and_keeps_ties_stable()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ranked = hits();
    ranked[3].title = "let old = CacheLimitLegacy;".into();
    ranked[4].title = "let limit = CacheLimit;".into();
    ranked[5].title = "return cacheLimit;".into();
    for (prompt, want) in [
        ("How does CacheLimit work in version 2.0?", [4, 5, 3]),
        ("Which examples describe CacheLimit?", [3, 4, 5]),
        ("What does source-4.rs say about CacheLimit?", [3, 4, 5]),
        ("Which tests cover CacheLimit?", [3, 4, 5]),
    ] {
        let q = SearchQuery::parse_scoped(prompt, Some(42), Some("main".into()))?;
        let store = Fixture { missing: "" };
        let mut context = store.excerpts(&ranked, q.scope())?;
        anchors::prioritize(&store, &q, &mut context)?;
        assert_eq!(&titles(&context)[..3], ["1", "2", "3"]);
        assert_eq!(
            &titles(&context)[3..],
            want.map(|index| ranked[index].title.as_str()),
            "{prompt}"
        );
    }
    Ok(())
}

#[test]
fn version_literal_keeps_contiguous_followers_after_support_ranking()
-> Result<(), Box<dyn std::error::Error>> {
    let q = SearchQuery::parse_scoped(
        "How does CacheLimit work in version 2.0?",
        Some(42),
        Some("main".into()),
    )?;
    let mut ranked = hits();
    ranked[5].title = "return cacheLimit;".into();
    let context = select(&Fixture { missing: "" }, &q, &ranked, false, None)?;
    assert_eq!(
        titles(&context),
        ["1", "2", "1 continuation", "2 continuation", "3"]
    );
    Ok(())
}

mod context;

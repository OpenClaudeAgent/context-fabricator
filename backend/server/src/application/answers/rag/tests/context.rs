use super::*;
use crate::application::answers::MAX_SOURCES;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn fragment(head: &SearchHit, start: u32, text: &str) -> Result<SearchHit> {
    let mut hit = head.clone();
    let loc = hit.location.as_mut().ok_or("range")?;
    loc.start_byte = start;
    loc.end_byte = start + u32::try_from(text.len())?;
    hit.title = text.into();
    Ok(hit)
}

fn run(prompt: &str, hits: &[SearchHit]) -> Result<Vec<String>> {
    let q = SearchQuery::parse_scoped(prompt, Some(42), Some("main".into()))?;
    let selected = select(&Fixture { missing: "" }, &q, hits, false, None)?;
    assert!(selected.len() <= MAX_SOURCES);
    Ok(selected.into_iter().map(|p| p.text).collect())
}

#[test]
fn direct_call_recovers_a_distant_unique_definition_only_in_the_same_blob() -> Result<()> {
    let mut ranked = hits();
    let helper = "fn clamp_value(n: i32) -> i32 { n.max(0) }";
    ranked[0].title = "fn read_value() -> i32 { clamp_value(-2) }".into();
    ranked[5] = fragment(&ranked[0], 900, helper)?;
    let prompt = "What does read_value do with a negative input?";
    assert!(run(prompt, &ranked)?.contains(&helper.into()));
    assert!(!run("Which tests cover read_value?", &ranked)?.contains(&helper.into()));
    ranked[5].location.as_mut().ok_or("range")?.blob = "foreign".into();
    assert!(!run(prompt, &ranked)?.contains(&helper.into()));
    ranked[5] = fragment(&ranked[0], 900, helper)?;
    ranked.push(fragment(
        &ranked[0],
        1300,
        "fn clamp_value(n:i32)->i32 { n }",
    )?);
    assert!(!run(prompt, &ranked)?.contains(&helper.into()));
    ranked.pop();
    ranked[0].title = r#"fn read_value() { log("clamp_value(-2)"); }"#.into();
    assert!(!run(prompt, &ranked)?.contains(&helper.into()));
    Ok(())
}

#[test]
fn qualified_method_needs_the_right_owner() -> Result<()> {
    let mut ranked = hits();
    ranked[4].title = "impl Other {\n fn decode_word() {}\n}".into();
    ranked[5].title = "impl Decoder for Frame {\n fn decode_word() {}\n}".into();
    let selected = run("How does Frame::decode_word handle input?", &ranked)?;
    assert!(selected.contains(&ranked[5].title));
    assert!(
        !run("How does Missing::decode_word handle input?", &ranked)?.contains(&ranked[5].title)
    );
    Ok(())
}

#[test]
fn split_guard_keeps_both_halves_and_never_bridges_a_gap() -> Result<()> {
    let mut ranked = hits();
    ranked[4].title = "if settings.MaxCount == 0 {".into();
    let body = "    return defaults()\n}";
    ranked[5] = fragment(&ranked[4], 10, body)?;
    let prompt = "What happens when MaxCount is zero?";
    let results = run(prompt, &ranked)?;
    assert!(results.contains(&ranked[4].title) && results.contains(&body.into()));
    ranked[5] = fragment(&ranked[4], 11, body)?;
    assert!(!run(prompt, &ranked)?.contains(&body.into()));
    Ok(())
}

#[test]
fn method_owner_can_close_in_the_next_contiguous_chunk() -> Result<()> {
    let mut hits = hits();
    let method = "impl Decoder for Frame {\n fn decode_word() {}\n fn another() {";
    hits[5] = fragment(&hits[0], 700, method)?;
    let end = hits[5].location.as_ref().ok_or("range")?.end_byte;
    hits.push(fragment(&hits[5], end, "    work();\n }\n}\n")?);
    let prompt = "How does Frame::decode_word handle input?";
    assert!(run(prompt, &hits)?.contains(&method.into()));
    hits[6].location.as_mut().ok_or("range")?.blob = "other".into();
    assert!(!run(prompt, &hits)?.contains(&method.into()));
    Ok(())
}

#[test]
fn compound_query_does_not_match_a_single_piece_of_a_guard() -> Result<()> {
    let mut ranked = hits();
    ranked[4].title = "if source.active {".into();
    ranked[5] = fragment(&ranked[4], 10, "    return true\n}")?;
    let result = run("How does a multi-source request work?", &ranked)?;
    assert!(!result.contains(&ranked[5].title));
    Ok(())
}

#[test]
fn python_helper_can_bring_its_only_caller_without_an_unrelated_module() -> Result<()> {
    let mut ranked = hits();
    ranked[0].location.as_mut().ok_or("range")?.path = "app.py".into();
    ranked[0].title = "def _can_retry():\n    return False".into();
    ranked[5] = fragment(&ranked[0], 500, "def send():\n    return _can_retry()")?;
    let prompt = "When is can-retry checked?";
    assert!(run(prompt, &ranked)?.contains(&ranked[5].title));
    ranked[5].revision = "different".into();
    assert!(!run(prompt, &ranked)?.contains(&ranked[5].title));
    Ok(())
}

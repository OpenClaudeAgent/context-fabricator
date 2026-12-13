use std::ops::Range;

use serde_json::{Value, json};

use crate::application::answers::Excerpt;
use crate::domain::corpus::snapshot::Location;

pub(in crate::application::answers) fn code_passage(excerpt: &Excerpt) -> Value {
    let mut value = json!({"kind":excerpt.evidence.kind,"text":excerpt.text});
    if let Some(location) = &excerpt.evidence.location {
        value["source"] = json!({"path": location.path, "revision": excerpt.evidence.revision,
            "startLine": location.start_line, "endLine": location.end_line});
    }
    value
}

/// The exact bytes sent for a code slot, relative to its indexed excerpt.
/// The excerpt retains the immutable identity used when reopening citations.
pub(in crate::application::answers) struct CodeWindow<'a> {
    excerpt: &'a Excerpt,
    location: &'a Location,
    bytes: Range<usize>,
    start_line: usize,
    end_line: usize,
}

impl<'a> CodeWindow<'a> {
    pub(in crate::application::answers) fn new(
        excerpt: &'a Excerpt,
        bytes: Range<usize>,
    ) -> Option<Self> {
        let location = excerpt.evidence.location.as_ref()?;
        let prefix = excerpt.text.get(..bytes.start)?;
        let text = excerpt.text.get(bytes.clone())?;
        let skipped_lines = prefix.matches('\n').count();
        let start_line = usize::try_from(location.start_line)
            .ok()?
            .checked_add(skipped_lines)?;
        let end_line = start_line.checked_add(text.lines().count().checked_sub(1)?)?;
        Some(Self {
            excerpt,
            location,
            bytes,
            start_line,
            end_line,
        })
    }

    pub(in crate::application::answers) fn snippet(
        excerpt: &'a Excerpt,
        text: &str,
    ) -> Option<Self> {
        let start = excerpt.text.find(text)?;
        Self::new(excerpt, start..start + text.len())
    }

    pub(in crate::application::answers) fn lexical(
        excerpt: &'a Excerpt,
        question: &str,
    ) -> Option<Self> {
        let window = super::focus::window(question, &excerpt.text)?;
        Self::new(excerpt, window.bytes)
    }

    pub(in crate::application::answers) fn excerpt_bytes(&self) -> Range<usize> {
        self.bytes.clone()
    }

    pub(in crate::application::answers) fn render(&self) -> Value {
        let evidence = &self.excerpt.evidence;
        json!({
            "kind": evidence.kind,
            "text": &self.excerpt.text[self.bytes.clone()],
            "source": {
                "path": self.location.path,
                "revision": evidence.revision,
                "startLine": self.start_line,
                "endLine": self.end_line,
            },
            "excerptByteOffset": self.bytes.start,
        })
    }
}

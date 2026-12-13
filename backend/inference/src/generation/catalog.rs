use std::borrow::Cow;

use serde::Serialize;

pub const GENERATION_PROFILE: &str = "qwen3-4b-instruct-2507-q4-k-m-3605803b-v1";
pub const GENERATION_SHA256: &str =
    "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597";
pub const ALTERNATE_SHA256: &str =
    "5bde5e9d883622acb02bf77fe7dcbc56a8b9a9ad4be78a72ca23a532658b4ecb";
pub const GENERATION_FILE: &str = "Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
pub const GENERATION_LABEL: &str = "Qwen3 4B · Q4_K_M";
pub const ALTERNATE_PROFILE: &str = "qwen3-4b-instruct-2507-q5-k-m-5bde5e9d-v1";
pub const ALTERNATE_FILE: &str = "Qwen3-4B-Instruct-2507-Q5_K_M.gguf";
pub const ALTERNATE_LABEL: &str = "Qwen3 4B · Q5_K_M";

#[derive(Clone, Serialize)]
pub struct Model {
    pub id: Cow<'static, str>,
    pub label: Cow<'static, str>,
    #[serde(skip)]
    pub(crate) file: Cow<'static, str>,
    #[serde(skip)]
    pub(super) fingerprint: Cow<'static, str>,
}

pub(super) const MODELS: [Model; 2] = [
    Model {
        id: Cow::Borrowed(GENERATION_PROFILE),
        label: Cow::Borrowed(GENERATION_LABEL),
        file: Cow::Borrowed(GENERATION_FILE),
        fingerprint: Cow::Borrowed(GENERATION_SHA256),
    },
    Model {
        id: Cow::Borrowed(ALTERNATE_PROFILE),
        label: Cow::Borrowed(ALTERNATE_LABEL),
        file: Cow::Borrowed(ALTERNATE_FILE),
        fingerprint: Cow::Borrowed(ALTERNATE_SHA256),
    },
];

impl Model {
    /// Resolve only a known curated or verified imported profile.
    #[must_use]
    pub fn managed(id: &str, label: &str, fingerprint: &str) -> Option<Self> {
        MODELS
            .iter()
            .find(|model| model.id == id && model.fingerprint == fingerprint)
            .cloned()
            .or_else(|| Self::imported(id.to_owned(), label.to_owned(), fingerprint.to_owned()))
    }

    /// A verified imported profile always resolves to its own managed local filename.
    #[must_use]
    pub fn imported(id: String, label: String, fingerprint: String) -> Option<Self> {
        (valid_imported_alias(&id) && valid_fingerprint(&fingerprint)).then(|| Self {
            file: format!("{id}.gguf").into(),
            id: id.into(),
            label: label.into(),
            fingerprint: fingerprint.into(),
        })
    }
}

fn valid_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

#[must_use]
pub fn valid_generation_alias(alias: &str) -> bool {
    matches!(alias, GENERATION_PROFILE | ALTERNATE_PROFILE) || valid_imported_alias(alias)
}

fn valid_imported_alias(alias: &str) -> bool {
    alias.strip_prefix("hf-").is_some_and(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    })
}

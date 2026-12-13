use super::{AnswerError, Citation, CodeScope, EdgeScope, SearchHit, SearchQuery};

#[derive(Clone)]
pub struct Excerpt {
    pub evidence: SearchHit,
    pub text: String,
    pub repository_id: Option<i64>,
}

#[derive(Default)]
pub struct JavaEvidence {
    pub passages: Vec<Excerpt>,
    pub class_local: bool,
    pub implementation_lines: Option<[(usize, usize); 2]>,
}

pub trait EvidenceStore: Send + Sync {
    /// Read published Java passages from one uniquely identified file.
    /// # Errors
    /// Returns a storage error when the snapshot cannot be read.
    fn java_file(&self, _query: &SearchQuery, _name: &str) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(Vec::new())
    }

    /// Find indexed guides containing option definitions.
    ///
    /// # Errors
    /// Returns a storage error when the publication cannot be read.
    fn option_guides(&self, _query: &SearchQuery) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(Vec::new())
    }

    /// Find passages covering a uniquely named Java method.
    /// # Errors
    /// Returns a storage error when the publication cannot be read.
    fn java_method_passages(&self, _query: &SearchQuery) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(Vec::new())
    }

    /// Retrieve Java passages from the exact method or a verified named class.
    /// # Errors
    /// Returns a storage error when the publication cannot be read.
    fn java_evidence(&self, query: &SearchQuery) -> Result<JavaEvidence, AnswerError> {
        Ok(JavaEvidence {
            passages: self.java_method_passages(query)?,
            class_local: false,
            implementation_lines: None,
        })
    }

    /// Load bounded published document bytes for exact same-slot quote validation.
    /// # Errors
    /// Returns a storage error when the immutable source cannot be read.
    fn current_document(
        &self,
        _excerpt: &Excerpt,
        _scope: Option<&CodeScope>,
    ) -> Result<Option<String>, AnswerError> {
        Ok(None)
    }

    /// Read an explicitly authoritative root README from a unique publication.
    /// # Errors
    /// Returns a storage error when the publication cannot be read.
    fn authoritative_readme(
        &self,
        _query: &SearchQuery,
    ) -> Result<Option<Vec<Excerpt>>, AnswerError> {
        Ok(None)
    }

    /// Resolve an explicitly requested section of the current root Markdown README.
    ///
    /// # Errors
    /// Returns a storage error when a local publication cannot be read.
    fn readme_section(&self, _query: &SearchQuery) -> Result<Option<SearchHit>, AnswerError> {
        Ok(None)
    }

    /// Check whether the selected publication includes a Rust application target.
    /// # Errors
    /// Returns a storage error if the source manifest cannot be read.
    fn has_application_source(&self, _scope: &CodeScope) -> Result<bool, AnswerError> {
        Ok(false)
    }

    /// Read a scoped call occurrence and its pinned source in one published snapshot.
    /// # Errors
    /// Returns a storage error if the snapshot cannot be read.
    fn graph_call(
        &self,
        _scope: &CodeScope,
        _name: &str,
        _argument: Option<&str>,
    ) -> Result<Option<Citation>, AnswerError> {
        Ok(None)
    }

    /// Find an occurrence constrained by the named caller or importing module.
    /// # Errors
    /// Returns a storage error if the publication cannot be read.
    fn scoped_graph_edge(
        &self,
        _scope: &CodeScope,
        _name: &str,
        _edge: EdgeScope<'_>,
    ) -> Result<Option<Citation>, AnswerError> {
        Ok(None)
    }

    /// Resolve a qualified Rust name to passages in a published Branch files snapshot.
    ///
    /// # Errors
    /// Returns a storage error when a local publication cannot be read.
    fn graph_passages(
        &self,
        _symbol: &str,
        _root: Option<&str>,
        _scope: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError> {
        Ok(Vec::new())
    }

    /// Reads available passages in the requested order, skipping missing identities.
    ///
    /// # Errors
    /// Returns a storage error if a coherent snapshot cannot be read.
    fn excerpts(
        &self,
        hits: &[SearchHit],
        scope: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError>;

    /// Reads contiguous following passages for immutable code hits in the same scope.
    ///
    /// # Errors
    /// Returns a storage error if a coherent snapshot cannot be read.
    fn following(
        &self,
        hits: &[SearchHit],
        scope: Option<&CodeScope>,
    ) -> Result<Vec<Excerpt>, AnswerError>;
}

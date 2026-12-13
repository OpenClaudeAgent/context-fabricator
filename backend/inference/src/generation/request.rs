use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::completion::{Instruction, completion_payload, generate_completion, payload};
use super::policy::{
    LinkedDraft, SEARCH_PROMPT, SearchFormulation, comparison_prompt, comparison_schema,
    linked_evidence_prompt, quote_schema, search_schema,
};
use super::{
    ComparisonDraft, ContextBudget, Draft, GenerationAttempt, GenerationError, GenerationResult,
    GenerationStop, PassagePacking, Request, budget,
};

/// Verification policy retained locally alongside the exact admitted completion.
#[derive(Clone, Copy, Default)]
pub struct CitationResolution {
    pub relocate_within_file: bool,
    /// Evidence review requires a policy supplied through `Request::with_line_citation_policy`.
    pub review_findings: bool,
}

/// Application-supplied source windows for line citations.
#[derive(Clone, Default)]
pub struct LineCitationOptions {
    /// One entry per passage to constrain its absolute source lines. An empty list preserves the
    /// original source coordinates. An entry with no range retains the whole passage.
    pub windows: Vec<Option<std::ops::RangeInclusive<u64>>>,
    pub resolution: CitationResolution,
}

/// Optional application rules over admitted, numbered source passages.
pub trait LineCitationPolicy: Sync {
    /// Select historical passages and preserve blank lines within their quoted ranges.
    fn historical_passages(&self, _prompt: &Value) -> bool {
        false
    }

    /// Define the response schema for a draft composed of findings.
    fn findings_schema(&self, prompt: &Value) -> Option<Value>;

    /// Include additional evidence immediately before the selected range when appropriate.
    fn citation_start(&self, passage: &Value, start: u64, end: u64) -> Option<u64>;

    /// Build a review from the admitted prompt and resolved draft.
    fn review_prompt(&self, prompt: &Value, draft: &Value) -> Option<ReviewPrompt>;

    /// Interpret a completed evidence review for the application draft.
    fn apply_review(&self, decision: &Value, draft: &mut Value) -> (bool, bool);
}

/// Application-supplied content and response schema for an evidence review.
pub struct ReviewPrompt {
    pub text: String,
    pub system: &'static str,
    pub schema: Value,
}

/// Application-supplied adjustments for a single completion.
#[derive(Clone)]
pub struct CompletionInput {
    pub text: String,
    pub line_citations: LineCitationOptions,
}

impl From<String> for CompletionInput {
    fn from(text: String) -> Self {
        Self {
            text,
            line_citations: LineCitationOptions::default(),
        }
    }
}

impl From<&str> for CompletionInput {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl Request<'_> {
    #[must_use]
    pub fn with_context_capture(mut self, enabled: bool) -> Self {
        self.capture_context = enabled;
        self
    }

    #[must_use]
    pub fn with_line_citation_policy(mut self, policy: &'static dyn LineCitationPolicy) -> Self {
        self.line_citation_policy = Some(policy);
        self
    }

    #[must_use]
    pub const fn captures_context(&self) -> bool {
        self.capture_context
    }

    #[must_use]
    pub fn model(&self) -> &str {
        &self.active.model.id
    }

    /// # Errors
    /// Returns cancellation when the active request has been interrupted.
    pub fn check_cancelled(&self) -> Result<(), GenerationError> {
        if self.active.cancelled.load(Ordering::Acquire) {
            Err(GenerationError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Produce an optional search query using the active answer model.
    ///
    /// # Errors
    /// Returns cancellation or admission errors; unavailable or invalid optional output falls back.
    pub fn search_formulation(
        &self,
        question: &str,
        timeout: Duration,
    ) -> Result<Option<String>, GenerationError> {
        let result = self
            .active
            .worker
            .run_interruptible(Some(&self.active.cancelled), |client| {
                let Some(deadline) = Instant::now().checked_add(timeout) else {
                    return Ok(None);
                };
                let client = client.with_deadline(Some(deadline));
                let mut request = payload(self.model(), question, SEARCH_PROMPT, &search_schema());
                request["max_tokens"] = json!(96);
                Ok(generate_completion::<SearchFormulation>(
                    &client,
                    self.model(),
                    &request,
                    0,
                    false,
                    CitationResolution::default(),
                    None,
                )
                .ok()
                .flatten()
                .map(|result| result.draft.query)
                .filter(|query| !query.trim().is_empty() && query.len() <= 1024))
            });
        if self.active.cancelled.load(Ordering::Acquire) {
            return Err(GenerationError::Cancelled);
        }
        match result {
            Err(GenerationError::Runtime | GenerationError::Output | GenerationError::Deadline) => {
                Ok(None)
            }
            other => other,
        }
    }

    /// # Errors
    /// Returns a typed error when generation was cancelled, the worker failed, or the draft is invalid.
    pub fn generate(
        &self,
        evidence_count: usize,
        within_request_budget: bool,
        record_context: impl FnOnce(ContextBudget),
        render: impl Fn(usize) -> String,
    ) -> Result<GenerationAttempt<Draft>, GenerationError> {
        self.generate_with_packing(
            PassagePacking::Compact(evidence_count),
            within_request_budget,
            record_context,
            |count, _| Some(render(count)),
        )
    }

    /// Measure ranked prefixes before trying smaller code passages when allowed.
    ///
    /// # Errors
    /// Returns cancellation, worker admission errors or invalid model output.
    pub fn generate_with_packing<P: Into<CompletionInput>>(
        &self,
        packing: PassagePacking,
        within_request_budget: bool,
        record_context: impl FnOnce(ContextBudget),
        render: impl Fn(usize, bool) -> Option<P>,
    ) -> Result<GenerationAttempt<Draft>, GenerationError> {
        let (plan, rank_prefix) = match packing {
            PassagePacking::Compact(count) => ((1..=count).into(), false),
            PassagePacking::RankPrefixFirst(count) => (budget::Plan::RankPrefixFirst(count), true),
        };
        self.complete(
            plan,
            |count, preferred| {
                if preferred && !rank_prefix {
                    return None;
                }
                render(count, preferred)
            },
            |_| Instruction::Passage,
            |count, _| quote_schema(false, count),
            within_request_budget.then(|| self.started + Duration::from_secs(45)),
            record_context,
        )
    }

    /// Reconsider a rejected draft using the same admitted passages and one bounded completion.
    ///
    /// # Errors
    /// Returns cancellation or a worker error while time remains.
    pub fn repair_citations(
        &self,
        evidence_count: usize,
        prompt: impl Into<CompletionInput>,
        record_context: impl FnOnce(ContextBudget),
    ) -> Result<GenerationAttempt<Draft>, GenerationError> {
        self.check_cancelled()?;
        let now = Instant::now();
        let deadline = (self.started + Duration::from_secs(45)).min(now + Duration::from_secs(17));
        if now >= deadline {
            return Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline));
        }
        let prompt = prompt.into();
        self.complete(
            (evidence_count..=evidence_count).into(),
            |_, optional| (!optional).then(|| prompt.clone()),
            |_| Instruction::RepairPassage,
            |count, _| quote_schema(false, count),
            Some(deadline),
            record_context,
        )
    }

    /// Try both parts of a declaration and usage within a single local draft.
    ///
    /// # Errors
    /// Returns cancellation or a generation admission error when the request cannot continue.
    pub fn generate_linked(
        &self,
        record_context: impl FnOnce(ContextBudget),
        render: impl Fn() -> String,
    ) -> Result<GenerationAttempt<Draft>, GenerationError> {
        self.check_cancelled()?;
        let now = Instant::now();
        let latest = self.started + Duration::from_secs(35);
        let deadline = latest.min(now + Duration::from_secs(12));
        if now >= deadline {
            return Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline));
        }
        let instruction = linked_evidence_prompt();
        let result = self.complete::<LinkedDraft, _>(
            (2..=2).into(),
            |_, optional| (!optional).then(&render),
            |_| Instruction::Custom(&instruction),
            |count, _| quote_schema(true, count),
            Some(deadline),
            record_context,
        );
        match result {
            Ok(GenerationAttempt::Completed(result)) => {
                Ok(GenerationAttempt::Completed(GenerationResult {
                    draft: Draft {
                        answer: result.draft.answer,
                        citations: result.draft.citations,
                    },
                    timing: result.timing,
                    evidence_count: result.evidence_count,
                    optional_context: result.optional_context,
                    completion_prompt: result.completion_prompt,
                    proposed_line_citations: result.proposed_line_citations,
                    finding_review: result.finding_review,
                }))
            }
            Ok(GenerationAttempt::WithoutDraft(stop)) => Ok(GenerationAttempt::WithoutDraft(stop)),
            Err(GenerationError::Runtime) => Ok(GenerationAttempt::WithoutDraft(
                GenerationStop::WorkerUnavailable,
            )),
            Err(GenerationError::Output) => Ok(GenerationAttempt::WithoutDraft(
                GenerationStop::InvalidOutput,
            )),
            Err(GenerationError::Deadline) => {
                Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline))
            }
            Err(error) => Err(error),
        }
    }

    /// # Errors
    /// Returns a typed error when generation was cancelled, failed, or returned an invalid selection.
    pub fn compare(
        &self,
        pairs: usize,
        record_context: impl FnOnce(ContextBudget),
        render: impl Fn(usize, bool) -> Option<String>,
    ) -> Result<GenerationAttempt<ComparisonDraft>, GenerationError> {
        self.complete(
            (1..=pairs).into(),
            render,
            |optional| Instruction::Custom(comparison_prompt(optional)),
            comparison_schema,
            None,
            record_context,
        )
    }

    /// Try a second constrained draft within the original generation time budget.
    /// # Errors
    /// Returns cancellation or a worker error while time remains.
    pub fn compare_remaining(
        &self,
        pairs: usize,
        record_context: impl FnOnce(ContextBudget),
        render: impl Fn(usize, bool) -> Option<String>,
    ) -> Result<GenerationAttempt<ComparisonDraft>, GenerationError> {
        self.check_cancelled()?;
        let deadline = self.started + Duration::from_secs(45);
        if Instant::now() >= deadline {
            return Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline));
        }
        let result = self.complete(
            (1..=pairs).into(),
            render,
            |optional| Instruction::Custom(comparison_prompt(optional)),
            comparison_schema,
            Some(deadline),
            record_context,
        );
        match result {
            Err(GenerationError::Deadline) => {
                Ok(GenerationAttempt::WithoutDraft(GenerationStop::Deadline))
            }
            Err(GenerationError::Runtime) if Instant::now() >= deadline => Ok(
                GenerationAttempt::WithoutDraft(GenerationStop::WorkerUnavailable),
            ),
            result => result,
        }
    }

    fn complete<'a, T: serde::de::DeserializeOwned, P: Into<CompletionInput>>(
        &self,
        plan: budget::Plan,
        render: impl Fn(usize, bool) -> Option<P>,
        instruction: impl Fn(bool) -> Instruction<'a>,
        schema: impl Fn(usize, bool) -> Value,
        deadline: Option<Instant>,
        record_context: impl FnOnce(ContextBudget),
    ) -> Result<GenerationAttempt<T>, GenerationError> {
        let result =
            self.active
                .worker
                .run_until(Some(&self.active.cancelled), deadline, |client| {
                    let model = self.model();
                    let (budget, payload) = budget::fit(
                        client,
                        model,
                        &self.active.cancelled,
                        plan,
                        |count, optional| {
                            let Some(prompt) = render(count, optional) else {
                                return Ok(None);
                            };
                            let prompt = prompt.into();
                            let resolution = prompt.line_citations.resolution;
                            if resolution.review_findings && self.line_citation_policy.is_none() {
                                return Err(GenerationError::Output);
                            }
                            let payload = completion_payload(
                                model,
                                prompt,
                                instruction(optional),
                                &schema(count, optional),
                                self.line_citation_policy,
                            );
                            Ok(Some((payload, resolution)))
                        },
                    )?;
                    // Budget probes and the selected completion payload are distinct.
                    record_context(budget);
                    let Some(budget::Admitted {
                        mut payload,
                        options,
                        preferred,
                    }) = payload
                    else {
                        return Ok(GenerationAttempt::WithoutDraft(
                            GenerationStop::ContextLimit,
                        ));
                    };
                    let Some(mut result) = generate_completion(
                        client,
                        model,
                        &payload,
                        budget.admitted,
                        self.capture_context,
                        options,
                        self.line_citation_policy,
                    )?
                    else {
                        return Ok(GenerationAttempt::WithoutDraft(
                            GenerationStop::InvalidOutput,
                        ));
                    };
                    result.optional_context = preferred;
                    if self.capture_context
                        && let Value::String(prompt) = payload["messages"][1]["content"].take()
                    {
                        result.completion_prompt = Some(prompt);
                    }
                    Ok(GenerationAttempt::Completed(result))
                });
        if self.active.cancelled.load(Ordering::Acquire) {
            return Err(GenerationError::Cancelled);
        }
        result
    }

    /// Linearizes normal completion against cancellation.
    ///
    /// # Errors
    /// Returns a cancellation error if cancellation won the race.
    pub fn finish(self) -> Result<(), GenerationError> {
        let mut state = self
            .generation
            .state
            .lock()
            .map_err(|_| GenerationError::Runtime)?;
        state.request = None;
        if self.active.cancelled.load(Ordering::Acquire) {
            return Err(GenerationError::Cancelled);
        }
        Ok(())
    }
}

impl Drop for Request<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.generation.state.lock() {
            state.request = None;
        }
    }
}

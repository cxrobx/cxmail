//! Stored result of the AI triage pass, as `needs_you` consumes it. In core because `cxmail-db` and
//! `needs_you`
//! both need it (`core <- db <- email`); the prompt lives in `cxmail-email::email::triage`.

use serde::{Deserialize, Serialize};

/// One message's verdict. Every field is the model's raw output, stored
/// unthresholded so a threshold change never needs re-inference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriageVerdict {
    /// Probability that a specific person is waiting on a reply from the user.
    pub needs_response: f32,
    /// Probability that a non-reply action (pay, sign, review, attend) is owed.
    pub needs_action: f32,
    /// One of `primary` / `updates` / `social` / `promotions` / `junk` / `unknown`.
    pub category: String,
    /// 0 = never matters … 4 = hours. Integer because the model was asked for
    /// a level, not a number to interpolate between.
    pub urgency: u8,
    /// Which model answered, so a verdict can be trusted or discarded by origin.
    pub model: String,
}

/// `needs_response` at or above this adds the message to Needs You (`on` mode only). A prompted
/// model gives
/// a point estimate, not a calibrated distribution. Tuned against the shadow-mode queue, never a
/// fixture.
pub const NEEDS_RESPONSE_THRESHOLD: f32 = 0.7;

/// `TriageVerdict::model` prefix for verdicts from OpenAI's Decisions API.
pub const DECISIONS_MODEL_PREFIX: &str = "decisions:";

/// The Decisions threshold: its probabilities are a distribution, unlike the prompted estimate. At
/// 0.1 it caught
/// 19 of 26 replied-to messages (`examples/triage_compare.rs`). Retune from the shadow queue, never
/// from a fixture.
pub const DECISIONS_NEEDS_RESPONSE_THRESHOLD: f32 = 0.1;

impl TriageVerdict {
    pub fn is_decisions(&self) -> bool {
        self.model.starts_with(DECISIONS_MODEL_PREFIX)
    }

    /// The threshold belongs to the verdict's origin, so stored Luna verdicts
    /// keep their meaning after the default engine changes.
    pub fn needs_response_threshold(&self) -> f32 {
        if self.is_decisions() {
            DECISIONS_NEEDS_RESPONSE_THRESHOLD
        } else {
            NEEDS_RESPONSE_THRESHOLD
        }
    }

    pub fn says_needs_response(&self) -> bool {
        self.needs_response >= self.needs_response_threshold()
    }

    pub fn urgency_label(&self) -> &'static str {
        match self.urgency {
            0 => "no rush",
            1 => "whenever",
            2 => "this week",
            3 => "today",
            _ => "now",
        }
    }
}

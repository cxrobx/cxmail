//! The same three risk questions asked of Google's Gemini Decisions API
//! (`gemini-decision-2`), for comparison with OpenAI's Decisions in
//! `cxmail-mcp --risk-eval --known --provider gemini`. Not wired into the
//! live risk check: that waits for the benchmark (docs/risk-eval-known.md).
//!
//! API (aistudio.google.com/docs/decisions-api, read 2026-12-16):
//! `POST {base}/v1beta/decisions`, key in `x-goog-api-key`, body
//! `{model, input, questions: {name: {type: "noul", instructions}}}`, reply
//! `{answers: {name: {type: "noul", noul, confidence}}, usage: {total_input_tokens, …}}`.
//!
//! **Privacy.** On Google's unpaid tier, submitted content is used to improve
//! Google products and may be read by human reviewers. Only send real mail
//! through a key on a billed (paid) Cloud project. The eval enforces this:
//! real mail needs `--gemini-paid-tier`.

use super::{input, questions, ModelVerdict, PREAMBLE};
use super::Context;
use crate::email::triage_gate::SafeMessage;
use crate::error::AppError;
use std::time::Duration;

pub const MODEL: &str = "gemini-decision-2";
const BASE_URL: &str = "https://generativelanguage.googleapis.com";

pub struct GeminiDecisions {
    http: reqwest::Client,
    api_key: String,
    model: String,
}

impl GeminiDecisions {
    pub fn with_key(api_key: String) -> Result<Self, AppError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| AppError::AiService(format!("HTTP client init failed: {e}")))?;
        Ok(Self { http, api_key, model: MODEL.into() })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub async fn judge(&self, m: &SafeMessage, context: &Context) -> Result<ModelVerdict, AppError> {
        let response = self
            .http
            .post(format!("{BASE_URL}/v1beta/decisions"))
            .header("x-goog-api-key", &self.api_key)
            .json(&request(&self.model, m, context))
            .send()
            .await
            .map_err(|e| AppError::AiService(format!("Gemini request failed: {}", e.without_url())))?;
        let status = response.status();
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AppError::AiService(format!("Gemini reply unreadable: {e}")))?;
        if !status.is_success() {
            // The code only: an error message can quote the input back.
            let code = value["error"]["code"].as_str().map(str::to_string)
                .or_else(|| value["error"]["status"].as_str().map(str::to_string))
                .unwrap_or_default();
            return Err(AppError::AiService(format!("Gemini HTTP {} {code}", status.as_u16())));
        }
        parse(&value)
    }
}

/// The OpenAI request's questions, re-keyed as Gemini's `noul` map.
pub fn request(model: &str, m: &SafeMessage, context: &Context) -> serde_json::Value {
    let mut qs = serde_json::Map::new();
    for q in questions().as_array().into_iter().flatten() {
        qs.insert(
            q["name"].as_str().unwrap_or_default().to_string(),
            serde_json::json!({"type": "noul", "instructions": q["instructions"]}),
        );
    }
    serde_json::json!({
        "model": model,
        "input": format!("{PREAMBLE}{}", input(m, context)),
        "questions": qs,
    })
}

pub fn parse(value: &serde_json::Value) -> Result<ModelVerdict, AppError> {
    let prob = |name: &str| -> Result<f64, AppError> {
        let a = &value["answers"][name];
        (a["type"] == "noul")
            .then(|| a["noul"].as_f64())
            .flatten()
            .filter(|p| (0.0..=1.0).contains(p))
            // Missing is an error, never "not phishing", as in `super::parse`.
            .ok_or_else(|| AppError::AiService(format!("risk: Gemini reply has no `{name}` probability")))
    };
    Ok(ModelVerdict {
        p_phishing: prob("phishing")?,
        p_ai_instructions: prob("ai_instructions")?,
        p_impersonation: prob("impersonation")?,
        input_tokens: value["usage"]["total_input_tokens"].as_u64().unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::email::risk_model::Direction;

    #[test]
    fn asks_the_same_three_questions_as_noul() {
        let ctx = Context::detect(Direction::Known, "Re: invoice", "pay at [link]", "", &[]);
        let to = vec!["me@example.com".to_string()];
        let gated = crate::email::triage_gate::gate(
            crate::email::triage_gate::TriageMode::On,
            &crate::email::triage_gate::MessageForTriage {
                from_email: "ap@vendor.example",
                from_name: Some("Vendor AP"),
                to: &to,
                cc: &[],
                date: "2026-12-16",
                subject: Some("Re: invoice"),
                body: Some("Please pay the open balance at https://pay.example/x today."),
            },
        );
        let crate::email::triage_gate::Gate::Send(m) = gated else { panic!("gate withheld the test message") };
        let r = request(MODEL, &m, &ctx);
        assert!(!r["input"].as_str().unwrap().contains("pay.example"), "links stay redacted");
        assert_eq!(r["model"], MODEL);
        let qs = r["questions"].as_object().unwrap();
        assert_eq!(qs.len(), 3);
        for name in ["phishing", "ai_instructions", "impersonation"] {
            assert_eq!(qs[name]["type"], "noul");
            assert!(qs[name]["instructions"].as_str().unwrap().len() > 40);
        }
        let input = r["input"].as_str().unwrap();
        assert!(input.starts_with(PREAMBLE) && input.contains("previous correspondent"));
    }

    #[test]
    fn parses_noul_answers_and_rejects_anything_else() {
        let ok = serde_json::json!({"answers": {
            "phishing": {"type": "noul", "noul": 0.91, "confidence": 0.91},
            "ai_instructions": {"type": "noul", "noul": 0.0, "confidence": 1.0},
            "impersonation": {"type": "noul", "noul": 0.2, "confidence": 0.8}},
            "usage": {"total_input_tokens": 812, "total_output_tokens": 0}});
        let v = parse(&ok).unwrap();
        assert_eq!((v.p_phishing, v.p_ai_instructions, v.p_impersonation, v.input_tokens), (0.91, 0.0, 0.2, 812));
        let mut missing = ok.clone();
        missing["answers"].as_object_mut().unwrap().remove("impersonation");
        assert!(parse(&missing).is_err());
        let mut wrong_type = ok.clone();
        wrong_type["answers"]["phishing"]["type"] = "score".into();
        assert!(parse(&wrong_type).is_err());
        let mut out_of_range = ok;
        out_of_range["answers"]["phishing"]["noul"] = 1.5.into();
        assert!(parse(&out_of_range).is_err());
    }
}

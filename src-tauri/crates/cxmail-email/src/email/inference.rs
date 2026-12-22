use crate::error::AppError;
use crate::keychain;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use url::{Host, Url};

const PROVIDER_KEY: &str = "ai:provider";
const MODEL_KEY: &str = "ai:model";
const BASE_URL_KEY: &str = "ai:base_url";
const LEGACY_OPENAI_KEY: &str = "openai:api_key";
const OPENAI_KEY: &str = "ai:openai:key";
const ANTHROPIC_KEY: &str = "ai:anthropic:key";
const COMPATIBLE_KEY: &str = "ai:compatible:key";

const DEFAULT_OPENAI_MODEL: &str = "gpt-6-luna";
/// A family name, not a versioned id: `resolved_model` turns it into the newest
/// Sonnet when a call is made, so a release needs no change here.
const DEFAULT_ANTHROPIC_MODEL: &str = "sonnet";
/// The Anthropic families that can be named without a version.
const ANTHROPIC_FAMILIES: &[&str] = &["opus", "sonnet", "haiku"];
/// How long a resolved family name is reused before the model list is read again.
const FAMILY_TTL: Duration = Duration::from_secs(6 * 60 * 60);
/// Earlier Anthropic default, read as "use the current default" (see `resolve_model`).
const LEGACY_ANTHROPIC_MODEL: &str = "claude-sonnet-5-5"; // model-pin-ok: migration input
const DEFAULT_COMPATIBLE_MODEL: &str = "qwen3.5:4b";
/// Earlier Compatible defaults, read as "use the current default" (see `resolve_model`).
const LEGACY_COMPATIBLE_MODELS: &[&str] = &["llama3.2", "llama3.2:latest"];
const DEFAULT_OPENAI_URL: &str = "https://api.openai.com/v1";
const DEFAULT_ANTHROPIC_URL: &str = "https://api.anthropic.com/v1";
const DEFAULT_COMPATIBLE_URL: &str = "http://127.0.0.1:11434/v1";
/// Inputs per embeddings request. 32 is where local Ollama's throughput tops out
/// on this Mac (16: ~18/s cold, 32: ~48/s, 64: ~46/s for 1,600-char passages);
/// the 4 MB response cap leaves room for 32 × 8,192 dimensions.
pub const MAX_EMBED_BATCH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Openai,
    Anthropic,
    Compatible,
}

impl ProviderKind {
    fn parse(value: &str) -> Result<Self, AppError> {
        match value {
            "openai" => Ok(Self::Openai),
            "anthropic" => Ok(Self::Anthropic),
            "compatible" => Ok(Self::Compatible),
            _ => Err(AppError::AiService("Unsupported AI provider".to_string())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
            Self::Compatible => "compatible",
        }
    }

    fn default_model(self) -> &'static str {
        match self {
            Self::Openai => DEFAULT_OPENAI_MODEL,
            Self::Anthropic => DEFAULT_ANTHROPIC_MODEL,
            Self::Compatible => DEFAULT_COMPATIBLE_MODEL,
        }
    }

    fn default_base_url(self) -> &'static str {
        match self {
            Self::Openai => DEFAULT_OPENAI_URL,
            Self::Anthropic => DEFAULT_ANTHROPIC_URL,
            Self::Compatible => DEFAULT_COMPATIBLE_URL,
        }
    }

    fn credential_key(self) -> &'static str {
        match self {
            Self::Openai => OPENAI_KEY,
            Self::Anthropic => ANTHROPIC_KEY,
            Self::Compatible => COMPATIBLE_KEY,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettings {
    pub provider: ProviderKind,
    pub model: String,
    pub base_url: String,
    pub api_key_configured: bool,
    pub masked_api_key: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProviderSettings {
    pub provider: ProviderKind,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
}

/// What a call returned, and what it cost.
#[derive(Debug, Clone)]
pub struct Completion {
    pub text: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// The model the provider says answered, which can differ from the one
    /// asked for when an alias resolves.
    pub model: String,
}

/// Per-call overrides. `model: None` means the account-wide setting.
#[derive(Debug, Clone, Copy)]
pub struct CompleteOpts<'a> {
    pub model: Option<&'a str>,
    pub reasoning_effort: Option<&'a str>,
    pub max_tokens: u32,
    /// `None` omits the field entirely.
    ///
    /// Reasoning models refuse an explicit temperature — gpt-5.6-luna answers
    /// `400 Unsupported value: 'temperature' does not support 0.0 with this
    /// model` — so sending 0.0 for determinism fails EVERY call. Omitting it
    /// costs the determinism and is the only way those models can be used.
    pub temperature: Option<f32>,
}

#[derive(Clone)]
pub struct InferenceClient {
    provider: ProviderKind,
    model: String,
    base_url: String,
    api_key: Option<String>,
    http: reqwest::Client,
}

impl InferenceClient {
    pub fn load() -> Result<Self, AppError> {
        let provider = ProviderKind::parse(
            keychain::get_credential(PROVIDER_KEY)?
                .as_deref()
                .unwrap_or("openai"),
        )?;
        let model = resolve_model(provider, keychain::get_credential(MODEL_KEY)?);
        let base_url = keychain::get_credential(BASE_URL_KEY)?
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| provider.default_base_url().to_string());
        validate_base_url(&base_url)?;

        let api_key = load_api_key(provider)?;
        if provider != ProviderKind::Compatible && api_key.is_none() {
            return Err(AppError::AiService(format!(
                "{} API key not configured",
                provider_label(provider)
            )));
        }

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| AppError::AiService(format!("HTTP client init failed: {e}")))?;

        Ok(Self {
            provider,
            model,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            http,
        })
    }

    /// An OpenAI client from an explicit key, bypassing the credential store.
    /// For evals and probes run outside the app bundle, where reading the
    /// Keychain would prompt; the app always goes through `load`.
    pub fn openai_with_key(api_key: String, model: &str) -> Result<Self, AppError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| AppError::AiService(format!("HTTP client init failed: {e}")))?;
        Ok(Self {
            provider: ProviderKind::Openai,
            model: model.to_string(),
            base_url: DEFAULT_OPENAI_URL.trim_end_matches('/').to_string(),
            api_key: Some(api_key),
            http,
        })
    }

    /// An Anthropic client from the stored Anthropic key, whichever provider is
    /// active. For the risk check's fallback model, which must not depend on
    /// the user's chosen provider for Reply with AI. Always the public API URL:
    /// a custom base URL belongs to the active provider, not to this one.
    ///
    /// When CXMail's own store has no Anthropic key, the environment variable
    /// `CXMAIL_ANTHROPIC_API_KEY` is used instead: the owner's MCP LaunchAgent
    /// starts the server under `secret run -k CXMAIL_ANTHROPIC_API_KEY`, the
    /// same way every other key on that machine is supplied.
    pub fn anthropic_from_store(model: &str) -> Result<Self, AppError> {
        let api_key = anthropic_key_from(load_api_key(ProviderKind::Anthropic)?, std::env::var(ANTHROPIC_KEY_ENV).ok())
            .ok_or_else(|| {
                AppError::AiService(format!(
                    "Anthropic API key not configured (CXMail settings or {ANTHROPIC_KEY_ENV})"
                ))
            })?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| AppError::AiService(format!("HTTP client init failed: {e}")))?;
        Ok(Self {
            provider: ProviderKind::Anthropic,
            model: model.to_string(),
            base_url: DEFAULT_ANTHROPIC_URL.trim_end_matches('/').to_string(),
            api_key: Some(api_key),
            http,
        })
    }

    /// An Anthropic client from an explicit key, bypassing the credential
    /// store. For probes run outside the app bundle; the app uses
    /// `anthropic_from_store`.
    pub fn anthropic_with_key(api_key: String, model: &str) -> Result<Self, AppError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| AppError::AiService(format!("HTTP client init failed: {e}")))?;
        Ok(Self {
            provider: ProviderKind::Anthropic,
            model: model.to_string(),
            base_url: DEFAULT_ANTHROPIC_URL.trim_end_matches('/').to_string(),
            api_key: Some(api_key),
            http,
        })
    }

    /// The model id to send. `opus`, `sonnet` and `haiku` become the newest
    /// model of that family; everything else is sent as written.
    ///
    /// The Messages API takes no unversioned names, so the family is looked up
    /// in the provider's own model list and remembered for `FAMILY_TTL`. If the
    /// list can't be read this is an error, not a guess at a version.
    pub async fn resolved_model(&self) -> Result<String, AppError> {
        static RESOLVED: Mutex<Vec<(String, String, String, Instant)>> = Mutex::new(Vec::new());
        let family = self.model.trim().to_ascii_lowercase();
        if self.provider != ProviderKind::Anthropic || !ANTHROPIC_FAMILIES.contains(&family.as_str()) {
            return Ok(self.model.clone());
        }
        let remembered = RESOLVED.lock().unwrap_or_else(|e| e.into_inner()).iter()
            .find(|(url, f, _, at)| *url == self.base_url && *f == family && at.elapsed() < FAMILY_TTL)
            .map(|(_, _, id, _)| id.clone());
        if let Some(id) = remembered {
            return Ok(id);
        }
        let response = self
            .http
            .get(format!("{}/models?limit=1000", self.base_url))
            .header("x-api-key", self.api_key.as_deref().unwrap_or_default())
            .header("anthropic-version", "2023-06-01")
            .send()
            .await
            .map_err(|e| AppError::AiService(format!("Could not look up the newest {family} model: {e}")))?;
        let status = response.status();
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AppError::AiService(format!("Failed to parse the model list: {e}")))?;
        if !status.is_success() {
            return Err(provider_http_error(self.provider, status, &value));
        }
        let id = newest_in_family(&value, &family).ok_or_else(|| {
            AppError::AiService(format!(
                "The provider lists no {family} model. Enter a full model id in AI settings."
            ))
        })?;
        let mut cache = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|(url, f, _, _)| !(*url == self.base_url && *f == family));
        cache.push((self.base_url.clone(), family, id.clone(), Instant::now()));
        Ok(id)
    }

    /// One Anthropic Messages call with NO tools whose reply is constrained to
    /// `schema` (structured outputs), returned as the parsed JSON object. A
    /// refusal or anything that does not parse is an error, never a default.
    pub async fn anthropic_json(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        schema: &serde_json::Value,
        max_tokens: u32,
    ) -> Result<serde_json::Value, AppError> {
        if self.provider != ProviderKind::Anthropic {
            return Err(AppError::AiService(format!(
                "structured Messages call needs the Anthropic provider; {} is configured",
                provider_label(self.provider)
            )));
        }
        let model = self.resolved_model().await?;
        let body = anthropic_json_body(&model, system_prompt, user_prompt, schema, max_tokens);
        let response = self
            .http
            .post(format!("{}/messages", self.base_url))
            .header("x-api-key", self.api_key.as_deref().unwrap_or_default())
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .map_err(|e| AppError::AiService(format!("Request failed: {e}")))?;
        let status = response.status();
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AppError::AiService(format!("Failed to parse response: {e}")))?;
        if !status.is_success() {
            return Err(provider_http_error(self.provider, status, &value));
        }
        anthropic_json_reply(&value)
    }

    /// POST a request to OpenAI's Decisions API and return the JSON reply.
    ///
    /// OpenAI only: no other provider has the endpoint, so anything else is an
    /// error rather than a guess at a compatible shape.
    pub async fn decide(&self, body: &serde_json::Value) -> Result<serde_json::Value, AppError> {
        if self.provider != ProviderKind::Openai {
            return Err(AppError::AiService(format!(
                "Decisions needs the OpenAI provider; {} is configured",
                provider_label(self.provider)
            )));
        }
        let mut request = self
            .http
            .post(format!("{}/decisions", self.base_url))
            .json(body);
        if let Some(api_key) = &self.api_key {
            request = request.bearer_auth(api_key);
        }
        let response = request
            .send()
            .await
            .map_err(|e| AppError::AiService(format!("Request failed: {e}")))?;
        let status = response.status();
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AppError::AiService(format!("Failed to parse response: {e}")))?;
        if !status.is_success() {
            return Err(provider_http_error(self.provider, status, &value));
        }
        Ok(value)
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn provider_kind(&self) -> ProviderKind {
        self.provider
    }
    pub fn embedding_endpoint(&self) -> &str {
        &self.base_url
    }
    pub fn embedding_is_local(&self) -> bool {
        Url::parse(&self.base_url)
            .ok()
            .and_then(|u| {
                u.host().map(|h| match h {
                    Host::Domain(d) => d.eq_ignore_ascii_case("localhost"),
                    Host::Ipv4(ip) => ip.is_loopback(),
                    Host::Ipv6(ip) => ip.is_loopback(),
                })
            })
            .unwrap_or(false)
    }
    pub fn local_embeddings() -> Result<Self, AppError> {
        Ok(Self {
            provider: ProviderKind::Compatible,
            model: String::new(),
            base_url: DEFAULT_COMPATIBLE_URL.into(),
            api_key: None,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| AppError::AiService(e.to_string()))?,
        })
    }
    pub async fn embed(&self, model: &str, input: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
        use futures::StreamExt;
        if input.is_empty()
            || input.len() > MAX_EMBED_BATCH
            || input
                .iter()
                .any(|s| s.trim().is_empty() || s.chars().count() > 2_000)
        {
            return Err(AppError::AiService("Invalid embedding input".into()));
        }
        if self.provider == ProviderKind::Anthropic {
            return Err(AppError::AiService(
                "This provider has no embeddings endpoint".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AppError::AiService(e.to_string()))?;
        let mut req = http
            .post(format!("{}/embeddings", self.base_url))
            .json(&serde_json::json!({"model":model,"input":input,"encoding_format":"float"}));
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let response = req
            .send()
            .await
            .map_err(|e| AppError::AiService(format!("Embedding request failed: {e}")))?;
        if !response.status().is_success() {
            return Err(AppError::AiService(format!(
                "Embedding provider returned {}",
                response.status()
            )));
        }
        let mut data = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(part) = stream.next().await {
            let part = part.map_err(|e| AppError::AiService(e.to_string()))?;
            if data.len() + part.len() > 4 * 1024 * 1024 {
                return Err(AppError::AiService(
                    "Embedding response is too large".into(),
                ));
            }
            data.extend_from_slice(&part);
        }
        let value = serde_json::from_slice(&data)
            .map_err(|e| AppError::AiService(format!("Invalid embedding JSON: {e}")))?;
        crate::email::embeddings::parse_vectors(&value, input.len())
    }

    /// A completion plus what it cost.
    ///
    /// `complete` throws the `usage` block away, which is how the first triage
    /// run ended up with a cost that had to be ESTIMATED from prompt lengths
    /// when the provider had reported it exactly. Anything that stores a result
    /// should store what it paid for it.
    pub async fn complete_measured(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        opts: CompleteOpts<'_>,
    ) -> Result<Completion, AppError> {
        let model = opts.model.unwrap_or(&self.model);
        match self.provider {
            // Anthropic has no `reasoning_effort`; sending one is a 400, so the
            // option is dropped rather than translated into a guess.
            ProviderKind::Anthropic => {
                let text = self
                    .complete_anthropic(
                        system_prompt,
                        user_prompt,
                        opts.max_tokens,
                        opts.temperature.unwrap_or(0.7),
                    )
                    .await?;
                Ok(Completion {
                    text,
                    input_tokens: 0,
                    output_tokens: 0,
                    model: self.resolved_model().await?,
                })
            }
            ProviderKind::Openai | ProviderKind::Compatible => {
                let body = openai_compatible_body_with(
                    self.provider,
                    model,
                    system_prompt,
                    user_prompt,
                    opts.max_tokens,
                    opts.temperature,
                    opts.reasoning_effort,
                );
                let mut request = self
                    .http
                    .post(format!("{}/chat/completions", self.base_url))
                    .json(&body);
                if let Some(api_key) = &self.api_key {
                    request = request.bearer_auth(api_key);
                }
                let response = request
                    .send()
                    .await
                    .map_err(|e| AppError::AiService(format!("Request failed: {e}")))?;
                let status = response.status();
                let value: serde_json::Value = response
                    .json()
                    .await
                    .map_err(|e| AppError::AiService(format!("Failed to parse response: {e}")))?;
                if !status.is_success() {
                    return Err(provider_http_error(self.provider, status, &value));
                }
                let text = value["choices"][0]["message"]["content"]
                    .as_str()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        AppError::AiService("No text response from model".to_string())
                    })?;
                Ok(Completion {
                    text,
                    input_tokens: value["usage"]["prompt_tokens"].as_u64().unwrap_or(0) as u32,
                    // Reasoning tokens bill as output and are included here by
                    // the provider, which is the number that matters once
                    // `reasoning_effort` is in play.
                    output_tokens: value["usage"]["completion_tokens"].as_u64().unwrap_or(0) as u32,
                    model: value["model"].as_str().unwrap_or(model).to_string(),
                })
            }
        }
    }

    pub async fn complete(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        max_tokens: u32,
        temperature: f32,
    ) -> Result<String, AppError> {
        match self.provider {
            ProviderKind::Anthropic => {
                self.complete_anthropic(system_prompt, user_prompt, max_tokens, temperature)
                    .await
            }
            ProviderKind::Openai | ProviderKind::Compatible => {
                self.complete_openai_compatible(system_prompt, user_prompt, max_tokens, temperature)
                    .await
            }
        }
    }

    async fn complete_openai_compatible(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        max_tokens: u32,
        temperature: f32,
    ) -> Result<String, AppError> {
        let body = openai_compatible_body(
            self.provider,
            &self.model,
            system_prompt,
            user_prompt,
            max_tokens,
            temperature,
        );
        let mut request = self
            .http
            .post(format!("{}/chat/completions", self.base_url))
            .json(&body);
        if let Some(api_key) = &self.api_key {
            request = request.bearer_auth(api_key);
        }
        let response = request
            .send()
            .await
            .map_err(|e| AppError::AiService(format!("Request failed: {e}")))?;
        let status = response.status();
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AppError::AiService(format!("Failed to parse response: {e}")))?;
        if !status.is_success() {
            return Err(provider_http_error(self.provider, status, &value));
        }
        value["choices"][0]["message"]["content"]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| AppError::AiService("No text response from model".to_string()))
    }

    async fn complete_anthropic(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        max_tokens: u32,
        temperature: f32,
    ) -> Result<String, AppError> {
        let model = self.resolved_model().await?;
        let body = anthropic_body(
            &model,
            system_prompt,
            user_prompt,
            max_tokens,
            temperature,
        );
        let response = self
            .http
            .post(format!("{}/messages", self.base_url))
            .header("x-api-key", self.api_key.as_deref().unwrap_or_default())
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .map_err(|e| AppError::AiService(format!("Request failed: {e}")))?;
        let status = response.status();
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AppError::AiService(format!("Failed to parse response: {e}")))?;
        if !status.is_success() {
            return Err(provider_http_error(self.provider, status, &value));
        }
        value["content"]
            .as_array()
            .and_then(|blocks| {
                blocks.iter().find_map(|block| {
                    (block["type"].as_str() == Some("text"))
                        .then(|| block["text"].as_str())
                        .flatten()
                })
            })
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| AppError::AiService("No text response from model".to_string()))
    }
}

/// The most recently released `claude-<family>-<version>` in a `/models` reply.
/// Only plain versioned ids count, so a preview or variant is never picked.
fn newest_in_family(list: &serde_json::Value, family: &str) -> Option<String> {
    let prefix = format!("claude-{family}-");
    list["data"]
        .as_array()?
        .iter()
        .filter_map(|m| Some((m["created_at"].as_str()?, m["id"].as_str()?)))
        .filter(|(_, id)| {
            id.strip_prefix(&prefix)
                .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '-'))
        })
        .max()
        .map(|(_, id)| id.to_string())
}

fn anthropic_body(
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
    temperature: f32,
) -> serde_json::Value {
    let mut body = serde_json::json!({
        "model": model,
        "system": system_prompt,
        "messages": [{ "role": "user", "content": user_prompt }],
        "max_tokens": max_tokens
    });

    // Sonnet 5 rejects non-default sampling parameters and enables adaptive
    // thinking by default. CXMail's email helpers are short, direct generation
    // tasks, so disable thinking and rely on prompt instructions for tone.
    // Opus 4.7+ has the same sampling-parameter restriction.
    if anthropic_uses_fixed_sampling(model) {
        // No `thinking` field: `disabled` is refused by Opus/Fable 5.x and
        // Sonnet 5.5, and leaving it out gives a plain text reply on all of them.
    } else {
        body["temperature"] = serde_json::json!(temperature);
    }
    body
}

/// Environment fallback for the risk check's Anthropic key.
pub const ANTHROPIC_KEY_ENV: &str = "CXMAIL_ANTHROPIC_API_KEY";

/// The stored key wins; the environment is only a fallback. Blank is absent.
fn anthropic_key_from(stored: Option<String>, env: Option<String>) -> Option<String> {
    stored
        .filter(|k| !k.trim().is_empty())
        .or_else(|| env.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()))
}

/// Structured-output body. No `tools`, no `temperature` (current models reject
/// non-default sampling), `thinking` omitted (adaptive), effort `low`: a
/// three-number classification gains nothing from deeper thinking.
fn anthropic_json_body(
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    schema: &serde_json::Value,
    max_tokens: u32,
) -> serde_json::Value {
    serde_json::json!({
        "model": model,
        "system": system_prompt,
        "messages": [{ "role": "user", "content": user_prompt }],
        "max_tokens": max_tokens,
        "output_config": {
            "effort": "low",
            "format": { "type": "json_schema", "schema": schema }
        }
    })
}

fn anthropic_json_reply(value: &serde_json::Value) -> Result<serde_json::Value, AppError> {
    match value["stop_reason"].as_str() {
        Some("refusal") => return Err(AppError::AiService("the model refused".to_string())),
        Some("max_tokens") => return Err(AppError::AiService("reply cut off at max_tokens".to_string())),
        _ => {}
    }
    let text = value["content"]
        .as_array()
        .and_then(|blocks| {
            blocks.iter().find_map(|block| {
                (block["type"].as_str() == Some("text"))
                    .then(|| block["text"].as_str())
                    .flatten()
            })
        })
        .ok_or_else(|| AppError::AiService("No text response from model".to_string()))?;
    serde_json::from_str(text.trim())
        .map_err(|e| AppError::AiService(format!("reply is not the requested JSON: {e}")))
}

/// Only the older Claude generations still take `temperature`; every current
/// model (Sonnet 5, the 5.5 family, Fable) rejects it as deprecated.
fn anthropic_uses_fixed_sampling(model: &str) -> bool {
    let older = model.starts_with("claude-3") // model-pin-ok: generation check
        || model.starts_with("claude-haiku-4") // model-pin-ok: generation check
        || model.starts_with("claude-sonnet-4") // model-pin-ok: generation check
        || (model.starts_with("claude-opus-4") // model-pin-ok: generation check
            && !model.starts_with("claude-opus-4-7") // model-pin-ok: generation check
            && !model.starts_with("claude-opus-4-8")); // model-pin-ok: generation check
    !older
}

/// Maps a saved model id from a retired generation to the current model for
/// its tier, so a choice saved before the models moved keeps working instead
/// of failing every call. Anything else (custom, local, `decisions`) is kept.
pub fn current_model_id(model: &str) -> String {
    let m = model.trim();
    if m.starts_with("gpt-5") { // model-pin-ok: migration map from the retired generation
        if m.contains("mini") || m.contains("nano") || m.contains("luna") {
            return "gpt-6-luna".into();
        }
        if m.contains("terra") {
            return "gpt-6.1-terra".into();
        }
        return "gpt-6.2-sol".into();
    }
    // Claude generations before 5 are retired: use the family's newest instead.
    for family in ANTHROPIC_FAMILIES {
        let major = m
            .strip_prefix(&format!("claude-{family}-"))
            .and_then(|v| v.split('-').next()?.parse::<u32>().ok());
        if major.is_some_and(|n| n < 5) {
            return (*family).into();
        }
    }
    m.to_string()
}

fn openai_compatible_body(
    provider: ProviderKind,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
    temperature: f32,
) -> serde_json::Value {
    let reasoning = provider == ProviderKind::Openai && openai_uses_fixed_sampling(model);
    // A reasoning model spends `max_completion_tokens` on its hidden reasoning
    // too, so a 500-token reply budget came back as no text at all. The
    // headroom is a ceiling, not a charge: only tokens used are billed.
    let max_tokens = if reasoning { max_tokens + OPENAI_REASONING_HEADROOM } else { max_tokens };
    openai_compatible_body_with(
        provider,
        model,
        system_prompt,
        user_prompt,
        max_tokens,
        (!reasoning).then_some(temperature),
        None,
    )
}

/// Extra completion tokens a reasoning model may think with on top of the
/// caller's answer budget.
const OPENAI_REASONING_HEADROOM: u32 = 8_000;

/// OpenAI's reasoning models (gpt-5 onward, o-series) accept only the default
/// temperature and answer anything else with `400 Unsupported value:
/// 'temperature'`, which failed every prose helper on the default gpt-6-luna.
/// Only the gpt-4 and gpt-3.5 generations still take it.
fn openai_uses_fixed_sampling(model: &str) -> bool {
    let m = model.trim();
    !(m.starts_with("gpt-4") || m.starts_with("gpt-3.5")) // model-pin-ok: generation check
}

/// Valid `reasoning_effort` values.
///
/// Sent verbatim, so an unrecognized string would be a 400 from the provider
/// rather than a silently ignored setting — which is why the setter validates
/// against this list rather than trusting whatever is stored.
pub const REASONING_EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "max"];

#[allow(clippy::too_many_arguments)]
fn openai_compatible_body_with(
    provider: ProviderKind,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
    temperature: Option<f32>,
    reasoning_effort: Option<&str>,
) -> serde_json::Value {
    let mut body = serde_json::json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });
    // Omitted entirely when None — `"temperature": null` is not the same thing
    // and a model that rejects the field rejects the null too.
    if let Some(t) = temperature {
        body["temperature"] = serde_json::json!(t);
    }
    let token_field = if provider == ProviderKind::Compatible {
        "max_tokens"
    } else {
        "max_completion_tokens"
    };
    body[token_field] = serde_json::json!(max_tokens);
    if let Some(effort) = reasoning_effort {
        body["reasoning_effort"] = serde_json::json!(effort);
    } else if provider == ProviderKind::Compatible {
        // Local thinking models (qwen3.5) otherwise reason before every short
        // helper call: ~500 hidden tokens to answer one number. On Ollama's
        // OpenAI endpoint "none" is the only switch that works (`think: false`
        // and `/no_think` are ignored there), and a model without thinking,
        // llama3.2 included, accepts it unchanged. Measured 2026-10-21.
        body["reasoning_effort"] = serde_json::json!("none");
    }
    body
}

/// The model to use: the stored one, else the provider's default.
///
/// `llama3.2` was the Compatible default until 2026-10-21, and choosing the
/// provider in settings saved whatever default was showing. So a stored
/// `llama3.2` almost always means "the default", not a choice, and keeping it
/// would break every local AI call once the model is removed from Ollama.
/// It is read as unset; any other stored model is honoured as written.
/// To run llama3.2 on purpose (a machine short on memory), save it as
/// `llama3.2:3b`: the same model, and not in the legacy list.
fn resolve_model(provider: ProviderKind, stored: Option<String>) -> String {
    stored
        .filter(|value| !value.trim().is_empty())
        .filter(|value| {
            match provider {
                ProviderKind::Compatible => !LEGACY_COMPATIBLE_MODELS.contains(&value.trim()),
                ProviderKind::Anthropic => value.trim() != LEGACY_ANTHROPIC_MODEL,
                ProviderKind::Openai => true,
            }
        })
        .map(|value| current_model_id(&value))
        .unwrap_or_else(|| provider.default_model().to_string())
}

pub fn get_settings() -> Result<ProviderSettings, AppError> {
    let provider = ProviderKind::parse(
        keychain::get_credential(PROVIDER_KEY)?
            .as_deref()
            .unwrap_or("openai"),
    )?;
    let model = resolve_model(provider, keychain::get_credential(MODEL_KEY)?);
    let base_url = keychain::get_credential(BASE_URL_KEY)?
        .unwrap_or_else(|| provider.default_base_url().to_string());
    let api_key = load_api_key(provider)?;
    Ok(ProviderSettings {
        provider,
        model,
        base_url,
        api_key_configured: api_key.is_some(),
        masked_api_key: api_key.as_deref().map(mask_secret),
    })
}

pub fn save_settings(settings: SaveProviderSettings) -> Result<ProviderSettings, AppError> {
    let model = settings.model.trim();
    if model.is_empty() || model.len() > 200 {
        return Err(AppError::AiService(
            "Model name must be between 1 and 200 characters".to_string(),
        ));
    }
    let base_url = settings.base_url.trim().trim_end_matches('/');
    validate_base_url(base_url)?;

    keychain::store_credential(PROVIDER_KEY, settings.provider.as_str())?;
    keychain::store_credential(MODEL_KEY, model)?;
    keychain::store_credential(BASE_URL_KEY, base_url)?;
    if settings.clear_api_key {
        keychain::delete_credential(settings.provider.credential_key())?;
        if settings.provider == ProviderKind::Openai {
            keychain::delete_credential(LEGACY_OPENAI_KEY)?;
        }
    } else if let Some(api_key) = settings.api_key {
        let api_key = api_key.trim();
        if !api_key.is_empty() {
            keychain::store_credential(settings.provider.credential_key(), api_key)?;
        }
    }
    get_settings()
}

fn load_api_key(provider: ProviderKind) -> Result<Option<String>, AppError> {
    let current = keychain::get_credential(provider.credential_key())?;
    if current.is_some() || provider != ProviderKind::Openai {
        return Ok(current.filter(|value| !value.trim().is_empty()));
    }
    keychain::get_credential(LEGACY_OPENAI_KEY)
        .map(|value| value.filter(|key| !key.trim().is_empty()))
}

pub fn validate_base_url(value: &str) -> Result<(), AppError> {
    let parsed = Url::parse(value)
        .map_err(|_| AppError::AiService("AI provider URL is invalid".to_string()))?;
    let is_https = parsed.scheme() == "https";
    let is_loopback_http = parsed.scheme() == "http"
        && parsed.host().is_some_and(|host| match host {
            Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
            Host::Ipv4(ip) => ip.is_loopback(),
            Host::Ipv6(ip) => ip.is_loopback(),
        });
    if !is_https && !is_loopback_http {
        return Err(AppError::AiService(
            "AI provider URL must use HTTPS; HTTP is allowed only for a local provider".to_string(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AppError::AiService(
            "AI provider URL cannot contain a query or fragment".to_string(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::AiService(
            "AI provider URL cannot contain credentials; use the API key field".into(),
        ));
    }
    Ok(())
}

fn mask_secret(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    format!(
        "{}••••{}",
        chars.iter().take(4).collect::<String>(),
        chars.iter().skip(chars.len() - 4).collect::<String>()
    )
}

fn provider_label(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Openai => "OpenAI",
        ProviderKind::Anthropic => "Anthropic",
        ProviderKind::Compatible => "OpenAI-compatible provider",
    }
}

fn provider_http_error(
    provider: ProviderKind,
    status: reqwest::StatusCode,
    body: &serde_json::Value,
) -> AppError {
    let detail = body["error"]["message"]
        .as_str()
        .or_else(|| body["message"].as_str())
        .unwrap_or("The provider rejected the request");
    AppError::AiService(format!(
        "{} returned {status}: {detail}",
        provider_label(provider)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_https_for_remote_hosts() {
        assert!(validate_base_url("https://example.com/v1").is_ok());
        assert!(validate_base_url("http://example.com/v1").is_err());
        assert!(validate_base_url("https://user:secret@example.com/v1").is_err());
    }

    #[test]
    fn allows_http_for_loopback_providers() {
        assert!(validate_base_url("http://localhost:11434/v1").is_ok());
        assert!(validate_base_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(validate_base_url("http://[::1]:11434/v1").is_ok());
    }

    #[test]
    fn a_saved_legacy_local_default_follows_the_current_default() {
        let saved = |m: &str| Some(m.to_string());
        assert_eq!(
            resolve_model(ProviderKind::Compatible, saved("llama3.2")),
            DEFAULT_COMPATIBLE_MODEL
        );
        assert_eq!(
            resolve_model(ProviderKind::Compatible, saved("llama3.2:latest")),
            DEFAULT_COMPATIBLE_MODEL
        );
        assert_eq!(
            resolve_model(ProviderKind::Compatible, saved("  ")),
            DEFAULT_COMPATIBLE_MODEL
        );
        assert_eq!(
            resolve_model(ProviderKind::Compatible, None),
            DEFAULT_COMPATIBLE_MODEL
        );
        // A deliberate choice is kept, including another llama.
        assert_eq!(
            resolve_model(ProviderKind::Compatible, saved("llama3.2:1b")),
            "llama3.2:1b"
        );
        assert_eq!(
            resolve_model(ProviderKind::Compatible, saved("qwen3.5:9b")),
            "qwen3.5:9b"
        );
        // Only the local provider is affected.
        assert_eq!(
            resolve_model(ProviderKind::Openai, saved("llama3.2")),
            "llama3.2"
        );
    }

    #[test]
    fn masks_credentials_without_exposing_them() {
        assert_eq!(mask_secret("sk-1234567890"), "sk-1••••7890");
        assert_eq!(mask_secret("short"), "••••••••");
    }

    #[test]
    fn uses_legacy_token_field_for_local_compatible_servers() {
        let compatible = openai_compatible_body(
            ProviderKind::Compatible,
            "llama3.2",
            "system",
            "user",
            100,
            0.2,
        );
        let openai = openai_compatible_body(
            ProviderKind::Openai,
            "gpt-6-luna",
            "system",
            "user",
            100,
            0.2,
        );
        assert_eq!(compatible["max_tokens"], 100);
        assert!(compatible.get("max_completion_tokens").is_none());
        assert_eq!(openai["max_completion_tokens"], 100 + OPENAI_REASONING_HEADROOM);
        // Thinking off for local models; never sent to OpenAI unasked.
        assert_eq!(compatible["reasoning_effort"], "none");
        assert!(openai.get("reasoning_effort").is_none());
    }

    #[test]
    fn openai_reasoning_models_get_no_temperature_and_older_ones_keep_it() {
        for model in ["gpt-6-luna", "gpt-6.2-sol", "o4-mini"] { // model-pin-ok: test case for an older reasoning model
            let body = openai_compatible_body(ProviderKind::Openai, model, "s", "u", 100, 0.7);
            assert!(body.get("temperature").is_none(), "{model}");
            assert_eq!(body["max_completion_tokens"], 100 + OPENAI_REASONING_HEADROOM, "{model}");
        }
        let older = openai_compatible_body(ProviderKind::Openai, "gpt-4.1", "s", "u", 100, 0.7); // model-pin-ok: test case for an older model
        assert!((older["temperature"].as_f64().unwrap() - 0.7).abs() < 0.000_001);
        assert_eq!(older["max_completion_tokens"], 100);
        // Local servers keep sampling control whatever the model is called.
        let local = openai_compatible_body(ProviderKind::Compatible, "gpt-oss", "s", "u", 100, 0.7);
        assert!(local.get("temperature").is_some());
    }

    #[test]
    fn structured_body_has_no_tools_or_sampling_and_constrains_the_reply() {
        let schema = serde_json::json!({"type": "object"});
        let body = anthropic_json_body("claude-haiku-5-5", "sys", "msg", &schema, 256);
        assert!(body.get("tools").is_none());
        assert!(body.get("temperature").is_none());
        assert!(body.get("thinking").is_none());
        assert_eq!(body["output_config"]["format"]["type"], "json_schema");
        assert_eq!(body["output_config"]["format"]["schema"], schema);
    }

    #[test]
    fn the_stored_anthropic_key_wins_and_the_environment_is_a_fallback() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(anthropic_key_from(s("stored"), s("env")), s("stored"));
        assert_eq!(anthropic_key_from(None, s(" env ")), s("env"));
        assert_eq!(anthropic_key_from(s("  "), s("env")), s("env"));
        assert_eq!(anthropic_key_from(None, s("  ")), None);
        assert_eq!(anthropic_key_from(None, None), None);
    }

    #[test]
    fn structured_reply_parses_and_rejects_refusals_and_prose() {
        let ok = serde_json::json!({"stop_reason": "end_turn", "content": [
            {"type": "thinking", "thinking": ""},
            {"type": "text", "text": "{\"a\": 0.2}"}
        ]});
        assert_eq!(anthropic_json_reply(&ok).unwrap()["a"], 0.2);
        let refusal = serde_json::json!({"stop_reason": "refusal", "content": []});
        assert!(anthropic_json_reply(&refusal).is_err());
        let prose = serde_json::json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": "looks fine"}]});
        assert!(anthropic_json_reply(&prose).is_err());
    }

    #[test]
    fn current_models_omit_rejected_sampling_parameters() {
        for model in ["claude-sonnet-5", "claude-sonnet-5-5", "claude-opus-5-5", "claude-haiku-5-5", "claude-fable-5-2"] {
            let body = anthropic_body(model, "system", "user", 500, 0.7);
            assert!(body.get("temperature").is_none(), "{model}");
            assert!(body.get("thinking").is_none(), "{model}");
            assert_eq!(body["max_tokens"], 500);
        }
    }

    #[test]
    fn earlier_sonnet_models_keep_temperature_control() {
        let body = anthropic_body("claude-sonnet-4-6", "system", "user", 500, 0.7); // model-pin-ok: legacy branch
        let temperature = body["temperature"].as_f64().unwrap();
        assert!((temperature - 0.7).abs() < 0.000_001);
        assert!(body.get("thinking").is_none());
    }

    #[test]
    fn a_family_name_becomes_its_newest_plain_release() {
        let list = serde_json::json!({"data": [
            {"id": "claude-opus-5-6", "created_at": "2026-12-18T00:00:00Z"},
            {"id": "claude-opus-5-10", "created_at": "2027-02-01T00:00:00Z"},
            {"id": "claude-opus-6-preview", "created_at": "2027-03-01T00:00:00Z"}, // model-pin-ok: test data
            {"id": "claude-sonnet-5-6", "created_at": "2026-12-18T00:00:00Z"},
            {"id": "claude-haiku-4-5-20251001", "created_at": "2025-10-01T00:00:00Z"} // model-pin-ok: test data
        ]});
        assert_eq!(newest_in_family(&list, "opus").as_deref(), Some("claude-opus-5-10"));
        assert_eq!(newest_in_family(&list, "sonnet").as_deref(), Some("claude-sonnet-5-6"));
        assert_eq!(newest_in_family(&list, "haiku").as_deref(), Some("claude-haiku-4-5-20251001")); // model-pin-ok: test data
        assert_eq!(newest_in_family(&serde_json::json!({"data": []}), "opus"), None);
        assert_eq!(newest_in_family(&serde_json::json!({"error": "no"}), "opus"), None);
    }

    /// Reads the real model list and makes one tiny call per family:
    /// `secret run -k CXMAIL_ANTHROPIC_API_KEY -- cargo test -p cxmail-email live_family -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "network and an API key"]
    async fn live_family_names_answer() {
        let key = std::env::var(ANTHROPIC_KEY_ENV).expect("key");
        for family in ANTHROPIC_FAMILIES {
            let client = InferenceClient::anthropic_with_key(key.clone(), family).unwrap();
            let id = client.resolved_model().await.unwrap();
            assert!(id.starts_with(&format!("claude-{family}-")), "{id}");
            let text = client.complete("Reply with one word.", "Say ok", 200, 0.0).await.unwrap();
            println!("{family} -> {id}: {text}");
        }
    }

    #[test]
    fn saved_retired_models_move_to_their_current_tier() {
        let saved = |v: &str| Some(v.to_string());
        assert_eq!(resolve_model(ProviderKind::Openai, saved("gpt-5.4-mini")), "gpt-6-luna"); // model-pin-ok: migration input
        assert_eq!(resolve_model(ProviderKind::Openai, saved("gpt-5.6-terra")), "gpt-6.1-terra"); // model-pin-ok: migration input
        assert_eq!(resolve_model(ProviderKind::Openai, saved("gpt-5.4")), "gpt-6.2-sol"); // model-pin-ok: migration input
        assert_eq!(resolve_model(ProviderKind::Openai, saved("gpt-6.1-terra")), "gpt-6.1-terra");
        assert_eq!(resolve_model(ProviderKind::Anthropic, saved("claude-sonnet-5")), "claude-sonnet-5"); // still served; kept as chosen
        assert_eq!(resolve_model(ProviderKind::Anthropic, saved("claude-opus-4-8")), "opus"); // model-pin-ok: migration input
        assert_eq!(resolve_model(ProviderKind::Anthropic, saved("claude-sonnet-5-5")), "sonnet"); // model-pin-ok: the old default
        assert_eq!(resolve_model(ProviderKind::Anthropic, saved("claude-opus-5-6")), "claude-opus-5-6"); // chosen on purpose
        assert_eq!(resolve_model(ProviderKind::Anthropic, None), "sonnet");
        assert_eq!(resolve_model(ProviderKind::Anthropic, saved("claude-haiku-5-5")), "claude-haiku-5-5");
        assert_eq!(resolve_model(ProviderKind::Anthropic, saved("claude-fable-5-2")), "claude-fable-5-2");
        assert_eq!(current_model_id("decisions"), "decisions");
        assert_eq!(current_model_id("qwen3.5:4b"), "qwen3.5:4b");
    }
}

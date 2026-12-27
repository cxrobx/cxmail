//! Pure campaign domain logic: template rendering, slot validation,
//! canonical SHA-256 fingerprints, sending-window math, and stop-rule parsers.
//!
//! Kept in `cxmail-core` with zero DB or I/O dependencies so every crate
//! (`cxmail-db`, `cxmail-email`, `cxmail-mcp`, desktop app) shares one exact
//! definition of fingerprints, validation, and stop-rule matching.

use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, Timelike};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_DAILY_CAP: i32 = 30;
pub const MIN_DAILY_CAP: i32 = 1;
pub const MAX_DAILY_CAP: i32 = 200;

pub const DEFAULT_MIN_GAP_SECONDS: i32 = 90;
pub const DEFAULT_MAX_GAP_SECONDS: i32 = 180;
pub const MIN_GAP_FLOOR_SECONDS: i32 = 10;
pub const MAX_GAP_CEILING_SECONDS: i32 = 86_400;

pub const DEFAULT_WINDOW_DAYS: &str = "1,2,3,4,5";
pub const DEFAULT_WINDOW_START_HOUR: i32 = 8;
pub const DEFAULT_WINDOW_END_HOUR: i32 = 18;

pub const DEFAULT_APPROVAL_TTL_DAYS: i32 = 14;
pub const MIN_APPROVAL_TTL_DAYS: i32 = 1;
pub const MAX_APPROVAL_TTL_DAYS: i32 = 30;

pub const MAX_STEPS: usize = 3;
pub const MAX_DELAY_DAYS: i32 = 60;

pub const BOUNCE_RATE_MIN_SENDS: usize = 20;
pub const BOUNCE_RATE_THRESHOLD: f64 = 0.05;
pub const CONSECUTIVE_BOUNCES_THRESHOLD: usize = 3;

pub const UNSUB_RATE_MIN_SENDS: usize = 20;
pub const UNSUB_RATE_THRESHOLD: f64 = 0.03;

/// Opt-out line added under the signature of every campaign email. Reads as part of the
/// signature rather than a bulk-mail footer; a "no thanks" reply is an unsubscribe
/// (`is_unsubscribe_reply`), so it suppresses the address across all campaigns.
pub const UNSUBSCRIBE_LINE: &str =
    "If this isn't useful, just reply \"no thanks\" and I won't email again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SuppressionKind {
    Address,
    Domain,
}

impl SuppressionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::Domain => "domain",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalStep {
    pub step_order: i32,
    pub subject_template: Option<String>,
    pub body_template: String,
    pub delay_days: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_seconds_override: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalRecipient {
    pub email: String,
    pub slots: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateError {
    InvalidSlotName(String),
    MalformedPlaceholder(String),
    UndeclaredSlot(String),
    MissingSlotValue(String),
    InvalidSteps(String),
}

impl std::fmt::Display for TemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSlotName(s) => write!(f, "invalid slot name: '{s}'"),
            Self::MalformedPlaceholder(s) => write!(f, "malformed template placeholder: {s}"),
            Self::UndeclaredSlot(s) => write!(f, "undeclared template slot: '{{{{{s}}}}}'"),
            Self::MissingSlotValue(s) => write!(f, "missing value for declared slot: '{s}'"),
            Self::InvalidSteps(s) => write!(f, "invalid campaign steps: {s}"),
        }
    }
}

impl std::error::Error for TemplateError {}

/// Trim and lowercase an email address.
pub fn normalize_email(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Extract the lowercase domain portion of an email address, if valid-shaped.
pub fn extract_domain(email: &str) -> Option<&str> {
    let (_local, domain) = email.split_once('@')?;
    if domain.is_empty() || domain.contains('@') {
        return None;
    }
    Some(domain)
}

/// Practical RFC-5322 email validation suitable for rejecting malformed addresses
/// and header-injection attempts before storage or SMTP.
pub fn is_valid_email(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 254 {
        return false;
    }
    if s.chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"' | '\\'))
    {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if domain.contains('@') {
        return false;
    }
    if local.is_empty() || local.len() > 64 {
        return false;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    if !local.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '!' | '#' | '$' | '%' | '&' | '\'' | '*' | '+' | '-' | '/' | '=' | '?' | '^' | '_' | '`' | '{' | '|' | '}' | '~' | '.'
            )
    }) {
        return false;
    }
    is_valid_domain(domain)
}

/// Validate a bare domain name (e.g. `acme.example`).
pub fn is_valid_domain(raw: &str) -> bool {
    let d = raw.trim();
    if d.is_empty() || d.len() > 253 || !d.contains('.') {
        return false;
    }
    if d.starts_with('.') || d.ends_with('.') || d.contains("..") {
        return false;
    }
    let labels: Vec<&str> = d.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return false;
        }
    }
    let tld = labels.last().copied().unwrap_or("");
    tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic())
}

/// Normalize a user- or agent-supplied suppression target.
///
/// Accepts `user@domain.com` (address) or `@domain.com` / `domain.com` (domain).
pub fn normalize_suppression_pattern(raw: &str) -> Result<(String, SuppressionKind), String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err("suppression target cannot be empty".into());
    }
    if let Some(domain_only) = trimmed.strip_prefix('@') {
        if is_valid_domain(domain_only) {
            return Ok((domain_only.to_string(), SuppressionKind::Domain));
        }
        return Err(format!("invalid suppression domain: '{raw}'"));
    }
    if trimmed.contains('@') {
        if is_valid_email(&trimmed) {
            return Ok((trimmed, SuppressionKind::Address));
        }
        return Err(format!("invalid suppression email address: '{raw}'"));
    }
    if is_valid_domain(&trimmed) {
        return Ok((trimmed, SuppressionKind::Domain));
    }
    Err(format!(
        "invalid suppression target '{raw}': expected an email address or domain"
    ))
}

/// Validate a slot identifier: ASCII letter or underscore followed by alphanumerics/underscores.
pub fn is_valid_slot_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    name.len() <= 64 && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Normalize and validate declared slots (deduped, preserving sorted order).
pub fn validate_declared_slots(slots: &[String]) -> Result<Vec<String>, TemplateError> {
    let mut set = BTreeSet::new();
    for raw in slots {
        let name = raw.trim();
        if !is_valid_slot_name(name) {
            return Err(TemplateError::InvalidSlotName(raw.clone()));
        }
        set.insert(name.to_string());
    }
    Ok(set.into_iter().collect())
}

/// Extract all `{{slot}}` placeholders referenced in `template`.
/// Rejects unclosed `{{`, stray `}}`, empty `{{}}`, and invalid slot names.
pub fn extract_template_slots(template: &str) -> Result<Vec<String>, TemplateError> {
    let mut found = BTreeSet::new();
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            let start = i + 2;
            let Some(rel_end) = template[start..].find("}}") else {
                return Err(TemplateError::MalformedPlaceholder(
                    "unclosed '{{' placeholder".into(),
                ));
            };
            let inner = &template[start..start + rel_end];
            if inner.contains('{') || inner.contains('}') {
                return Err(TemplateError::MalformedPlaceholder(format!(
                    "nested braces in '{{{{{inner}}}}}'"
                )));
            }
            let slot_name = inner.trim();
            if !is_valid_slot_name(slot_name) {
                return Err(TemplateError::InvalidSlotName(inner.to_string()));
            }
            found.insert(slot_name.to_string());
            i = start + rel_end + 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'}' && bytes[i + 1] == b'}' {
            return Err(TemplateError::MalformedPlaceholder(
                "stray '}}' without matching '{{'".into(),
            ));
        } else {
            i += 1;
        }
    }
    Ok(found.into_iter().collect())
}

/// Validate campaign steps (1..=3, contiguous step_order, step 1 subject & delay=0,
/// and every `{{slot}}` placeholder is declared).
pub fn validate_steps_against_slots(
    declared_slots: &[String],
    steps: &[CanonicalStep],
) -> Result<(), TemplateError> {
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(TemplateError::InvalidSteps(format!(
            "campaign must have 1..={MAX_STEPS} steps, got {}",
            steps.len()
        )));
    }
    let declared_vec = validate_declared_slots(declared_slots)?;
    let declared: BTreeSet<&str> = declared_vec.iter().map(String::as_str).collect();

    let mut ordered = steps.to_vec();
    ordered.sort_by_key(|s| s.step_order);

    for (idx, step) in ordered.iter().enumerate() {
        let expected_order = (idx + 1) as i32;
        if step.step_order != expected_order {
            return Err(TemplateError::InvalidSteps(format!(
                "step_order must be contiguous 1..={}, found {}",
                ordered.len(),
                step.step_order
            )));
        }
        if step.step_order == 1 {
            if step
                .subject_template
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Err(TemplateError::InvalidSteps(
                    "step 1 must have a non-empty subject_template".into(),
                ));
            }
            if step.delay_days != 0 {
                return Err(TemplateError::InvalidSteps(
                    "step 1 delay_days must be 0".into(),
                ));
            }
        } else if step.delay_days < 0 || step.delay_days > MAX_DELAY_DAYS {
            return Err(TemplateError::InvalidSteps(format!(
                "step {} delay_days must be 0..={MAX_DELAY_DAYS}",
                step.step_order
            )));
        }
        if let Some(ov) = step.delay_seconds_override {
            if ov < 0 || ov > (MAX_DELAY_DAYS as i64) * 86_400 {
                return Err(TemplateError::InvalidSteps(format!(
                    "step {} delay_seconds_override out of range",
                    step.step_order
                )));
            }
        }
        if step.body_template.trim().is_empty() {
            return Err(TemplateError::InvalidSteps(format!(
                "step {} body_template cannot be empty",
                step.step_order
            )));
        }

        if let Some(subj) = step.subject_template.as_deref() {
            if subj.contains('\r') || subj.contains('\n') {
                return Err(TemplateError::InvalidSteps(format!(
                    "step {} subject_template cannot contain newlines",
                    step.step_order
                )));
            }
            for slot in extract_template_slots(subj)? {
                if !declared.contains(slot.as_str()) {
                    return Err(TemplateError::UndeclaredSlot(slot));
                }
            }
        }
        for slot in extract_template_slots(&step.body_template)? {
            if !declared.contains(slot.as_str()) {
                return Err(TemplateError::UndeclaredSlot(slot));
            }
        }
    }
    Ok(())
}

/// Check that a recipient supplies a non-empty value for every declared slot.
/// Returns `Err(missing_slot_name)` if any declared slot is missing or whitespace-only.
pub fn check_recipient_slots(
    declared_slots: &[String],
    values: &BTreeMap<String, String>,
) -> Result<(), String> {
    for slot in declared_slots {
        let val = values.get(slot).map(|v| v.trim()).unwrap_or("");
        if val.is_empty() {
            return Err(slot.clone());
        }
    }
    Ok(())
}

/// Render a template string substituting `{{slot}}` from `values`.
/// Every placeholder must be declared AND have a non-empty value in `values`.
pub fn render_template(
    template: &str,
    declared_slots: &[String],
    values: &BTreeMap<String, String>,
) -> Result<String, TemplateError> {
    let declared: BTreeSet<&str> = declared_slots.iter().map(String::as_str).collect();
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            let start = i + 2;
            let Some(rel_end) = template[start..].find("}}") else {
                return Err(TemplateError::MalformedPlaceholder(
                    "unclosed '{{' placeholder".into(),
                ));
            };
            let inner = &template[start..start + rel_end];
            if inner.contains('{') || inner.contains('}') {
                return Err(TemplateError::MalformedPlaceholder(format!(
                    "nested braces in '{{{{{inner}}}}}'"
                )));
            }
            let slot = inner.trim();
            if !is_valid_slot_name(slot) {
                return Err(TemplateError::InvalidSlotName(inner.to_string()));
            }
            if !declared.contains(slot) {
                return Err(TemplateError::UndeclaredSlot(slot.to_string()));
            }
            let val = values.get(slot).map(|v| v.trim()).unwrap_or("");
            if val.is_empty() {
                return Err(TemplateError::MissingSlotValue(slot.to_string()));
            }
            out.push_str(val);
            i = start + rel_end + 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'}' && bytes[i + 1] == b'}' {
            return Err(TemplateError::MalformedPlaceholder(
                "stray '}}' without matching '{{'".into(),
            ));
        } else {
            let ch = template[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Ok(out)
}

/// Render a step's subject. For follow-up steps without an explicit `subject_template`,
/// returns `Re: <step1_subject>` (avoiding double `Re: `).
pub fn render_step_subject(
    step: &CanonicalStep,
    step1_rendered_subject: &str,
    declared_slots: &[String],
    values: &BTreeMap<String, String>,
) -> Result<String, TemplateError> {
    let explicit = step
        .subject_template
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let rendered = match explicit {
        Some(tmpl) => render_template(tmpl, declared_slots, values)?,
        None => {
            if step1_rendered_subject
                .to_ascii_lowercase()
                .starts_with("re:")
            {
                step1_rendered_subject.to_string()
            } else {
                format!("Re: {step1_rendered_subject}")
            }
        }
    };
    if rendered.contains('\r') || rendered.contains('\n') {
        return Err(TemplateError::InvalidSteps(
            "rendered subject cannot contain newlines".into(),
        ));
    }
    Ok(rendered)
}

/// Compose the final plain-text body with optional account signature,
/// unsubscribe line, and CAN-SPAM postal address footer. `postal_address` is
/// `None` when a person hid the address for this campaign; the unsubscribe line
/// is never optional.
pub fn compose_campaign_plain_body(
    rendered_body: &str,
    signature: Option<&str>,
    postal_address: Option<&str>,
) -> String {
    let mut parts: Vec<String> = vec![rendered_body.trim_end().to_string()];
    if let Some(sig) = signature.map(str::trim).filter(|s| !s.is_empty()) {
        // Strip HTML tags if the stored identity signature is simple HTML.
        let plain_sig = strip_simple_html_to_plain(sig);
        if !plain_sig.trim().is_empty() {
            parts.push(plain_sig.trim().to_string());
        }
    }
    parts.push(match shown_address(postal_address) {
        Some(address) => format!("{UNSUBSCRIBE_LINE}\n{address}"),
        None => UNSUBSCRIBE_LINE.to_string(),
    });
    parts.join("\n\n")
}

/// Compose optional simple HTML body if the rendered body contains HTML tags.
/// Returns `None` for plain-text templates (so the message sends cleanly as
/// plain text, which is best for cold outreach deliverability).
pub fn compose_campaign_html_body(
    rendered_body: &str,
    signature: Option<&str>,
    postal_address: Option<&str>,
) -> Option<String> {
    let looks_html = rendered_body.contains("<p")
        || rendered_body.contains("<br")
        || rendered_body.contains("<div")
        || rendered_body.contains("<a ");
    if !looks_html {
        return None;
    }
    let mut html = String::from("<div>");
    html.push_str(rendered_body.trim());
    if let Some(sig) = signature.map(str::trim).filter(|s| !s.is_empty()) {
        html.push_str("<div style=\"margin-top:16px;\">");
        if sig.contains('<') && sig.contains('>') {
            html.push_str(sig);
        } else {
            html.push_str(&html_escape::encode_text(sig).replace('\n', "<br>"));
        }
        html.push_str("</div>");
    }
    let mut footer = html_escape::encode_text(UNSUBSCRIBE_LINE).into_owned();
    if let Some(address) = shown_address(postal_address) {
        footer.push_str("<br>");
        footer.push_str(&html_escape::encode_text(address).replace('\n', "<br>"));
    }
    html.push_str(&format!("<div style=\"margin-top:16px;\">{footer}</div></div>"));
    Some(html)
}

fn shown_address(postal_address: Option<&str>) -> Option<&str> {
    postal_address.map(str::trim).filter(|a| !a.is_empty())
}

fn strip_simple_html_to_plain(s: &str) -> String {
    if !s.contains('<') {
        return s.to_string();
    }
    let with_breaks = s
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</div>", "\n");
    let mut out = String::with_capacity(with_breaks.len());
    let mut in_tag = false;
    for ch in with_breaks.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    html_escape::decode_html_entities(&out).into_owned()
}

/// Build the RFC 2369 `List-Unsubscribe` header value (mailto only in v1).
pub fn list_unsubscribe_header(sender_email: &str) -> String {
    format!("<mailto:{}?subject=unsubscribe>", normalize_email(sender_email))
}

/// Compute lowercase hex SHA-256 over the canonical JSON of campaign steps
/// (sorted by `step_order`). Any single-byte change in subject, body, delay,
/// or order produces a different hash.
pub fn compute_steps_sha256(steps: &[CanonicalStep]) -> String {
    let mut ordered = steps.to_vec();
    ordered.sort_by_key(|s| s.step_order);
    let json = serde_json::to_string(&ordered).expect("CanonicalStep serialization is infallible");
    sha256_hex(json.as_bytes())
}

/// Compute lowercase hex SHA-256 over the sorted, canonical recipient rows
/// (email lowercased + `BTreeMap`-ordered slot values).
pub fn compute_list_sha256(recipients: &[CanonicalRecipient]) -> String {
    let mut canonical: Vec<CanonicalRecipient> = recipients
        .iter()
        .map(|r| CanonicalRecipient {
            email: normalize_email(&r.email),
            slots: r
                .slots
                .iter()
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect(),
        })
        .collect();
    canonical.sort_by(|a, b| {
        a.email
            .cmp(&b.email)
            .then_with(|| a.slots.cmp(&b.slots))
    });
    let json =
        serde_json::to_string(&canonical).expect("CanonicalRecipient serialization is infallible");
    sha256_hex(json.as_bytes())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Validate campaign limit parameters against hard ceilings.
pub fn validate_limits(
    daily_cap: i32,
    min_gap_seconds: i32,
    max_gap_seconds: i32,
    window_days: &str,
    window_start_hour: i32,
    window_end_hour: i32,
    approval_ttl_days: i32,
) -> Result<(), String> {
    if !(MIN_DAILY_CAP..=MAX_DAILY_CAP).contains(&daily_cap) {
        return Err(format!(
            "daily_cap must be between {MIN_DAILY_CAP} and {MAX_DAILY_CAP}, got {daily_cap}"
        ));
    }
    if !(MIN_GAP_FLOOR_SECONDS..=MAX_GAP_CEILING_SECONDS).contains(&min_gap_seconds) {
        return Err(format!(
            "min_gap_seconds must be between {MIN_GAP_FLOOR_SECONDS} and {MAX_GAP_CEILING_SECONDS}, got {min_gap_seconds}"
        ));
    }
    if max_gap_seconds < min_gap_seconds || max_gap_seconds > MAX_GAP_CEILING_SECONDS {
        return Err(format!(
            "max_gap_seconds must be between min_gap_seconds ({min_gap_seconds}) and {MAX_GAP_CEILING_SECONDS}, got {max_gap_seconds}"
        ));
    }
    parse_window_days(window_days)?;
    if !(0..=23).contains(&window_start_hour) {
        return Err(format!(
            "window_start_hour must be 0..=23, got {window_start_hour}"
        ));
    }
    if !(1..=24).contains(&window_end_hour) || window_end_hour <= window_start_hour {
        return Err(format!(
            "window_end_hour must be > window_start_hour ({window_start_hour}) and <= 24, got {window_end_hour}"
        ));
    }
    if !(MIN_APPROVAL_TTL_DAYS..=MAX_APPROVAL_TTL_DAYS).contains(&approval_ttl_days) {
        return Err(format!(
            "approval_ttl_days must be between {MIN_APPROVAL_TTL_DAYS} and {MAX_APPROVAL_TTL_DAYS}, got {approval_ttl_days}"
        ));
    }
    Ok(())
}

/// How far ahead a campaign's start date may be planned.
pub const MAX_START_DATE_DAYS_AHEAD: i64 = 365;

/// Parse a campaign start date: a calendar day (`YYYY-MM-DD`) in the account
/// owner's local time. Sending can begin when that day's window opens.
pub fn parse_start_date(raw: &str) -> Result<NaiveDate, String> {
    let trimmed = raw.trim();
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        .map_err(|_| format!("start_date must be a calendar date like 2026-12-14, got '{trimmed}'"))
}

/// Validate a start date a person or agent is setting now: today or later, and
/// no more than [`MAX_START_DATE_DAYS_AHEAD`] days out.
pub fn validate_new_start_date(raw: &str, today_local: NaiveDate) -> Result<NaiveDate, String> {
    let date = parse_start_date(raw)?;
    if date < today_local {
        return Err(format!(
            "start_date {date} is in the past; pick today ({today_local}) or later"
        ));
    }
    if date > today_local + Duration::days(MAX_START_DATE_DAYS_AHEAD) {
        return Err(format!(
            "start_date {date} is more than {MAX_START_DATE_DAYS_AHEAD} days away"
        ));
    }
    Ok(date)
}

/// True once the local calendar day has reached the start date. A campaign
/// with no start date has always started.
pub fn start_date_reached(now_local: DateTime<FixedOffset>, start: Option<NaiveDate>) -> bool {
    start.map_or(true, |date| now_local.date_naive() >= date)
}

/// The moment the start date's sending day begins: `window_start_hour` local
/// on that date, in `offset`. Used to anchor approval expiry and the
/// next-send estimate.
pub fn start_date_opens_at(
    start: NaiveDate,
    offset: FixedOffset,
    window_start_hour: i32,
) -> DateTime<FixedOffset> {
    let naive = start
        .and_hms_opt(window_start_hour.clamp(0, 23) as u32, 0, 0)
        .unwrap_or_else(|| start.and_hms_opt(0, 0, 0).expect("midnight is valid"));
    DateTime::<FixedOffset>::from_naive_utc_and_offset(
        naive - Duration::seconds(offset.local_minus_utc() as i64),
        offset,
    )
}

/// Parse comma-separated ISO weekday numbers (1 = Monday .. 7 = Sunday).
pub fn parse_window_days(spec: &str) -> Result<Vec<u32>, String> {
    let mut days = BTreeSet::new();
    for part in spec.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let n: u32 = trimmed
            .parse()
            .map_err(|_| format!("invalid weekday '{trimmed}' in window_days"))?;
        if !(1..=7).contains(&n) {
            return Err(format!("weekday must be 1..=7 (Mon..Sun), got {n}"));
        }
        days.insert(n);
    }
    if days.is_empty() {
        return Err("window_days must include at least one day (1..=7)".into());
    }
    Ok(days.into_iter().collect())
}

/// Check whether `local_dt` falls inside the allowed sending window.
pub fn is_within_sending_window(
    local_dt: DateTime<FixedOffset>,
    window_days: &[u32],
    window_start_hour: i32,
    window_end_hour: i32,
) -> bool {
    let wd = local_dt.weekday().number_from_monday();
    if !window_days.contains(&wd) {
        return false;
    }
    let hour = local_dt.hour() as i32;
    hour >= window_start_hour && hour < window_end_hour
}

/// Compute the next timestamp at or after `from_local` that is inside the sending window.
pub fn next_window_open(
    from_local: DateTime<FixedOffset>,
    window_days: &[u32],
    window_start_hour: i32,
    window_end_hour: i32,
) -> Option<DateTime<FixedOffset>> {
    if window_days.is_empty() || window_start_hour >= window_end_hour {
        return None;
    }
    if is_within_sending_window(from_local, window_days, window_start_hour, window_end_hour) {
        return Some(from_local);
    }
    // Check up to 8 days ahead so we always find a matching weekday.
    for day_offset in 0..=8 {
        let candidate_date = from_local.date_naive() + Duration::days(day_offset);
        let wd = candidate_date.weekday().number_from_monday();
        if !window_days.contains(&wd) {
            continue;
        }
        let naive = candidate_date.and_hms_opt(window_start_hour as u32, 0, 0)?;
        let candidate = DateTime::<FixedOffset>::from_naive_utc_and_offset(
            naive - Duration::seconds(from_local.offset().local_minus_utc() as i64),
            *from_local.offset(),
        );
        if candidate >= from_local {
            return Some(candidate);
        }
    }
    None
}

/// Deterministic jitter in `[min_gap, max_gap]` given a seed (such as a hash of
/// account + last send id/timestamp).
pub fn jittered_gap_seconds(min_gap: i64, max_gap: i64, seed: u64) -> i64 {
    if max_gap <= min_gap {
        return min_gap.max(0);
    }
    let span = (max_gap - min_gap + 1) as u64;
    // SplitMix64 avalanche for uniform distribution across small seeds.
    let mut z = seed.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^= z >> 31;
    min_gap + (z % span) as i64
}

/// Normalize a Message-ID for comparison: trim whitespace, strip outer `<`/`>`, lowercase.
pub fn normalize_message_id(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed);
    stripped.trim().to_ascii_lowercase()
}

/// Extract all `<...>` Message-ID tokens from a header or text blob (normalized).
pub fn extract_message_ids(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else {
            break;
        };
        let token = after[..end].trim();
        if token.contains('@') && !token.chars().any(char::is_whitespace) {
            ids.push(token.to_ascii_lowercase());
        }
        rest = &after[end + 1..];
    }
    ids
}

/// Detect an unsubscribe reply from its subject or first non-empty body line.
/// Matches "unsubscribe", "remove me" or "no thanks" / "no thank you" (the phrase
/// `UNSUBSCRIBE_LINE` asks for), case-insensitive, ignoring Re:/Fwd:
/// prefixes and light surrounding punctuation.
pub fn is_unsubscribe_reply(subject: Option<&str>, body_plain: Option<&str>) -> bool {
    if let Some(subj) = subject {
        let cleaned = strip_subject_prefixes(subj);
        if matches_unsubscribe_phrase(&cleaned) {
            return true;
        }
    }
    if let Some(body) = body_plain {
        for line in body.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            // Ignore quoted lines (`> ...`).
            if trimmed.starts_with('>') {
                continue;
            }
            return matches_unsubscribe_phrase(trimmed);
        }
    }
    false
}

fn strip_subject_prefixes(s: &str) -> String {
    let mut cur = s.trim();
    loop {
        let lower = cur.to_ascii_lowercase();
        if lower.starts_with("re:") {
            cur = cur[3..].trim_start();
        } else if lower.starts_with("fwd:") {
            cur = cur[4..].trim_start();
        } else if lower.starts_with("fw:") {
            cur = cur[3..].trim_start();
        } else {
            break;
        }
    }
    cur.to_string()
}

fn matches_unsubscribe_phrase(line: &str) -> bool {
    let cleaned = line
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | '!' | '?' | ',' | ':' | ';'))
        .trim()
        .to_ascii_lowercase();
    if cleaned == "unsubscribe"
        || cleaned == "remove me"
        || cleaned == "please unsubscribe"
        || cleaned == "please unsubscribe me"
        || cleaned == "unsubscribe me"
        || cleaned == "please remove me"
        || cleaned == "no thanks"
        || cleaned == "no thank you"
    {
        return true;
    }
    // Also match when the line starts cleanly with "unsubscribe" or "remove me"
    // followed by whitespace/punctuation (e.g., "unsubscribe please", "remove me from your list").
    for prefix in ["unsubscribe", "remove me", "no thanks", "no thank you"] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            if rest.is_empty()
                || rest.starts_with(|c: char| c.is_whitespace() || matches!(c, '.' | '!' | ',' | ':' | '-'))
            {
                return true;
            }
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DsnClassification {
    None,
    SoftBounce,
    HardBounce,
}

/// Classify whether an inbound message is a DSN / delivery-failure bounce,
/// and distinguish hard (5.x.x / permanent) from soft (4.x.x / transient) bounces.
pub fn classify_dsn_bounce(
    from_email: Option<&str>,
    subject: Option<&str>,
    headers_raw: Option<&str>,
    body_plain: Option<&str>,
) -> DsnClassification {
    let from_lower = from_email.unwrap_or("").trim().to_ascii_lowercase();
    let subj_lower = subject.unwrap_or("").trim().to_ascii_lowercase();
    let headers_lower = headers_raw.unwrap_or("").to_ascii_lowercase();
    let body_lower = body_plain.unwrap_or("").to_ascii_lowercase();

    let is_dsn_sender = from_lower.starts_with("mailer-daemon@")
        || from_lower.starts_with("postmaster@")
        || from_lower.contains("mail-daemon")
        || from_lower.contains("bounce@");
    let is_dsn_header = headers_lower.contains("multipart/report")
        || headers_lower.contains("report-type=delivery-status")
        || headers_lower.contains("message/delivery-status")
        || headers_lower.contains("auto-submitted: auto-replied")
            && (subj_lower.contains("delivery") || subj_lower.contains("undeliverable"));
    let is_dsn_subject = subj_lower.contains("delivery status notification")
        || subj_lower.contains("undelivered mail returned")
        || subj_lower.contains("mail delivery failed")
        || subj_lower.contains("undeliverable:")
        || subj_lower.contains("address not found")
        || subj_lower.contains("returned mail:");

    if !(is_dsn_sender || is_dsn_header || is_dsn_subject) {
        return DsnClassification::None;
    }

    // Look for RFC 3463 enhanced status codes (5.x.x = permanent, 4.x.x = transient)
    // or classic 5xx SMTP codes / permanent-failure phrasing.
    let combined = format!("{headers_lower}\n{body_lower}\n{subj_lower}");

    if has_enhanced_status(&combined, '5')
        || combined.contains("550 ")
        || combined.contains("551 ")
        || combined.contains("552 ")
        || combined.contains("553 ")
        || combined.contains("554 ")
        || combined.contains("address not found")
        || combined.contains("user unknown")
        || combined.contains("no such user")
        || combined.contains("does not exist")
        || combined.contains("mailbox unavailable")
        || combined.contains("permanent error")
        || combined.contains("action: failed")
        || combined.contains("5.1.1")
        || combined.contains("5.1.2")
    {
        return DsnClassification::HardBounce;
    }

    if has_enhanced_status(&combined, '4')
        || combined.contains("421 ")
        || combined.contains("450 ")
        || combined.contains("451 ")
        || combined.contains("452 ")
        || combined.contains("temporary")
        || combined.contains("try again later")
        || combined.contains("action: delayed")
    {
        return DsnClassification::SoftBounce;
    }

    // Default to SoftBounce when clearly a DSN without a permanent-failure indicator,
    // so we don't globally suppress addresses on ambiguous delay notices.
    DsnClassification::SoftBounce
}

fn has_enhanced_status(text: &str, class: char) -> bool {
    // Match `status: 5.x.y` or standalone `5.x.y` (digits separated by dots).
    let bytes = text.as_bytes();
    let target = class as u8;
    for i in 0..bytes.len() {
        if bytes[i] == target && i + 4 < bytes.len() && bytes[i + 1] == b'.' {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if !prev_ok {
                continue;
            }
            if bytes[i + 2].is_ascii_digit() && bytes[i + 3] == b'.' && bytes[i + 4].is_ascii_digit()
            {
                return true;
            }
        }
    }
    false
}

/// Evaluate campaign-level stop-rule rate thresholds.
/// Returns `Some("bounce_threshold")` or `Some("unsubscribe_threshold")` when tripped.
pub fn evaluate_rate_thresholds(
    total_sends: usize,
    bounces: usize,
    consecutive_bounces: usize,
    unsubscribes: usize,
) -> Option<&'static str> {
    if consecutive_bounces >= CONSECUTIVE_BOUNCES_THRESHOLD {
        return Some("bounce_threshold");
    }
    if total_sends >= BOUNCE_RATE_MIN_SENDS
        && (bounces as f64 / total_sends as f64) > BOUNCE_RATE_THRESHOLD
    {
        return Some("bounce_threshold");
    }
    if total_sends >= UNSUB_RATE_MIN_SENDS
        && (unsubscribes as f64 / total_sends as f64) > UNSUB_RATE_THRESHOLD
    {
        return Some("unsubscribe_threshold");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn slots_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn template_rendering_substitutes_declared_slots() {
        let declared = vec!["first_name".into(), "company".into()];
        let vals = slots_map(&[("first_name", "Alex"), ("company", "Northwind")]);
        let rendered = render_template(
            "Hi {{first_name}}, saw {{company}} launched.",
            &declared,
            &vals,
        )
        .unwrap();
        assert_eq!(rendered, "Hi Alex, saw Northwind launched.");
    }

    #[test]
    fn template_rendering_rejects_undeclared_slot() {
        let declared = vec!["first_name".into()];
        let vals = slots_map(&[("first_name", "Alex"), ("company", "Northwind")]);
        let err = render_template("Hi {{first_name}} at {{company}}", &declared, &vals)
            .unwrap_err();
        assert_eq!(err, TemplateError::UndeclaredSlot("company".into()));
    }

    #[test]
    fn template_rendering_rejects_missing_or_blank_slot_value() {
        let declared = vec!["first_name".into(), "company".into()];
        let vals = slots_map(&[("first_name", "Alex"), ("company", "   ")]);
        let err = render_template("Hi {{first_name}} at {{company}}", &declared, &vals)
            .unwrap_err();
        assert_eq!(err, TemplateError::MissingSlotValue("company".into()));
        assert_eq!(
            check_recipient_slots(&declared, &vals).unwrap_err(),
            "company"
        );
    }

    #[test]
    fn validate_steps_rejects_undeclared_slots_and_bad_order() {
        let declared = vec!["first_name".into()];
        let bad = vec![CanonicalStep {
            step_order: 1,
            subject_template: Some("Quick note for {{unknown_slot}}".into()),
            body_template: "Hi {{first_name}}".into(),
            delay_days: 0,
            delay_seconds_override: None,
        }];
        assert_eq!(
            validate_steps_against_slots(&declared, &bad).unwrap_err(),
            TemplateError::UndeclaredSlot("unknown_slot".into())
        );

        let too_many: Vec<CanonicalStep> = (1..=4)
            .map(|i| CanonicalStep {
                step_order: i,
                subject_template: Some("Subj".into()),
                body_template: "Body".into(),
                delay_days: if i == 1 { 0 } else { 2 },
                delay_seconds_override: None,
            })
            .collect();
        assert!(matches!(
            validate_steps_against_slots(&[], &too_many),
            Err(TemplateError::InvalidSteps(_))
        ));
    }

    #[test]
    fn fingerprints_are_canonical_stable_and_byte_sensitive() {
        let s1 = CanonicalStep {
            step_order: 1,
            subject_template: Some("Hello {{first_name}}".into()),
            body_template: "Body 1".into(),
            delay_days: 0,
            delay_seconds_override: None,
        };
        let s2 = CanonicalStep {
            step_order: 2,
            subject_template: None,
            body_template: "Follow-up".into(),
            delay_days: 3,
            delay_seconds_override: None,
        };
        let h_a = compute_steps_sha256(&[s1.clone(), s2.clone()]);
        let h_b = compute_steps_sha256(&[s2.clone(), s1.clone()]);
        assert_eq!(h_a, h_b, "step order sorting makes hash order-independent");
        assert_eq!(h_a.len(), 64);

        let mut s2_mod = s2;
        s2_mod.body_template = "Follow-up!".into();
        let h_c = compute_steps_sha256(&[s1, s2_mod]);
        assert_ne!(h_a, h_c, "single-byte change must change steps_sha256");

        let r1 = CanonicalRecipient {
            email: "Alice@Northwind.Example".into(),
            slots: slots_map(&[("company", "Northwind"), ("first_name", "Alice")]),
        };
        let r2 = CanonicalRecipient {
            email: "bob@harbor.example".into(),
            slots: slots_map(&[("first_name", "Bob"), ("company", "Harbor")]),
        };
        let l_a = compute_list_sha256(&[r1.clone(), r2.clone()]);
        let l_b = compute_list_sha256(&[r2.clone(), r1.clone()]);
        assert_eq!(l_a, l_b, "recipient sorting + lowercase makes list hash canonical");

        let mut r2_mod = r2;
        r2_mod.slots.insert("company".into(), "Harbor LLC".into());
        let l_c = compute_list_sha256(&[r1, r2_mod]);
        assert_ne!(l_a, l_c, "slot value change must change list_sha256");
    }

    #[test]
    fn sending_window_checks_weekdays_and_hours() {
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let days = parse_window_days("1,2,3,4,5").unwrap();
        // 2026-11-30 is a Monday
        let mon_10 = offset.with_ymd_and_hms(2026, 11, 30, 10, 0, 0).unwrap();
        let mon_18 = offset.with_ymd_and_hms(2026, 11, 30, 18, 0, 0).unwrap();
        let sat_10 = offset.with_ymd_and_hms(2026, 11, 28, 10, 0, 0).unwrap();

        assert!(is_within_sending_window(mon_10, &days, 8, 18));
        assert!(!is_within_sending_window(mon_18, &days, 8, 18));
        assert!(!is_within_sending_window(sat_10, &days, 8, 18));

        let next = next_window_open(sat_10, &days, 8, 18).unwrap();
        assert_eq!(next, offset.with_ymd_and_hms(2026, 11, 30, 8, 0, 0).unwrap());
    }

    #[test]
    fn unsubscribe_reply_parser_handles_subject_and_first_line() {
        assert!(is_unsubscribe_reply(Some("Re: Unsubscribe"), Some("Thanks")));
        assert!(is_unsubscribe_reply(Some("Re: Quick note"), Some("\n\nUnsubscribe\n\nOn Mon...")));
        assert!(is_unsubscribe_reply(Some("Re: Quick note"), Some("Remove me from your list")));
        assert!(is_unsubscribe_reply(Some("Re: Quick note"), Some("  please remove me. ")));
        assert!(is_unsubscribe_reply(Some("Re: Quick note"), Some("No thanks\n\nOn Mon...")));
        assert!(is_unsubscribe_reply(Some("Re: Quick note"), Some("\"No thank you.\"")));
        assert!(is_unsubscribe_reply(Some("Re: Quick note"), Some("No thanks, not for us.")));
        assert!(!is_unsubscribe_reply(Some("Re: Quick note"), Some("Yes please, no thanks needed!")));
        assert!(!is_unsubscribe_reply(Some("Re: Quick note"), Some("Thanks! No thanks needed.")));
        assert!(!is_unsubscribe_reply(
            Some("Re: Quick note"),
            Some("Sounds interesting, let's chat Tuesday.\n\nIf you want to unsubscribe...")
        ));
    }

    #[test]
    fn dsn_classifier_distinguishes_hard_soft_and_normal() {
        assert_eq!(
            classify_dsn_bounce(
                Some("alice@northwind.example"),
                Some("Re: Intro"),
                None,
                Some("Sure, let's talk."),
            ),
            DsnClassification::None
        );
        assert_eq!(
            classify_dsn_bounce(
                Some("mailer-daemon@googlemail.com"),
                Some("Delivery Status Notification (Failure)"),
                Some("Content-Type: multipart/report; report-type=delivery-status"),
                Some("550 5.1.1 The email account does not exist. Original-Message-ID: <abc@try.example>"),
            ),
            DsnClassification::HardBounce
        );
        assert_eq!(
            classify_dsn_bounce(
                Some("mailer-daemon@mx.example"),
                Some("Delivery Status Notification (Delay)"),
                Some("Content-Type: multipart/report; report-type=delivery-status"),
                Some("451 4.4.1 Temporary failure, will try again later."),
            ),
            DsnClassification::SoftBounce
        );
    }

    #[test]
    fn rate_thresholds_match_spec() {
        // Below 20 sends: rate alone doesn't fire, 3 consecutive bounces does.
        assert_eq!(evaluate_rate_thresholds(10, 2, 2, 1), None);
        assert_eq!(evaluate_rate_thresholds(3, 3, 3, 0), Some("bounce_threshold"));
        // At 20 sends: 1 bounce = 5.0% (not > 5%), 2 bounces = 10% (> 5%)
        assert_eq!(evaluate_rate_thresholds(20, 1, 1, 0), None);
        assert_eq!(evaluate_rate_thresholds(20, 2, 1, 0), Some("bounce_threshold"));
        // At 100 sends: 3 unsubs = 3.0% (not > 3%), 4 unsubs = 4.0% (> 3%)
        assert_eq!(evaluate_rate_thresholds(100, 0, 0, 3), None);
        assert_eq!(evaluate_rate_thresholds(100, 0, 0, 4), Some("unsubscribe_threshold"));
    }

    #[test]
    fn email_and_suppression_validation() {
        assert!(is_valid_email("alex@northwind.example"));
        assert!(!is_valid_email("not-an-email"));
        assert!(!is_valid_email("alex@northwind.example\r\nBcc: evil@x.example"));
        assert_eq!(
            normalize_suppression_pattern(" @Northwind.Example ").unwrap(),
            ("northwind.example".into(), SuppressionKind::Domain)
        );
        assert_eq!(
            normalize_suppression_pattern("Alex@Northwind.Example").unwrap(),
            ("alex@northwind.example".into(), SuppressionKind::Address)
        );
    }

    #[test]
    fn follow_up_subject_and_footer_composition() {
        let step2 = CanonicalStep {
            step_order: 2,
            subject_template: None,
            body_template: "Bumping this".into(),
            delay_days: 3,
            delay_seconds_override: None,
        };
        let subj = render_step_subject(&step2, "Intro for Alex", &[], &BTreeMap::new()).unwrap();
        assert_eq!(subj, "Re: Intro for Alex");
        let subj2 = render_step_subject(&step2, "Re: Intro for Alex", &[], &BTreeMap::new()).unwrap();
        assert_eq!(subj2, "Re: Intro for Alex");

        let body = compose_campaign_plain_body("Hello Alex", Some("Best,\nSam"), Some("123 Main St, Austin, TX 78701"));
        assert!(body.contains("Hello Alex"));
        assert!(body.contains("Best,\nSam"));
        assert!(body.ends_with(&format!("{UNSUBSCRIBE_LINE}\n123 Main St, Austin, TX 78701")));
        assert!(!body.contains("\n--\n"), "no bulk-mail divider");
    }

    #[test]
    fn a_hidden_address_leaves_the_unsubscribe_line_last_with_no_gap() {
        let plain = compose_campaign_plain_body("Hello Alex", None, None);
        assert_eq!(plain, format!("Hello Alex\n\n{UNSUBSCRIBE_LINE}"));
        let html = compose_campaign_html_body("<p>Hello</p>", None, None).unwrap();
        assert!(html.contains("no thanks"));
        assert!(!html.contains("<br>"), "no empty line where the address was: {html}");
        let shown = compose_campaign_html_body("<p>Hello</p>", None, Some("PO Box 1\nAustin <TX>")).unwrap();
        assert!(shown.ends_with("<br>PO Box 1<br>Austin &lt;TX&gt;</div></div>"), "{shown}");
    }

    #[test]
    fn start_date_validation_rejects_past_far_and_malformed_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        assert_eq!(
            validate_new_start_date("2026-12-14", today).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()
        );
        assert!(validate_new_start_date("2026-12-04", today).is_ok(), "today is allowed");
        assert!(validate_new_start_date("2026-12-03", today).is_err(), "past is refused");
        assert!(validate_new_start_date("2028-01-01", today).is_err(), "too far out");
        assert!(validate_new_start_date("12/14/2026", today).is_err());
        assert!(validate_new_start_date("2026-12-14T08:00", today).is_err());
    }

    #[test]
    fn start_date_reached_compares_local_calendar_days() {
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let start = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let late_eve = offset.with_ymd_and_hms(2026, 12, 13, 23, 59, 0).unwrap();
        let morning = offset.with_ymd_and_hms(2026, 12, 14, 0, 1, 0).unwrap();
        assert!(!start_date_reached(late_eve, Some(start)));
        assert!(start_date_reached(morning, Some(start)));
        assert!(start_date_reached(late_eve, None), "no start date = already started");
    }

    #[test]
    fn start_date_opens_at_the_window_start_in_local_time() {
        let offset = FixedOffset::west_opt(5 * 3600).unwrap();
        let start = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let opens = start_date_opens_at(start, offset, 8);
        assert_eq!(opens, offset.with_ymd_and_hms(2026, 12, 14, 8, 0, 0).unwrap());
        assert_eq!(opens.to_utc().to_rfc3339(), "2026-12-14T13:00:00+00:00");
    }
}

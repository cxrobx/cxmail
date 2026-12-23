use crate::email::calendar as ical_util;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use chrono::{FixedOffset, TimeZone, Utc};
use mail_parser::MimeHeaders;
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

// The pure half of this module lives in `cxmail-core` so `cxmail-db` can reach
// it without depending on `cxmail-email` — that edge was the db/email import
// cycle. Re-exported here because these are still parser concepts: callers say
// `email::parser::clean_snippet`, and did before the split.
pub use cxmail_core::mail::text::{
    clean_snippet, html_to_plain_text, html_to_plain_text_public,
    normalize_unstructured_header, repair_double_encoded_utf8, AttachmentMeta,
};

const CID_INLINE_PER_IMAGE_CAP: usize = 2 * 1024 * 1024; // 2 MB
const CID_INLINE_TOTAL_CAP: usize = 5 * 1024 * 1024; // 5 MB

/// Upper bound on a stored raw header block. Real ones run 1–8 KB; a long
/// mailing-list `Received` chain can reach ~30 KB. 256 KB is far above anything
/// legitimate and exists so a malformed message that never produces a blank
/// line can't push a multi-megabyte body into `message_headers`.
pub const RAW_HEADER_CAP: usize = 256 * 1024;

/// Split the verbatim RFC 5322 header block off a raw message.
///
/// Byte-level on purpose: this must be the bytes the server sent, not a
/// re-serialization of parsed fields, or the whole point (auditing
/// `Authentication-Results` / `Received` / DKIM) is lost. Handles CRLF and
/// bare-LF terminators, since IMAP literals are CRLF but locally-appended
/// drafts and mbox imports are not. Returns `None` when there is no blank-line
/// terminator (not a message) or the block exceeds `RAW_HEADER_CAP`.
pub fn extract_raw_headers(raw: &[u8]) -> Option<String> {
    let end = find_header_block_end(raw)?;
    if end > RAW_HEADER_CAP {
        log::warn!(
            "extract_raw_headers: header block of {} bytes exceeds cap, discarding",
            end
        );
        return None;
    }
    let text = String::from_utf8_lossy(&raw[..end]).trim_end().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Normalize an IMAP `BODY[HEADER]` response into stored form.
///
/// Unlike `extract_raw_headers` this does NOT require a blank-line terminator:
/// the server already sent the header block on its own, and whether it appends
/// the trailing CRLFCRLF varies. Same cap applies.
pub fn header_block_to_string(raw: &[u8]) -> Option<String> {
    if raw.len() > RAW_HEADER_CAP {
        log::warn!(
            "header_block_to_string: {} bytes exceeds cap, discarding",
            raw.len()
        );
        return None;
    }
    let text = String::from_utf8_lossy(raw).trim_end().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Byte offset of the end of the header block (exclusive of the blank line).
fn find_header_block_end(raw: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'\n' {
            // "\n\n" or "\n\r\n" — a bare LF pair or a CRLF pair.
            if raw.get(i + 1) == Some(&b'\n') {
                return Some(i + 1);
            }
            if raw.get(i + 1) == Some(&b'\r') && raw.get(i + 2) == Some(&b'\n') {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

/// A parsed email message with all extracted fields.
#[derive(Debug, Clone, Serialize)]
pub struct ParsedMessage {
    pub subject: Option<String>,
    pub from_name: Option<String>,
    pub from_email: String,
    pub to_list: Vec<EmailAddress>,
    pub cc_list: Vec<EmailAddress>,
    pub bcc_list: Vec<EmailAddress>,
    pub date: Option<String>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub plain_text: Option<String>,
    pub html_body: Option<String>,
    pub sanitized_html: Option<String>,
    pub snippet: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
    /// Extracted attachment text is stored locally, never returned as HTML.
    #[serde(skip)]
    pub attachment_text: Vec<(String, String)>,
    pub calendar_events: Vec<ical_util::CalendarEvent>,
    pub size_bytes: u64,
    /// The verbatim RFC 5322 header block (everything before the first empty
    /// line), captured because sync throws the raw bytes away and nothing in
    /// the parsed field set can reconstruct `Authentication-Results`,
    /// `Received`, DKIM signatures or any other unmodelled header. Populated
    /// for free wherever we already hold the full raw message — see
    /// `extract_raw_headers`. `None` when the block is absent or over
    /// `RAW_HEADER_CAP`.
    pub raw_headers: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailAddress {
    pub name: Option<String>,
    pub email: String,
}

/// Parse raw RFC822 message bytes into a ParsedMessage.
pub fn parse_message(raw: &[u8]) -> ParsedMessage {
    parse_message_opts(raw, true)
}

/// Parse without extracting any attachment text: no attachment bytes reach a
/// document parser, sandboxed or not. For untrusted bulk reads (the risk
/// eval over Spam folders), where attachment names and types are all that is
/// needed. `attachment_text` comes back empty.
pub fn parse_message_without_attachment_text(raw: &[u8]) -> ParsedMessage {
    parse_message_opts(raw, false)
}

fn parse_message_opts(raw: &[u8], extract_attachment_text: bool) -> ParsedMessage {
    let message = match mail_parser::MessageParser::default().parse(raw) {
        Some(m) => m,
        None => {
            return ParsedMessage {
                subject: None,
                from_name: None,
                from_email: "unknown@unknown".to_string(),
                to_list: vec![],
                cc_list: vec![],
                bcc_list: vec![],
                date: None,
                message_id: None,
                in_reply_to: None,
                references: vec![],
                plain_text: None,
                html_body: None,
                sanitized_html: None,
                snippet: None,
                attachments: vec![],
                attachment_text: vec![],
                calendar_events: vec![],
                size_bytes: raw.len() as u64,
                // Still worth keeping when mail-parser gives up entirely —
                // a message we can't parse is exactly one someone will want to
                // inspect the headers of.
                raw_headers: extract_raw_headers(raw),
            };
        }
    };

    let subject = message.subject().map(normalize_unstructured_header);

    let (from_name, from_email) = message
        .from()
        .and_then(|addr| addr.first())
        .map(|a| {
            (
                a.name().map(|n| n.to_string()),
                a.address().unwrap_or("unknown@unknown").to_string(),
            )
        })
        .unwrap_or((None, "unknown@unknown".to_string()));

    let to_list = message
        .to()
        .map(|addr| extract_addresses(addr))
        .unwrap_or_default();

    let cc_list = message
        .cc()
        .map(|addr| extract_addresses(addr))
        .unwrap_or_default();

    // Bcc is symmetric to .to()/.cc(). It survives in a saved draft's MIME
    // (build_draft_raw writes a Bcc: header) so we carry it through the local
    // draft cache for reopen — see gotcha #25's sibling fix.
    let bcc_list = message
        .bcc()
        .map(|addr| extract_addresses(addr))
        .unwrap_or_default();

    let date = message.date().map(|d| {
        // Normalize to UTC so ORDER BY date DESC sorts chronologically
        let tz_secs = (d.tz_hour as i32 * 3600 + d.tz_minute as i32 * 60)
            * if d.tz_before_gmt { -1 } else { 1 };
        FixedOffset::east_opt(tz_secs)
            .and_then(|offset| {
                offset
                    .with_ymd_and_hms(
                        d.year as i32, d.month as u32, d.day as u32,
                        d.hour as u32, d.minute as u32, d.second as u32,
                    )
                    .single()
            })
            .map(|dt| dt.with_timezone(&Utc).to_rfc3339())
            .unwrap_or_else(|| d.to_rfc3339())
    });

    let message_id = message.message_id().map(|s| s.to_string());
    let in_reply_to = message.in_reply_to().as_text().map(|s| s.to_string());
    let references: Vec<String> = message
        .references()
        .as_text_list()
        .map(|list| list.into_iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();

    let orphan = orphan_body_index(&message);
    let orphan_part = orphan.and_then(|i| message.attachment(i));
    let orphan_is_html =
        orphan_part.map_or(false, |p| content_type_of(p.headers()).as_deref() == Some("text/html"));
    let orphan_text = orphan_part.and_then(|p| p.text_contents()).map(|s| s.to_string());

    let plain_text = message
        .body_text(0)
        .map(|s| s.to_string())
        .or_else(|| orphan_text.clone().filter(|_| !orphan_is_html));
    // The promoted part takes the same road as any other HTML body below:
    // sanitize_html, then the sandboxed iframe. Never copy it straight into
    // `sanitized_html`.
    let html_body = message
        .body_html(0)
        .map(|s| s.to_string())
        .or_else(|| orphan_text.filter(|_| orphan_is_html));

    let snippet = plain_text.as_ref().map(|text| {
        clean_snippet(text)
    }).filter(|s| !s.is_empty());

    // If plain_text produced no usable snippet, try extracting text from HTML
    let snippet = snippet.or_else(|| {
        html_body.as_ref().and_then(|html| {
            let text = html_to_plain_text(html);
            let s = clean_snippet(&text);
            if s.is_empty() { None } else { Some(s) }
        })
    });

    // Sanitize HTML, falling back to stripped version if ammonia/html5ever panics
    let mut sanitized_html = html_body.as_ref().map(|html| {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sanitize_html(html))) {
            Ok(clean) => clean,
            Err(_) => {
                log::error!("sanitize_html panicked, falling back to plain text rendering");
                let escaped = html.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                format!("<pre style=\"white-space:pre-wrap\">{}</pre>", escaped)
            }
        }
    });

    // Extract attachment metadata using Message-level methods
    let attachment_count = message.attachment_count();
    log::info!(
        "parse_message: raw={} bytes, parts={}, attachment_count={}, text_body_count={}, html_body_count={}",
        raw.len(),
        message.parts.len(),
        attachment_count,
        message.text_body_count(),
        message.html_body_count(),
    );
    for (i, part) in message.parts.iter().enumerate() {
        let ct = part
            .headers
            .iter()
            .find(|h| h.name == mail_parser::HeaderName::ContentType)
            .and_then(|h| h.value.as_content_type())
            .map(|c| {
                if let Some(sub) = c.subtype() {
                    format!("{}/{}", c.ctype(), sub)
                } else {
                    c.ctype().to_string()
                }
            })
            .unwrap_or_else(|| "(none)".to_string());
        let cd = part
            .headers
            .iter()
            .find(|h| h.name == mail_parser::HeaderName::ContentDisposition)
            .and_then(|h| h.value.as_content_type())
            .map(|c| c.ctype().to_string())
            .unwrap_or_else(|| "(none)".to_string());
        log::info!("parse_message part[{}]: content-type={}, disposition={}, len={}", i, ct, cd, part.len());
    }
    let mut calendar_events = Vec::new();
    let attachment_indices = real_attachment_indices(&message, orphan);
    let referenced = referenced_cids(&message);
    let attachments: Vec<AttachmentMeta> = attachment_indices
        .iter()
        .filter_map(|&i| {
            let part = message.attachment(i)?;
            // Use the part's len and headers for metadata
            let headers = part.headers();
            let content_type = headers.iter()
                .find(|h| h.name == mail_parser::HeaderName::ContentType)
                .and_then(|h| h.value.as_content_type())
                .map(|ct| {
                    if let Some(sub) = ct.subtype() {
                        format!("{}/{}", ct.ctype(), sub)
                    } else {
                        ct.ctype().to_string()
                    }
                })
                .unwrap_or_else(|| "application/octet-stream".to_string());

            // Check for calendar events in text/calendar parts
            if content_type == "text/calendar" {
                if let Ok(text) = std::str::from_utf8(part.contents()) {
                    calendar_events.extend(ical_util::parse_ics(text));
                }
            }

            let filename = filename_from_headers(headers);
            let content_id = headers.iter()
                .find(|h| h.name == mail_parser::HeaderName::ContentId)
                .and_then(|h| h.value.as_text())
                .map(|s| s.to_string());
            // Hash transfer-decoded bytes. For text parts, mail-parser may
            // have transcoded the body, so use the original file charset.
            let content_sha256 = if part.is_encoding_problem || part.sub_parts().is_some() {
                None
            } else if matches!(part.body, mail_parser::PartType::Text(_) | mail_parser::PartType::Html(_)) {
                attachment_bytes(raw, part, usize::MAX).ok().map(|file| file_digest(&file))
            } else {
                Some(file_digest(part.contents()))
            };
            Some(AttachmentMeta {
                content_sha256,
                filename,
                content_type: content_type.clone(),
                size_bytes: part.len() as u64,
                content_id,
                is_inline: is_body_image(part, &referenced),
            })
        })
        .collect();

    // Also check for inline text/calendar body parts (not attachments)
    for i in 0..message.parts.len() {
        let part = &message.parts[i];
        if let Some(ct) = part.headers.iter()
            .find(|h| h.name == mail_parser::HeaderName::ContentType)
            .and_then(|h| h.value.as_content_type())
        {
            if ct.ctype() == "text" && ct.subtype() == Some("calendar") {
                if let Some(body) = part.text_contents() {
                    if calendar_events.is_empty() {
                        calendar_events.extend(ical_util::parse_ics(body));
                    }
                }
            }
        }
    }

    // Inline cid: image refs as data: URLs. Walk every part (not just
    // attachments — iPhone-style multipart/related inline images aren't
    // surfaced through `message.attachment(i)`). Dedupe by normalized
    // Content-ID.
    if let Some(html) = sanitized_html.as_ref() {
        if html.contains("cid:") {
            let mut cid_parts: HashMap<String, (String, Vec<u8>)> = HashMap::new();
            for part in message.parts.iter() {
                let content_type = part
                    .headers
                    .iter()
                    .find(|h| h.name == mail_parser::HeaderName::ContentType)
                    .and_then(|h| h.value.as_content_type())
                    .map(|ct| {
                        if let Some(sub) = ct.subtype() {
                            format!("{}/{}", ct.ctype(), sub)
                        } else {
                            ct.ctype().to_string()
                        }
                    });
                let Some(content_type) = content_type else { continue };
                if !content_type.starts_with("image/") {
                    continue;
                }
                let raw_cid = part
                    .headers
                    .iter()
                    .find(|h| h.name == mail_parser::HeaderName::ContentId)
                    .and_then(|h| h.value.as_text());
                let Some(raw_cid) = raw_cid else { continue };
                let key = normalize_cid(raw_cid);
                if key.is_empty() {
                    continue;
                }
                cid_parts
                    .entry(key)
                    .or_insert_with(|| (content_type, part.contents().to_vec()));
            }

            if !cid_parts.is_empty() {
                // A draft CXMail saved had these pictures in its body, however
                // large: one left as `cid:` would be lost on the next save.
                let ours = message
                    .header(crate::email::draft_local::DRAFT_ID_HEADER)
                    .is_some();
                let rewritten = if ours {
                    inline_cid_images_within(html, &cid_parts, usize::MAX, usize::MAX)
                } else {
                    inline_cid_images(html, &cid_parts)
                };
                sanitized_html = Some(rewritten);
            }
        }
    }

    let attachment_text = (0..if extract_attachment_text { attachment_indices.len().min(10) } else { 0 })
        .filter_map(|i| {
            let part = message.attachment(attachment_indices[i])?;
            let meta = attachments.get(i)?;
            let name = meta.filename.as_deref().unwrap_or("attachment");
            let text =
                crate::email::document_text::extract(name, &meta.content_type, part.contents())?;
            let paged = meta.content_type == "application/pdf" || name.to_ascii_lowercase().ends_with(".pdf");
            Some(document_passages(i, name, &text, paged, false))
        })
        .flatten()
        .collect();
    ParsedMessage {
        subject,
        from_name,
        from_email,
        to_list,
        cc_list,
        bcc_list,
        date,
        message_id,
        in_reply_to,
        references,
        plain_text,
        html_body,
        sanitized_html,
        snippet,
        attachments,
        attachment_text,
        calendar_events,
        size_bytes: raw.len() as u64,
        raw_headers: extract_raw_headers(raw),
    }
}

/// Return the top-level MIME headers and the untouched body of an IMAP draft.
///
/// The SMTP builder supplies fresh message headers. Copy only MIME fields,
/// including their folded lines, so draft metadata and Bcc can't leak.
pub fn reviewed_draft_mime(raw: &[u8]) -> Result<(Vec<u8>, &[u8]), &'static str> {
    let invalid = "The draft has malformed headers. Reopen and save it before sending.";
    let end = find_header_block_end(raw)
        .filter(|&end| end <= RAW_HEADER_CAP)
        .ok_or(invalid)?;
    let body = raw[end..]
        .strip_prefix(b"\r\n")
        .or_else(|| raw[end..].strip_prefix(b"\n"))
        .ok_or(invalid)?;
    let mut headers = Vec::new();
    let mut keep = false;
    for line in raw[..end].split_inclusive(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\n").ok_or(invalid)?;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().any(|&b| b.is_ascii_control() && b != b'\t') {
            return Err(invalid);
        }
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            let colon = line.iter().position(|&b| b == b':').ok_or(invalid)?;
            let name = &line[..colon];
            if name.is_empty() || name.iter().any(|&b| !b.is_ascii_graphic()) {
                return Err(invalid);
            }
            keep = [
                b"Content-Type".as_slice(),
                b"Content-Transfer-Encoding",
                b"Content-Disposition",
                b"Content-ID",
                b"Content-Description",
                b"Content-Language",
                b"Content-Location",
            ]
            .iter()
            .any(|field| name.eq_ignore_ascii_case(field));
        }
        if keep {
            headers.extend_from_slice(line);
            headers.extend_from_slice(b"\r\n");
        }
    }
    headers.extend_from_slice(b"\r\n");
    Ok((headers, body))
}

/// Signature, quoted history and complex HTML below the editable prose travel
/// with the original file parts when editing a draft as plain text.
pub(super) fn draft_html_parts(html: &str) -> (&str, &str) {
    static TAIL: OnceLock<Regex> = OnceLock::new();
    let tail = TAIL.get_or_init(|| {
        Regex::new(r#"(?is)<(?:table|blockquote)\b|<div\b[^>]*(?:data-cx-signature|email-signature|gmail_quote)[^>]*>"#)
            .expect("draft tail expression")
    });
    html.split_at(tail.find(html).map_or(html.len(), |m| m.start()))
}

pub fn editable_draft_text(parsed: &ParsedMessage) -> String {
    if let Some(html) = &parsed.html_body {
        let (prose, _) = draft_html_parts(html);
        html_to_plain_text(prose)
    } else {
        parsed.plain_text.clone().unwrap_or_default()
    }
    .trim()
    .replace("\r\n", "\n")
}

pub fn editable_draft_tail(parsed: &ParsedMessage) -> Option<&str> {
    let (_, tail) = draft_html_parts(parsed.sanitized_html.as_deref()?);
    (!tail.trim().is_empty()).then_some(tail)
}

/// Prose markup a phone may edit and write back: block structure, emphasis and
/// links. Everything else (attributes, styles, spans, fonts) is dropped; the
/// inline font styles are re-applied when the edit is saved.
pub fn sanitize_draft_prose_html(html: &str) -> String {
    let tags: HashSet<&str> = [
        "p", "br", "div", "strong", "b", "em", "i", "u", "a", "ul", "ol", "li", "h1", "h2", "h3",
    ]
    .into_iter()
    .collect();
    let attributes: HashMap<&str, HashSet<&str>> = [("a", ["href"].into_iter().collect())].into_iter().collect();
    let schemes: HashSet<&str> = ["http", "https", "mailto", "tel"].into_iter().collect();
    let html = html.to_string();
    std::panic::catch_unwind(move || {
        ammonia::Builder::new()
            .tags(tags)
            .tag_attributes(attributes)
            .generic_attributes(HashSet::new())
            .url_schemes(schemes)
            .link_rel(None)
            .clean(&html)
            .to_string()
    })
    .unwrap_or_default()
    .trim()
    .to_string()
}

/// The editable prose of an HTML draft as simple markup, so a phone can edit it
/// without losing bullets, bold or links. `None` for a plain-text draft, or
/// when the prose holds content that markup can't carry (images, rules,
/// preformatted text): those keep the plain-text editor.
pub fn editable_draft_html(parsed: &ParsedMessage) -> Option<String> {
    static UNCARRIED: OnceLock<Regex> = OnceLock::new();
    let uncarried = UNCARRIED.get_or_init(|| {
        Regex::new(r"(?i)<(?:img|pre|hr|video|audio|svg|picture|iframe|object|embed|form|input)\b")
            .expect("uncarried prose expression")
    });
    let (prose, _) = draft_html_parts(parsed.html_body.as_deref()?);
    if uncarried.is_match(prose) {
        return None;
    }
    let clean = sanitize_draft_prose_html(prose);
    (!clean.is_empty()).then_some(clean)
}

/// Rewrite the body leaves only. File parts, their MIME boundaries and their
/// encoded bytes remain in the original message.
pub fn replace_draft_prose(
    raw: &[u8],
    parsed: &ParsedMessage,
    text: &str,
    html: Option<&str>,
) -> Result<Vec<u8>, &'static str> {
    let unsupported = "The draft body format could not be edited safely.";
    let edited_html = match html {
        Some(markup) => {
            let clean = sanitize_draft_prose_html(markup);
            if clean.is_empty() && !text.trim().is_empty() {
                return Err(unsupported);
            }
            Some(crate::email::inline_styles::apply_inline_font_styles(&clean))
        }
        None => None,
    };
    let message = mail_parser::MessageParser::default().parse(raw).ok_or(unsupported)?;
    let mut parts: Vec<_> = message.html_body.iter().chain(&message.text_body).copied().collect();
    parts.sort_unstable();
    parts.dedup();
    if parts.is_empty() || parts.iter().any(|&id| id >= message.parts.len()) {
        return Err(unsupported);
    }
    let mut ranges = Vec::new();
    for id in parts {
        let part = &message.parts[id];
        if part.is_encoding_problem || part.offset_header >= part.offset_end || part.offset_end > raw.len() {
            return Err(unsupported);
        }
        let original = part.text_contents().ok_or(unsupported)?;
        let (kind, body) = match part.body {
            mail_parser::PartType::Html(_) => {
                let (_, remainder) = draft_html_parts(original);
                let prose = edited_html.clone().unwrap_or_else(|| {
                    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                    format!("<p>{}</p>", escaped.replace('\n', "<br>"))
                });
                ("text/html", format!("{prose}{remainder}"))
            }
            mail_parser::PartType::Text(_) => {
                let prose = editable_draft_text(parsed);
                // Carry a corresponding plain-text signature only when the
                // original alternative begins with the exact editable prose.
                let normalized = original.replace("\r\n", "\n");
                let tail = normalized.strip_prefix(&prose).filter(|tail| !prose.is_empty() && tail.starts_with('\n'));
                ("text/plain", format!("{text}{}", tail.unwrap_or("")))
            }
            _ => return Err(unsupported),
        };
        // Encode the entire replacement. Authored lines can never collide
        // with one of the original multipart boundary markers.
        let mut transfer = Vec::new();
        mail_builder::encoders::base64::base64_encode_mime(body.as_bytes(), &mut transfer, false)
            .map_err(|_| unsupported)?;
        let mut mime = mail_builder::mime::MimePart::new(format!("{kind}; charset=utf-8"), transfer)
            .transfer_encoding("base64");
        if let Some(cid) = part.content_id() {
            if cid.chars().any(char::is_control) { return Err(unsupported); }
            mime = mime.cid(cid.trim_matches(['<', '>']));
        }
        let mut replacement = Vec::new();
        mime.write_part(&mut replacement).map_err(|_| unsupported)?;
        ranges.push((id, part.offset_header, part.offset_end, replacement));
    }
    if let [(0, .., replacement)] = ranges.as_slice() {
        // The caller supplies the outer message headers.
        return Ok(replacement.clone());
    }
    // A multipart message's outer MIME headers still name the original boundaries.
    ranges.sort_by_key(|(_, start, _, _)| *start);
    let (headers, original_body) = reviewed_draft_mime(raw)?;
    let mut result = headers;
    let mut cursor = raw.len() - original_body.len();
    for (_, start, end, replacement) in ranges {
        let prefix = raw.get(cursor..start).ok_or(unsupported)?;
        result.extend_from_slice(prefix);
        result.extend_from_slice(&replacement);
        cursor = end;
    }
    result.extend_from_slice(&raw[cursor..]);
    Ok(result)
}

/// Add files to a draft's top-level MIME (MIME headers, a blank line, then the body:
/// what `build_edited_draft` hands the message builder). A `multipart/mixed` draft gets
/// the new parts just before its closing delimiter, so existing files, inline images
/// and the signature keep their exact bytes. Any other structure is wrapped in a new
/// `multipart/mixed` whose first part is the original, untouched. `boundary` must be
/// unique (the caller passes a fresh UUID-based one).
pub fn append_draft_files(
    mime: &[u8],
    files: &[(String, String, Vec<u8>)],
    boundary: &str,
) -> Result<Vec<u8>, &'static str> {
    let unsupported = "The draft could not take new attachments safely.";
    if files.is_empty() {
        return Ok(mime.to_vec());
    }
    let mut parts = Vec::with_capacity(files.len());
    for (name, content_type, data) in files {
        let mut part = Vec::new();
        mail_builder::mime::MimePart::new(content_type.clone(), data.clone())
            .attachment(name.clone())
            .write_part(&mut part)
            .map_err(|_| unsupported)?;
        parts.push(part);
    }
    fn trim_crlf(bytes: &[u8]) -> &[u8] {
        let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        bytes.strip_suffix(b"\r").unwrap_or(bytes)
    }
    fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        (needle.len() <= haystack.len())
            .then(|| (0..=haystack.len() - needle.len()).rev().find(|&i| haystack[i..].starts_with(needle)))
            .flatten()
    }
    let message = mail_parser::MessageParser::default().parse(mime).ok_or(unsupported)?;
    let root = message.parts.first().ok_or(unsupported)?;
    let mixed = root.content_type().filter(|ct| {
        ct.ctype().eq_ignore_ascii_case("multipart")
            && ct.subtype().is_some_and(|s| s.eq_ignore_ascii_case("mixed"))
    });
    if let Some(content_type) = mixed {
        let existing = content_type.attribute("boundary").ok_or(unsupported)?;
        if existing.is_empty() || existing.chars().any(|c| c.is_control()) {
            return Err(unsupported);
        }
        let close = format!("--{existing}--");
        let at = rfind(mime, close.as_bytes()).ok_or(unsupported)?;
        // The line break before a delimiter belongs to the delimiter.
        let insert = if mime[..at].ends_with(b"\r\n") {
            at - 2
        } else if mime[..at].ends_with(b"\n") {
            at - 1
        } else {
            return Err(unsupported);
        };
        let mut out = mime[..insert].to_vec();
        for part in &parts {
            out.extend_from_slice(format!("\r\n--{existing}\r\n").as_bytes());
            out.extend_from_slice(trim_crlf(part));
        }
        out.extend_from_slice(&mime[insert..]);
        return Ok(out);
    }
    if boundary.is_empty() || rfind(mime, boundary.as_bytes()).is_some() {
        return Err(unsupported);
    }
    let mut out = format!("Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n--{boundary}\r\n").into_bytes();
    out.extend_from_slice(trim_crlf(mime));
    for part in &parts {
        out.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
        out.extend_from_slice(trim_crlf(part));
    }
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok(out)
}

/// Files shown in draft review, in the same order as the attachment endpoint.
pub fn draft_attachment_names(raw: &[u8]) -> Vec<String> {
    let Some(message) = mail_parser::MessageParser::default().parse(raw) else {
        return Vec::new();
    };
    draft_file_parts(&message).map(|part| draft_filename(part)).collect()
}

/// Return the reviewed file, with a size limit before copying decoded bytes.
pub fn reviewed_draft_attachment(raw: &[u8], index: usize, limit: usize) -> Result<Vec<u8>, &'static str> {
    let message = mail_parser::MessageParser::default().parse(raw).ok_or("The draft could not be parsed.")?;
    let part = draft_file_parts(&message).nth(index).ok_or("That attachment is unavailable.")?;
    attachment_bytes(raw, part, limit)
}

/// Use the same MIME index as the cached attachment metadata and verify the
/// displayed filename before returning any bytes.
pub fn received_attachment(
    raw: &[u8],
    index: usize,
    filename: Option<&str>,
    limit: usize,
) -> Result<Vec<u8>, &'static str> {
    let message = mail_parser::MessageParser::default().parse(raw).ok_or("The message could not be parsed.")?;
    let mime_index = *real_attachment_indices(&message, orphan_body_index(&message))
        .get(index).ok_or("That attachment is unavailable.")?;
    let part = message.attachment(mime_index).ok_or("That attachment is unavailable.")?;
    if filename_from_headers(part.headers()).as_deref() != filename {
        return Err("The attachment changed. Reopen the message before trying again.");
    }
    attachment_bytes(raw, part, limit)
}

fn attachment_bytes(raw: &[u8], part: &mail_parser::MessagePart<'_>, limit: usize) -> Result<Vec<u8>, &'static str> {
    if part.is_encoding_problem || part.sub_parts().is_some() {
        return Err("This attachment could not be decoded.");
    }
    // mail-parser transcodes text bodies to UTF-8. A downloadable file must
    // keep its own charset and bytes after MIME transfer decoding.
    let contents = if matches!(part.body, mail_parser::PartType::Text(_) | mail_parser::PartType::Html(_)) {
        use mail_parser::{decoders, Encoding};
        let error = "This attachment could not be decoded.";
        let encoded = raw.get(part.offset_body..part.offset_end).ok_or(error)?;
        match part.encoding {
            Encoding::None => std::borrow::Cow::Borrowed(encoded),
            Encoding::Base64 => std::borrow::Cow::Owned(decoders::base64::base64_decode(encoded).ok_or(error)?),
            Encoding::QuotedPrintable => std::borrow::Cow::Owned(decoders::quoted_printable::quoted_printable_decode(encoded).ok_or(error)?),
        }
    } else {
        std::borrow::Cow::Borrowed(part.contents())
    };
    if contents.len() > limit {
        return Err("This attachment is too large to preview on the phone.");
    }
    Ok(contents.into_owned())
}

fn draft_filename(part: &mail_parser::MessagePart<'_>) -> String {
    filename_from_headers(part.headers()).unwrap_or_else(|| "attachment".into())
}

fn draft_file_parts<'a, 'r>(
    message: &'a mail_parser::Message<'r>,
) -> impl Iterator<Item = &'a mail_parser::MessagePart<'r>> + 'a {
    let referenced = referenced_cids(message);
    real_attachment_indices(message, orphan_body_index(message))
        .into_iter()
        .filter_map(move |index| {
            let part = message.attachment(index)?;
            (!is_body_image(part, &referenced)).then_some(part)
        })
}

/// Content-IDs the HTML body points at, normalized.
fn referenced_cids(message: &mail_parser::Message<'_>) -> HashSet<String> {
    static CID_REF: OnceLock<Regex> = OnceLock::new();
    let re = CID_REF.get_or_init(|| Regex::new(r#"(?i)cid:([^"'\s<>)]+)"#).expect("valid cid reference regex"));
    let mut cids = HashSet::new();
    for id in &message.html_body {
        let Some(mail_parser::PartType::Html(html)) = message.parts.get(*id).map(|p| &p.body) else { continue };
        cids.extend(re.captures_iter(html).map(|c| normalize_cid(&c[1])));
    }
    cids
}

/// Is this part a picture shown in the body, rather than a file?
///
/// The one definition for the stored `is_inline` flag, the files reloaded when a
/// draft is opened, and the files listed in draft review. They have to agree: a
/// part called a body picture is not reloaded as a file, so a wrong yes drops it
/// from the draft on the next save. The type alone doesn't decide it (an
/// attached PNG is a file), and neither does a Content-ID, because Gmail puts
/// one on every attachment: a part marked `attachment` is a body picture only
/// when the body points at it.
fn is_body_image(part: &mail_parser::MessagePart<'_>, referenced: &HashSet<String>) -> bool {
    let image = part.content_type().is_some_and(|ct| ct.ctype().eq_ignore_ascii_case("image"));
    let Some(cid) = part.content_id().filter(|_| image) else { return false };
    let attached = part.content_disposition().is_some_and(|d| d.is_attachment());
    !attached || referenced.contains(&normalize_cid(cid))
}

pub fn file_digest(data: &[u8]) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(data))
}

/// Do not renumber pages when a scanned or blank page has no selectable text.
pub fn document_passages(index: usize, name: &str, text: &str, paged: bool, ocr: bool) -> Vec<(String,String)> {
    let label = format!("Attachment {}: {}", index+1, super::attachment_safety::safe_label(name));
    let marker = if ocr { " · OCR (verify)" } else { "" };
    if !paged { return vec![(format!("{label}{marker}"),text.to_owned())]; }
    text.split('\x0c').enumerate().take(256).filter_map(|(page, body)| {
        (!body.trim().is_empty()).then(|| (format!("{label} · Page {}{marker}", page+1),body.to_owned()))
    }).collect()
}

/// Extract the binary data of an attachment by index from raw message bytes.
pub fn extract_attachment(raw: &[u8], index: usize) -> Option<(String, Vec<u8>)> {
    let message = mail_parser::MessageParser::default().parse(raw)?;
    let orphan = orphan_body_index(&message);
    let part = message.attachment(*real_attachment_indices(&message, orphan).get(index)?)?;
    let filename = filename_from_headers(part.headers())
        .unwrap_or_else(|| "attachment".to_string());
    Some((filename, part.contents().to_vec()))
}

/// Extract every attachment from a raw RFC822 message as
/// `(filename, content_type, bytes, is_inline)` tuples.
///
/// Used to reload an existing draft's attachments into the compose window so
/// they are visible to the user and preserved when the draft is re-saved or
/// sent. The `is_inline` flag marks cid: body images that are already embedded
/// as `data:` URIs in the sanitized HTML (see `inline_cid_images`); the caller
/// drops those to avoid duplicating body images, while keeping genuine file
/// attachments (see `is_body_image`).
pub fn extract_all_attachments(raw: &[u8]) -> Vec<(String, String, Vec<u8>, bool)> {
    let Some(message) = mail_parser::MessageParser::default().parse(raw) else {
        return Vec::new();
    };
    let indices = real_attachment_indices(&message, orphan_body_index(&message));
    let referenced = referenced_cids(&message);
    let mut out = Vec::with_capacity(indices.len());
    for i in indices {
        let Some(part) = message.attachment(i) else {
            continue;
        };
        let headers = part.headers();
        let content_type = headers
            .iter()
            .find(|h| h.name == mail_parser::HeaderName::ContentType)
            .and_then(|h| h.value.as_content_type())
            .map(|ct| match ct.subtype() {
                Some(sub) => format!("{}/{}", ct.ctype(), sub),
                None => ct.ctype().to_string(),
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let filename =
            filename_from_headers(headers).unwrap_or_else(|| "attachment".to_string());
        let is_inline = is_body_image(part, &referenced);
        out.push((filename, content_type, part.contents().to_vec(), is_inline));
    }
    out
}

/// The attachment index of a text part that is really the message body.
///
/// mail-parser demotes a body part to an attachment when it cannot find where
/// the part ends — a sender that omits the closing `--boundary--` gets its
/// whole message filed as a nameless `text/html` "attachment" and an empty
/// reading pane (AvantLink's affiliate mail, 2026-10-19). Only when the
/// message has NO body at all, and only for a declared `text/html` or
/// `text/plain` part with no filename and no `attachment` disposition — so a
/// real body is never replaced and a real `.html` file is never opened as one.
fn orphan_body_index(message: &mail_parser::Message<'_>) -> Option<usize> {
    if message.text_body_count() > 0 || message.html_body_count() > 0 {
        return None;
    }
    (0..message.attachment_count()).find(|&i| {
        let Some(part) = message.attachment(i) else { return false };
        let headers = part.headers();
        let is_body_type = matches!(
            content_type_of(headers).as_deref(),
            Some("text/html") | Some("text/plain")
        );
        let marked_attachment = headers
            .iter()
            .find(|h| h.name == mail_parser::HeaderName::ContentDisposition)
            .and_then(|h| h.value.as_content_type())
            .map_or(false, |cd| cd.ctype().eq_ignore_ascii_case("attachment"));
        is_body_type
            && !marked_attachment
            && filename_from_headers(headers).is_none()
            && part.text_contents().is_some()
    })
}

/// mail-parser attachment indices minus the promoted body part. Metadata,
/// `extract_attachment` and `extract_all_attachments` all go through this, so
/// a stored attachment index means the same part everywhere.
fn real_attachment_indices(message: &mail_parser::Message<'_>, orphan: Option<usize>) -> Vec<usize> {
    (0..message.attachment_count()).filter(|&i| Some(i) != orphan).collect()
}

fn content_type_of(headers: &[mail_parser::Header<'_>]) -> Option<String> {
    headers
        .iter()
        .find(|h| h.name == mail_parser::HeaderName::ContentType)
        .and_then(|h| h.value.as_content_type())
        .map(|ct| match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub).to_ascii_lowercase(),
            None => ct.ctype().to_ascii_lowercase(),
        })
}

fn filename_from_headers(headers: &[mail_parser::Header<'_>]) -> Option<String> {
    headers.iter()
        .find(|h| h.name == mail_parser::HeaderName::ContentDisposition)
        .and_then(|h| h.value.as_content_type())
        .and_then(|ct| ct.attribute("filename"))
        .or_else(|| {
            headers.iter()
                .find(|h| h.name == mail_parser::HeaderName::ContentType)
                .and_then(|h| h.value.as_content_type())
                .and_then(|ct| ct.attribute("name"))
        })
        .map(|s| s.to_string())
}

/// Extract addresses from a mail-parser Address enum.
fn extract_addresses(addr: &mail_parser::Address) -> Vec<EmailAddress> {
    addr.iter()
        .map(|a| EmailAddress {
            name: a.name().map(|n| n.to_string()),
            email: a.address().unwrap_or("").to_string(),
        })
        .collect()
}
/// Sanitize HTML email content using ammonia.
pub fn sanitize_html(html: &str) -> String {
    let mut allowed_tags: HashSet<&str> = HashSet::new();
    for tag in &[
        "p", "div", "span", "a", "img", "br", "hr",
        "b", "i", "strong", "em", "u", "s", "strike",
        "h1", "h2", "h3", "h4", "h5", "h6",
        "ul", "ol", "li",
        "table", "thead", "tbody", "tfoot", "tr", "th", "td",
        "blockquote", "pre", "code",
        "sup", "sub", "small",
        "center", "font",
    ] {
        allowed_tags.insert(tag);
    }

    let cleaned = ammonia::Builder::new()
        .tags(allowed_tags)
        .link_rel(Some("noopener noreferrer"))
        .add_generic_attributes(&["style", "class", "id", "dir", "lang"])
        .add_tag_attributes("a", &["href", "title", "target"])
        .add_tag_attributes("img", &["src", "alt", "width", "height"])
        .add_tag_attributes("td", &["colspan", "rowspan", "align", "valign", "width", "height"])
        .add_tag_attributes("th", &["colspan", "rowspan", "align", "valign", "width", "height"])
        .add_tag_attributes("table", &["cellpadding", "cellspacing", "border", "width"])
        .add_tag_attributes("font", &["color", "size", "face"])
        // cid: is required for inline image attachments; data: is required for
        // base64-embedded signature logos. Neither makes a network request, so
        // they don't carry the privacy concerns that drive remote-image blocking.
        // The attribute_filter below restricts cid:/data: to <img src=...> so
        // they can't be used as <a href=...> targets (which could navigate to
        // a data: HTML page inside the iframe).
        .url_schemes(HashSet::from(["http", "https", "mailto", "cid", "data"]))
        .attribute_filter(|element, attribute, value| {
            if (element == "a" || element == "area") && attribute == "href" {
                let lower = value.to_ascii_lowercase();
                if lower.starts_with("data:") || lower.starts_with("cid:") {
                    return None;
                }
            }
            Some(value.into())
        })
        .clean(html)
        .to_string();

    // Add target="_blank" to links
    rewrite_remote_images(&cleaned.replace("<a ", "<a target=\"_blank\" "))
}

fn rewrite_remote_images(html: &str) -> String {
    remote_image_regex().replace_all(html, rewrite_remote_image).into_owned()
}

fn remote_image_regex() -> &'static Regex {
    static REMOTE_IMAGE_RE: OnceLock<Regex> = OnceLock::new();
    REMOTE_IMAGE_RE.get_or_init(|| {
        Regex::new(r#"(?i)<img([^>]*?)\s+src="(https?://[^"]+)"([^>]*)>"#)
            .expect("valid remote image regex")
    })
}

fn rewrite_remote_image(captures: &Captures<'_>) -> String {
    let before = captures.get(1).map_or("", |value| value.as_str());
    let src = captures.get(2).map_or("", |value| value.as_str());
    let after = captures.get(3).map_or("", |value| value.as_str());

    format!(
        r#"<img{} src="" data-original-src="{}"{}>"#,
        before,
        src,
        after,
    )
}

/// Normalize a Content-ID or `cid:` URL identifier for matching. Strips angle
/// brackets, percent-decodes, lowercases. Per RFC 2392 cid: matching is
/// case-insensitive.
fn normalize_cid(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_brackets = trimmed.trim_start_matches('<').trim_end_matches('>');
    percent_decode(no_brackets).to_ascii_lowercase()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = (bytes[i + 1] as char).to_digit(16);
            let l = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn cid_image_regex() -> &'static Regex {
    static CID_IMAGE_RE: OnceLock<Regex> = OnceLock::new();
    CID_IMAGE_RE.get_or_init(|| {
        Regex::new(r#"(?i)<img([^>]*?)\s+src="cid:([^"]+)"([^>]*)>"#)
            .expect("valid cid image regex")
    })
}

/// Rewrite `<img src="cid:XXX">` references to `data:<ct>;base64,...` URLs
/// using the matching parts in `parts` (keyed by normalized Content-ID).
/// Unmatched cids are left untouched. Per-image and total size caps prevent
/// SQLite bloat — over the cap the original cid: ref stays in place.
pub fn inline_cid_images(
    html: &str,
    parts: &HashMap<String, (String, Vec<u8>)>,
) -> String {
    inline_cid_images_within(html, parts, CID_INLINE_PER_IMAGE_CAP, CID_INLINE_TOTAL_CAP)
}

fn inline_cid_images_within(
    html: &str,
    parts: &HashMap<String, (String, Vec<u8>)>,
    per_image_cap: usize,
    total_cap: usize,
) -> String {
    if parts.is_empty() {
        return html.to_string();
    }

    let mut total_inlined: usize = 0;

    cid_image_regex()
        .replace_all(html, |captures: &Captures<'_>| {
            let before = captures.get(1).map_or("", |v| v.as_str());
            let cid_raw = captures.get(2).map_or("", |v| v.as_str());
            let after = captures.get(3).map_or("", |v| v.as_str());

            let key = normalize_cid(cid_raw);
            let Some((content_type, bytes)) = parts.get(&key) else {
                return captures.get(0).map_or(String::new(), |m| m.as_str().to_string());
            };

            if bytes.len() > per_image_cap {
                log::warn!(
                    "inline_cid_images: skipping cid={} (size={} > per-image cap)",
                    cid_raw,
                    bytes.len()
                );
                return captures.get(0).map_or(String::new(), |m| m.as_str().to_string());
            }
            if total_inlined.saturating_add(bytes.len()) > total_cap {
                log::warn!(
                    "inline_cid_images: skipping cid={} (would exceed total cap)",
                    cid_raw
                );
                return captures.get(0).map_or(String::new(), |m| m.as_str().to_string());
            }

            total_inlined = total_inlined.saturating_add(bytes.len());
            let encoded = BASE64_STANDARD.encode(bytes);
            format!(
                r#"<img{} src="data:{};base64,{}"{}>"#,
                before, content_type, encoded, after
            )
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        extract_all_attachments, extract_attachment, extract_raw_headers, header_block_to_string,
        html_to_plain_text,
        inline_cid_images, normalize_unstructured_header, parse_message,
        repair_double_encoded_utf8, sanitize_html, RAW_HEADER_CAP,
    };
    use regex::Regex;
    use std::collections::HashMap;

    /// The snippet bug: `out.push(bytes[i] as char)` is a Latin-1 decode, so
    /// each UTF-8 byte of `“` became its own char and was re-encoded — the inbox
    /// list showed `âA writerâand` for `“A writer—and`. Mutation-fails if the
    /// byte accumulator is reverted to a String of `as char` pushes.
    #[test]
    fn attachment_digests_use_content_and_keep_physical_page_numbers() {
        let make = |name:&str,body:&str| {
            let raw=format!("MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\nContent-Type: text/plain\r\n\r\nHello\r\n--m\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename={name}\r\n\r\n{body}\r\n--m--\r\n");
            let parsed=super::parse_message_without_attachment_text(raw.as_bytes());
            parsed.attachments[0].content_sha256.clone().unwrap()
        };
        assert_eq!(make("final.pdf","same"),make("other.pdf","same"));
        assert_ne!(make("final.pdf","same"),make("final.pdf","else"));
        let passages=super::document_passages(0,"final.pdf","front\x0c\x0cback",true,true);
        assert_eq!(passages.len(),2);
        assert!(passages[1].0.ends_with("Page 3 · OCR (verify)"));
        assert_eq!(passages[1].1,"back");
    }

    #[test]
    fn mobile_draft_edit_keeps_signature_quote_and_file() {
        let raw = concat!(
            "From: me@example.com\r\nTo: ann@example.org\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n",
            "--m\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n",
            "--a\r\nContent-Type: text/plain\r\n\r\nHello\r\nMy signature\r\n",
            "--a\r\nContent-Type: text/html\r\n\r\n",
            "<p>Hello</p><div class=\"email-signature\"><table><tr><td>My signature</td></tr></table></div>",
            "<blockquote>Original quote</blockquote>\r\n--a--\r\n",
            "--m\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=plan.pdf\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nAAECAw==\r\n--m--\r\n",
        );
        let parsed = super::parse_message_without_attachment_text(raw.as_bytes());
        assert_eq!(super::editable_draft_text(&parsed), "Hello");
        let tail = super::editable_draft_tail(&parsed).unwrap();
        assert!(tail.starts_with("<div class=\"email-signature\">"));
        assert!(tail.contains("Original quote"));
        let edited = super::replace_draft_prose(raw.as_bytes(), &parsed, "Updated & <clear>", None).unwrap();
        let mut wire = b"From: me@example.com\r\nTo: ann@example.org\r\nMIME-Version: 1.0\r\n".to_vec();
        wire.extend(edited);
        let reopened = super::parse_message_without_attachment_text(&wire);
        let html = reopened.html_body.unwrap();
        assert!(html.contains("Updated &amp; &lt;clear&gt;"), "{html}");
        assert!(html.contains("<table>") && html.contains("My signature") && html.contains("Original quote"), "{html}");
        assert!(reopened.plain_text.unwrap().contains("Updated & <clear>"));
        assert_eq!(super::reviewed_draft_attachment(&wire, 0, 1024).unwrap(), [0, 1, 2, 3]);
    }

    /// The iPhone review screen's "Edit draft" used to receive only flattened
    /// text and save it back as one paragraph, so bullets, bold and the inline
    /// font styles were lost. The markup round trip keeps them and still
    /// carries the signature, while scripts, styles and foreign links go.
    #[test]
    fn mobile_draft_edit_keeps_formatting() {
        let raw = concat!(
            "From: me@example.com\r\nTo: ann@example.org\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n",
            "--a\r\nContent-Type: text/plain\r\n\r\nHi Jordan,\r\n* Skip the audit\r\n",
            "--a\r\nContent-Type: text/html\r\n\r\n",
            "<p style=\"font-family:Arial\">Hi Jordan,</p><ul style=\"padding-left:24px\">",
            "<li style=\"color:#222\"><strong>Skip the audit.</strong> Paid twice.</li></ul>",
            "<div class=\"email-signature\"><table><tr><td>My signature</td></tr></table></div>\r\n--a--\r\n",
        );
        let parsed = super::parse_message_without_attachment_text(raw.as_bytes());
        let markup = super::editable_draft_html(&parsed).unwrap();
        assert_eq!(markup, "<p>Hi Jordan,</p><ul><li><strong>Skip the audit.</strong> Paid twice.</li></ul>");

        let edited_markup = "<p>Hi Jordan,</p><ul><li><strong>Skip the audit.</strong> Paid twice.</li>\
            <li><em>Clarify</em> the fee <a href=\"https://plan.example\" onclick=\"x()\">here</a></li></ul>\
            <script>alert(1)</script><p style=\"color:red\">Thanks</p>";
        let edited = super::replace_draft_prose(raw.as_bytes(), &parsed,
            "Hi Jordan,\n• Skip the audit. Paid twice.\n• Clarify the fee here\nThanks", Some(edited_markup)).unwrap();
        let mut wire = b"From: me@example.com\r\nTo: ann@example.org\r\nMIME-Version: 1.0\r\n".to_vec();
        wire.extend(edited);
        let reopened = super::parse_message_without_attachment_text(&wire);
        let html = reopened.html_body.clone().unwrap();
        assert!(html.contains("<ul style=\"font-family:Arial") && html.contains("<strong>Skip the audit.</strong>"), "{html}");
        assert!(html.contains("<em>Clarify</em>") && html.contains("href=\"https://plan.example\""), "{html}");
        assert!(!html.contains("onclick") && !html.contains("alert") && !html.contains("color:red"), "{html}");
        assert!(html.contains("My signature"), "{html}");
        assert!(reopened.plain_text.as_deref().unwrap().contains("• Clarify the fee here"));
        // Reopened, the markup is what the phone sees next time.
        assert!(super::editable_draft_html(&reopened).unwrap().contains("<li><em>Clarify</em>"));
    }

    #[test]
    fn prose_with_images_keeps_the_plain_text_editor() {
        let raw = "From: me@example.com\r\nContent-Type: text/html\r\n\r\n<p>See <img src=\"cid:x\"> this</p>\r\n";
        let parsed = super::parse_message_without_attachment_text(raw.as_bytes());
        assert_eq!(super::editable_draft_html(&parsed), None);
    }

    fn top_mime(raw: &[u8]) -> Vec<u8> {
        let (mut headers, body) = super::reviewed_draft_mime(raw).unwrap();
        headers.extend_from_slice(body);
        headers
    }
    fn wire(mime: Vec<u8>) -> Vec<u8> {
        let mut wire = b"From: me@example.com\r\nTo: ann@example.org\r\nMIME-Version: 1.0\r\n".to_vec();
        wire.extend(mime);
        wire
    }

    /// A phone edit that adds a file to a draft that already has one: the new part
    /// goes before the closing delimiter, every original byte is kept, and the
    /// draft stays editable and sendable.
    #[test]
    fn appended_files_join_an_existing_mixed_draft() {
        let raw = concat!(
            "From: me@example.com\r\nTo: ann@example.org\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n",
            "--m\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n",
            "--a\r\nContent-Type: text/plain\r\n\r\nHello\r\nMy signature\r\n",
            "--a\r\nContent-Type: text/html\r\n\r\n",
            "<p>Hello</p><div class=\"email-signature\"><table><tr><td>My signature</td></tr></table></div>\r\n--a--\r\n",
            "--m\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=plan.pdf\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nAAECAw==\r\n--m--\r\n",
        );
        let photo = vec![0xFF, 0xD8, 0xFF, 0xE0, 9, 8, 7];
        let files = vec![("Quote v2.jpg".to_string(), "image/jpeg".to_string(), photo.clone())];
        let mime = super::append_draft_files(&top_mime(raw.as_bytes()), &files, "unused-boundary").unwrap();
        assert!(!String::from_utf8_lossy(&mime).contains("unused-boundary"), "an existing mixed draft is not re-wrapped");
        let wire = wire(mime);
        assert_eq!(super::draft_attachment_names(&wire), ["plan.pdf", "Quote v2.jpg"]);
        assert_eq!(super::reviewed_draft_attachment(&wire, 0, 1024).unwrap(), [0, 1, 2, 3]);
        assert_eq!(super::reviewed_draft_attachment(&wire, 1, 1024).unwrap(), photo);
        let parsed = super::parse_message_without_attachment_text(&wire);
        assert_eq!(super::editable_draft_text(&parsed), "Hello");
        assert!(super::editable_draft_tail(&parsed).unwrap().contains("My signature"));
        let edited = super::replace_draft_prose(&wire, &parsed, "Updated", None).unwrap();
        let reopened = wire_reparse(edited);
        assert!(reopened.0.contains("Updated") && reopened.0.contains("My signature"));
        assert_eq!(reopened.1, ["plan.pdf", "Quote v2.jpg"]);
    }

    #[test]
    fn received_attachment_uses_the_cached_index_and_preserves_the_file_charset() {
        let raw = concat!(
            "From: ann@example.org\r\nTo: me@example.com\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n",
            "--m\r\nContent-Type: text/plain\r\n\r\nHere are the files.\r\n",
            "--m\r\nContent-Type: image/png\r\nContent-ID: <logo>\r\n",
            "Content-Disposition: inline; filename=logo.png\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nAAECAw==\r\n",
            "--m\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Disposition: attachment; filename=notes.txt\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nY2Fm6Q==\r\n",
            "--m\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=notes.txt\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nc2Vjb25k\r\n--m--\r\n",
        ).as_bytes();
        let parsed = super::parse_message_without_attachment_text(raw);
        assert_eq!(parsed.attachments[0].filename.as_deref(), Some("logo.png"));
        assert_eq!(parsed.attachments[1].filename.as_deref(), Some("notes.txt"));
        assert_eq!(super::received_attachment(raw, 1, Some("notes.txt"), 25).unwrap(), b"caf\xe9");
        assert_eq!(super::received_attachment(raw, 2, Some("notes.txt"), 25).unwrap(), b"second");
        assert!(super::received_attachment(raw, 0, Some("notes.txt"), 25).is_err());
        assert!(super::received_attachment(raw, 1, Some("notes.txt"), 3).is_err());
    }

    fn wire_reparse(mime: Vec<u8>) -> (String, Vec<String>) {
        let wire = wire(mime);
        let parsed = super::parse_message_without_attachment_text(&wire);
        (parsed.html_body.unwrap_or_default(), super::draft_attachment_names(&wire))
    }

    /// A draft with no files yet is wrapped once; a second addition joins that
    /// wrapper rather than nesting another one.
    #[test]
    fn appended_files_wrap_a_single_part_draft_once() {
        let raw = b"From: me@example.com\r\nTo: ann@example.org\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Sounds good.</p>\r\n";
        let first = vec![("a.txt".to_string(), "text/plain".to_string(), b"alpha".to_vec())];
        let once = super::append_draft_files(&top_mime(raw), &first, "cxmail-b1").unwrap();
        let (html, names) = wire_reparse(once.clone());
        assert!(html.contains("Sounds good."), "{html}");
        assert_eq!(names, ["a.txt"]);
        let wire_once = wire(once.clone());
        assert_eq!(super::reviewed_draft_attachment(&wire_once, 0, 1024).unwrap(), b"alpha");
        let second = vec![("b.pdf".to_string(), "application/pdf".to_string(), b"%PDF-1".to_vec())];
        let twice = super::append_draft_files(&top_mime(&wire_once), &second, "cxmail-b2").unwrap();
        assert!(!String::from_utf8_lossy(&twice).contains("cxmail-b2"), "no second wrapper");
        let (html, names) = wire_reparse(twice);
        assert!(html.contains("Sounds good."));
        assert_eq!(names, ["a.txt", "b.pdf"]);
        // A boundary already present in the draft is refused rather than reused.
        assert!(super::append_draft_files(&top_mime(raw), &first, "Sounds").is_err());
        assert_eq!(super::append_draft_files(&top_mime(raw), &[], "x").unwrap(), top_mime(raw));
    }

    #[test]
    fn html_to_plain_text_keeps_multibyte_characters_intact() {
        let html = "<p>\u{201C}A writer\u{2014}and, I believe, generally all \
                    persons\u{2014}must think\u{201D} \u{2014} caf\u{e9}, na\u{ef}ve, \u{1f600}</p>";
        let text = html_to_plain_text(html);

        assert!(text.contains("\u{201C}A writer\u{2014}and"), "got: {text:?}");
        assert!(text.contains("caf\u{e9}"), "got: {text:?}");
        assert!(text.contains("na\u{ef}ve"), "got: {text:?}");
        assert!(text.contains('\u{1f600}'), "4-byte char lost: {text:?}");
        // The tell-tale mojibake lead byte, and the invisible C1 controls that
        // made the corruption hard to see in the UI.
        assert!(!text.contains('\u{e2}'), "double-encoded: {text:?}");
        assert!(
            !text.chars().any(|c| ('\u{80}'..='\u{9f}').contains(&c)),
            "C1 control leaked: {text:?}"
        );
    }

    /// A multi-byte character inside a tag must be skipped whole, not half —
    /// the state machine only transitions on ASCII `<`/`>`, so this holds.
    #[test]
    fn html_to_plain_text_skips_non_ascii_inside_tags_cleanly() {
        let text = html_to_plain_text("<a title=\"caf\u{e9} \u{2014} ol\u{e9}\">visible\u{2019}s</a>");
        assert_eq!(text.trim(), "visible\u{2019}s");
    }

    #[test]
    fn repair_double_encoded_utf8_restores_the_original_text() {
        // Exactly what uid 108123 held: C3A2 C280 C29C for a single `“`.
        let broken = "\u{e2}\u{80}\u{9c}A writer\u{e2}\u{80}\u{94}and";
        assert_eq!(
            repair_double_encoded_utf8(broken).as_deref(),
            Some("\u{201C}A writer\u{2014}and")
        );
    }

    /// The invisible-char strip ran AFTER the mangling, so mangled zero-widths
    /// survived into stored snippets. Un-mangling one has to strip it, or the
    /// repaired snippet differs from what the fixed code now produces.
    #[test]
    fn repair_double_encoded_utf8_strips_the_zero_widths_the_bug_smuggled_past() {
        // U+200B (E2 80 8B) decoded as Latin-1.
        let broken = "hi\u{e2}\u{80}\u{8b}there";
        assert_eq!(repair_double_encoded_utf8(broken).as_deref(), Some("hithere"));
    }

    /// The guards, and the whole reason this is safe to run over every stored
    /// snippet: legitimate text is left alone rather than mangled in reverse.
    #[test]
    fn repair_double_encoded_utf8_declines_text_that_is_not_mojibake() {
        for clean in [
            "plain ascii only",
            "Caf\u{e9} au lait",       // E9 alone is not valid UTF-8
            "\u{e2}me et conscience",  // E2 not followed by a continuation byte
            "\u{201C}already fixed\u{201D}", // > U+00FF, fails guard 1
            "R\u{e9}sum\u{e9}",
            "",
        ] {
            assert_eq!(repair_double_encoded_utf8(clean), None, "mangled: {clean:?}");
        }
    }

    /// `clean_snippet` truncates at 200 bytes on a char boundary, which for
    /// mojibake lands mid-logical-sequence and strands a lead byte. One dangling
    /// byte at the tail used to reject the entire 191-char snippet.
    #[test]
    fn repair_double_encoded_utf8_survives_a_truncated_tail() {
        // "…22:11:50 EDT" then a stranded C2 (lead byte of a 2-byte sequence).
        let broken = "22:11:50 EDT\u{c2}";
        assert_eq!(
            repair_double_encoded_utf8(broken).as_deref(),
            Some("22:11:50 EDT")
        );
        // A dangling sequence anywhere but the end means genuinely malformed
        // data, so that run is left alone rather than silently shortened.
        let mid = "a\u{c2}\u{34f}b";
        assert_eq!(repair_double_encoded_utf8(mid), None);
    }

    /// Entities are decoded AFTER the mangling ran, so a real U+034F can sit
    /// beside corrupted bytes. Whole-string guard 1 threw the row away over that
    /// one good char; per-piece keeps it and repairs the rest.
    #[test]
    fn repair_double_encoded_utf8_repairs_around_characters_that_survived() {
        let broken = "you can\u{e2}\u{80}\u{99}t \u{34f}be bothered\u{34f}";
        assert_eq!(
            repair_double_encoded_utf8(broken).as_deref(),
            Some("you can\u{2019}t \u{34f}be bothered\u{34f}")
        );
    }

    /// Idempotent — the migration is safe to re-run, and an older binary
    /// stamping the schema version back down re-runs it (gotchas #26, #37).
    #[test]
    fn repair_double_encoded_utf8_is_idempotent() {
        let broken = "\u{e2}\u{80}\u{9c}quoted\u{e2}\u{80}\u{9d}";
        let once = repair_double_encoded_utf8(broken).expect("repairs once");
        assert_eq!(repair_double_encoded_utf8(&once), None);
    }

    /// The motivating header (T21): a DMARC verdict cannot be recovered from any
    /// parsed field, so the block has to be kept byte-for-byte.
    #[test]
    fn extract_raw_headers_keeps_unmodelled_headers_verbatim() {
        let raw = b"Received: from mail.example.com (mail.example.com [203.0.113.9])\r\n\
                    \tby mx.google.com with ESMTPS id abc123\r\n\
                    Authentication-Results: mx.google.com;\r\n\
                    \tdkim=pass header.i=@example.com;\r\n\
                    \tdmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=example.com\r\n\
                    Subject: hello\r\n\
                    \r\n\
                    Body text that must NOT appear.\r\n";
        let headers = extract_raw_headers(raw).expect("header block");
        assert!(headers.contains("Authentication-Results: mx.google.com;"));
        assert!(
            headers.contains("dmarc=pass (p=REJECT sp=REJECT dis=NONE)"),
            "folded continuation must survive: {headers}"
        );
        assert!(headers.contains("203.0.113.9"), "Received chain must survive");
        assert!(
            !headers.contains("Body text"),
            "body must be excluded: {headers}"
        );
    }

    #[test]
    fn extract_raw_headers_handles_bare_lf_and_missing_terminator() {
        // Locally-appended drafts and mbox imports are LF-terminated, not CRLF.
        let lf = extract_raw_headers(b"Subject: x\nFrom: a@b.c\n\nbody").expect("LF block");
        assert_eq!(lf, "Subject: x\nFrom: a@b.c");
        // No blank line at all => not a message; better to store nothing than
        // to store the entire body under the name "headers".
        assert!(extract_raw_headers(b"Subject: x\r\nFrom: a@b.c\r\n").is_none());
        assert!(extract_raw_headers(b"").is_none());
    }

    #[test]
    fn extract_raw_headers_refuses_an_oversized_block() {
        let mut raw = Vec::new();
        while raw.len() <= RAW_HEADER_CAP {
            raw.extend_from_slice(b"X-Padding: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n");
        }
        raw.extend_from_slice(b"\r\nbody");
        assert!(extract_raw_headers(&raw).is_none());
    }

    /// A `BODY[HEADER]` response arrives without a body, so requiring the blank
    /// line (as `extract_raw_headers` does) would reject the lazy-fetch path's
    /// output on any server that omits the trailing CRLFCRLF.
    #[test]
    fn header_block_to_string_does_not_require_a_terminator() {
        assert_eq!(
            header_block_to_string(b"Subject: x\r\nFrom: a@b.c\r\n").as_deref(),
            Some("Subject: x\r\nFrom: a@b.c")
        );
        assert!(header_block_to_string(b"   \r\n").is_none());
    }

    #[test]
    fn parse_message_populates_raw_headers() {
        let raw = b"From: a@b.c\r\nSubject: hi\r\nX-Custom: kept\r\n\r\nbody\r\n";
        let parsed = parse_message(raw);
        let headers = parsed.raw_headers.expect("raw_headers populated");
        assert!(headers.contains("X-Custom: kept"));
    }

    /// AvantLink's shape: one text/html part and no closing `--NextPart--`.
    fn unterminated_mixed(part_headers: &str, body: &str) -> String {
        format!(
            "From: a@example.com\r\nTo: b@example.com\r\nSubject: Test\r\n\
MIME-Version: 1.0\r\nContent-type: multipart/mixed; boundary=\"NextPart\"\r\n\r\n\
--NextPart\r\n{part_headers}\r\n{body}\r\n"
        )
    }

    #[test]
    fn unterminated_html_part_becomes_the_body_and_is_sanitized() {
        let raw = unterminated_mixed(
            "Content-Type: text/html; charset=us-ascii\r\n",
            "<p class=\"p1\">Thank you for your interest.</p><script>alert('x')</script>\
<img src=\"x\" onerror=\"alert(1)\">",
        );
        let parsed = parse_message(raw.as_bytes());
        let html = parsed.sanitized_html.expect("orphan part promoted to the body");
        assert!(html.contains("Thank you for your interest."), "{html}");
        assert!(!html.contains("<script"), "script tag survived: {html}");
        assert!(!html.contains("alert"), "script content or handler survived: {html}");
        assert!(!html.contains("onerror"), "event handler survived: {html}");
        assert!(parsed.attachments.is_empty(), "body still listed as an attachment");
        assert_eq!(parsed.snippet.as_deref(), Some("Thank you for your interest."));
        assert!(extract_all_attachments(raw.as_bytes()).is_empty());
        assert!(extract_attachment(raw.as_bytes(), 0).is_none());
    }

    #[test]
    fn unterminated_plain_part_becomes_plain_text() {
        let raw = unterminated_mixed("Content-Type: text/plain\r\n", "Hello there");
        let parsed = parse_message(raw.as_bytes());
        assert_eq!(parsed.plain_text.as_deref().map(str::trim), Some("Hello there"));
        assert!(parsed.html_body.is_none());
        assert!(parsed.attachments.is_empty());
    }

    #[test]
    fn a_named_or_attachment_html_file_is_never_promoted() {
        for headers in [
            "Content-Type: text/html\r\nContent-Disposition: attachment\r\n",
            "Content-Type: text/html; name=\"page.html\"\r\n",
            "Content-Type: application/octet-stream\r\n",
        ] {
            let raw = unterminated_mixed(headers, "<p>file</p>");
            let parsed = parse_message(raw.as_bytes());
            assert!(parsed.html_body.is_none(), "promoted {headers:?}");
            assert!(parsed.plain_text.is_none(), "promoted {headers:?}");
            assert_eq!(parsed.attachments.len(), 1, "lost the file for {headers:?}");
        }
    }

    #[test]
    fn a_real_body_is_never_replaced_and_attachment_indices_hold() {
        let raw = "From: a@example.com\r\nSubject: Test\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"B\"\r\n\r\n\
--B\r\nContent-Type: text/html\r\n\r\n<p>Real body</p>\r\n\
--B\r\nContent-Type: text/html\r\nContent-Disposition: attachment; filename=\"x.html\"\r\n\r\n<p>file</p>\r\n\
--B--\r\n";
        let parsed = parse_message(raw.as_bytes());
        assert!(parsed.sanitized_html.unwrap().contains("Real body"));
        assert_eq!(parsed.attachments.len(), 1);
        let (name, bytes) = extract_attachment(raw.as_bytes(), 0).expect("index 0 still the file");
        assert_eq!(name, "x.html");
        assert!(String::from_utf8_lossy(&bytes).contains("file"));
    }

    #[test]
    fn an_attached_image_is_a_file_and_a_body_image_is_not() {
        let part = |headers: &str| format!("--B\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\n{headers}\r\niVBORw0KGgo=\r\n");
        let raw = format!(
            "From: a@example.com\r\nSubject: T\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"B\"\r\n\r\n\
             --B\r\nContent-Type: text/html\r\n\r\n<p><img src=\"cid:body%40x\"><img src=\"cid:marked@x\"></p>\r\n{}{}{}{}{}--B--\r\n",
            part("Content-Disposition: attachment; filename=\"plain.png\"\r\n"),
            // Gmail gives every attachment a Content-ID.
            part("Content-Disposition: attachment; filename=\"gmail.png\"\r\nContent-ID: <f_1>\r\n"),
            // Apple Mail marks a photo inline without one; no body shows it.
            part("Content-Disposition: inline; filename=\"apple.png\"\r\n"),
            part("Content-Disposition: inline; filename=\"body.png\"\r\nContent-ID: <body@x>\r\n"),
            part("Content-Disposition: attachment; filename=\"marked.png\"\r\nContent-ID: <marked@x>\r\n"),
        );
        let files = ["plain.png", "gmail.png", "apple.png"];
        let parsed = parse_message(raw.as_bytes());
        let listed: Vec<_> = parsed.attachments.iter().filter(|a| !a.is_inline).map(|a| a.filename.clone().unwrap()).collect();
        assert_eq!(parsed.attachments.len(), 5);
        assert_eq!(listed, files, "stored metadata");
        let loaded: Vec<_> = extract_all_attachments(raw.as_bytes()).into_iter().filter(|a| !a.3).map(|a| a.0).collect();
        assert_eq!(loaded, files, "bytes reloaded into the composer");
        assert_eq!(super::draft_attachment_names(raw.as_bytes()), files, "draft review");
    }

    #[test]
    fn our_own_draft_gets_a_large_body_image_back() {
        let big = base64::Engine::encode(&super::BASE64_STANDARD, vec![0xAB; super::CID_INLINE_PER_IMAGE_CAP + 1]);
        let raw = |own: &str| format!(
            "From: a@example.com\r\n{own}Subject: T\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"B\"\r\n\r\n\
             --B\r\nContent-Type: text/html\r\n\r\n<img src=\"cid:a@x\">\r\n\
             --B\r\nContent-Type: image/png\r\nContent-ID: <a@x>\r\nContent-Transfer-Encoding: base64\r\n\r\n{big}\r\n--B--\r\n");
        let html = |own: &str| parse_message(raw(own).as_bytes()).sanitized_html.unwrap();
        assert!(html("X-CXMail-Draft-Id: d1\r\n").contains(&big));
        assert!(html("").contains("cid:a@x"), "received mail keeps the cap");
    }

    #[test]
    fn extract_all_attachments_separates_real_files_from_inline_images() {
        // multipart/mixed: html body referencing a cid: image, a real PDF
        // attachment, and the inline png that backs the cid.
        let raw = "From: a@example.com\r\n\
To: b@example.com\r\n\
Subject: Test\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\
\r\n\
--BOUND\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<p>Hello <img src=\"cid:img1\"></p>\r\n\
--BOUND\r\n\
Content-Type: application/pdf; name=\"report.pdf\"\r\n\
Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjQK\r\n\
--BOUND\r\n\
Content-Type: image/png\r\n\
Content-Disposition: inline\r\n\
Content-Id: <img1>\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
iVBORw0KGgo=\r\n\
--BOUND--\r\n";

        let atts = extract_all_attachments(raw.as_bytes());
        assert_eq!(
            atts.len(),
            2,
            "expected pdf + inline image, got {:?}",
            atts.iter().map(|a| (&a.0, &a.1, a.3)).collect::<Vec<_>>()
        );

        let pdf = atts.iter().find(|a| a.0 == "report.pdf").expect("pdf present");
        assert_eq!(pdf.1, "application/pdf");
        assert!(!pdf.2.is_empty(), "pdf bytes must be decoded");
        assert!(!pdf.3, "a real file attachment must NOT be flagged inline");

        let img = atts
            .iter()
            .find(|a| a.1.starts_with("image/"))
            .expect("inline image present");
        assert!(
            img.3,
            "a cid: inline image must be flagged inline so the caller drops it"
        );
    }

    #[test]
    fn parse_message_extracts_bcc_list() {
        // A saved draft carries a Bcc: header (build_draft_raw writes it). The
        // parser must surface it so the local draft cache can round-trip Bcc on
        // reopen (gotcha #25 sibling fix).
        let raw = "From: me@example.com\r\n\
To: a@example.com\r\n\
Cc: c@example.com\r\n\
Bcc: secret@example.com, hidden@example.com\r\n\
Subject: Test\r\n\
\r\n\
body\r\n";

        let parsed = parse_message(raw.as_bytes());
        let bcc: Vec<&str> = parsed.bcc_list.iter().map(|a| a.email.as_str()).collect();
        assert_eq!(bcc, vec!["secret@example.com", "hidden@example.com"]);
        // Sanity: the other recipient lists are unaffected.
        assert_eq!(
            parsed.to_list.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(),
            vec!["a@example.com"]
        );
        assert_eq!(
            parsed.cc_list.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(),
            vec!["c@example.com"]
        );
    }

    #[test]
    fn normalize_unescapes_amazon_style_quoted_subject() {
        assert_eq!(
            normalize_unstructured_header(r#"Shipped: \"Layla 300 Thread Count...\""#),
            r#"Shipped: "Layla 300 Thread Count...""#
        );
    }

    #[test]
    fn normalize_unescapes_double_backslash() {
        assert_eq!(normalize_unstructured_header(r"foo\\bar"), r"foo\bar");
    }

    #[test]
    fn normalize_preserves_unknown_backslash_escapes() {
        assert_eq!(normalize_unstructured_header(r"foo\nbar"), r"foo\nbar");
    }

    #[test]
    fn normalize_preserves_trailing_backslash() {
        assert_eq!(normalize_unstructured_header(r"weird\"), r"weird\");
    }

    #[test]
    fn normalize_is_noop_without_backslashes() {
        assert_eq!(
            normalize_unstructured_header("Hello \"World\""),
            "Hello \"World\""
        );
        assert_eq!(
            normalize_unstructured_header("plain subject"),
            "plain subject"
        );
    }

    #[test]
    fn normalize_is_idempotent() {
        let once = normalize_unstructured_header(r#"\"foo\""#);
        let twice = normalize_unstructured_header(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn sanitize_html_rewrites_remote_image_sources() {
        let html = r#"<p>Hello</p><img src="https://tracker.example/pixel.png" alt="pixel">"#;
        let sanitized = sanitize_html(html);
        let remote_src = Regex::new(r#"<img[^>]*\ssrc="https://tracker\.example/pixel\.png""#)
            .expect("valid image source regex");

        assert!(sanitized.contains(r#"data-original-src="https://tracker.example/pixel.png""#));
        assert!(sanitized.contains(r#"src="""#));
        assert!(!remote_src.is_match(&sanitized));
    }

    #[test]
    fn sanitize_html_preserves_http_links() {
        let html = r#"<a href="https://example.com">Example</a>"#;
        let sanitized = sanitize_html(html);

        assert!(sanitized.contains(r#"href="https://example.com""#));
        assert!(sanitized.contains(r#"target="_blank""#));
    }

    #[test]
    fn sanitize_html_preserves_inline_image_schemes() {
        let html = r#"<img src="cid:logo@signature" alt="logo"><img src="data:image/png;base64,AAAA" alt="pixel">"#;
        let sanitized = sanitize_html(html);

        assert!(sanitized.contains(r#"src="cid:logo@signature""#));
        assert!(sanitized.contains(r#"src="data:image/png;base64,AAAA""#));
    }

    #[test]
    fn sanitize_html_strips_data_and_cid_from_anchor_hrefs() {
        let html = r#"<a href="data:text/html,<script>alert(1)</script>">data</a><a href="cid:trick">cid</a><a href="DATA:text/html,x">upper</a>"#;
        let sanitized = sanitize_html(html);

        // The anchors should remain (as plain text wrappers) but their hrefs should be gone.
        assert!(!sanitized.contains("href=\"data:"));
        assert!(!sanitized.contains("href=\"cid:"));
        assert!(!sanitized.contains("href=\"DATA:"));
    }

    fn cid_parts_with(
        entries: &[(&str, &str, &[u8])],
    ) -> std::collections::HashMap<String, (String, Vec<u8>)> {
        entries
            .iter()
            .map(|(cid, ct, bytes)| (cid.to_string(), (ct.to_string(), bytes.to_vec())))
            .collect()
    }

    #[test]
    fn inline_cid_images_replaces_matching_cid_with_data_url() {
        let html = r#"<p>hi</p><img src="cid:logo@host" alt="logo">"#;
        let parts = cid_parts_with(&[("logo@host", "image/png", &[0xDE, 0xAD, 0xBE, 0xEF])]);

        let out = super::inline_cid_images(html, &parts);

        assert!(out.contains(r#"src="data:image/png;base64,3q2+7w==""#));
        assert!(!out.contains("cid:logo@host"));
    }

    #[test]
    fn inline_cid_images_strips_brackets_and_lowercases_for_match() {
        let html = r#"<img src="cid:Foo@Host" alt="x">"#;
        let parts = cid_parts_with(&[("foo@host", "image/jpeg", &[0x01, 0x02])]);

        let out = super::inline_cid_images(html, &parts);
        assert!(out.contains("data:image/jpeg;base64,"));
        assert!(!out.contains("cid:Foo@Host"));
    }

    #[test]
    fn inline_cid_images_percent_decodes_at_lookup() {
        let html = r#"<img src="cid:foo%40host" alt="x">"#;
        let parts = cid_parts_with(&[("foo@host", "image/gif", &[0x99])]);

        let out = super::inline_cid_images(html, &parts);
        assert!(out.contains("data:image/gif;base64,"));
    }

    #[test]
    fn inline_cid_images_leaves_unmatched_cid_alone() {
        let html = r#"<img src="cid:missing@host">"#;
        let parts = cid_parts_with(&[("known@host", "image/png", &[0xAA])]);

        let out = super::inline_cid_images(html, &parts);
        assert!(out.contains(r#"src="cid:missing@host""#));
        assert!(!out.contains("data:image/png"));
    }

    #[test]
    fn inline_cid_images_replaces_multiple_in_one_html() {
        let html = r#"<img src="cid:a@h"><span>x</span><img src="cid:b@h">"#;
        let parts = cid_parts_with(&[
            ("a@h", "image/png", &[0x01]),
            ("b@h", "image/png", &[0x02]),
        ]);

        let out = super::inline_cid_images(html, &parts);
        assert!(!out.contains("cid:a@h"));
        assert!(!out.contains("cid:b@h"));
        assert_eq!(out.matches("data:image/png;base64,").count(), 2);
    }

    #[test]
    fn inline_cid_images_skips_oversized_image_keeps_cid() {
        let big = vec![0xAB; super::CID_INLINE_PER_IMAGE_CAP + 1];
        let html = r#"<img src="cid:big@h"><img src="cid:small@h">"#;
        let parts = cid_parts_with(&[
            ("big@h", "image/png", big.as_slice()),
            ("small@h", "image/png", &[0x55]),
        ]);

        let out = super::inline_cid_images(html, &parts);
        assert!(out.contains(r#"src="cid:big@h""#));
        assert!(out.contains("data:image/png;base64,"));
        assert!(!out.contains(r#"src="cid:small@h""#));
    }

    #[test]
    fn inline_cid_images_does_not_touch_non_img_cid_refs() {
        let html = r#"<a href="cid:a@h">x</a><img src="cid:a@h">"#;
        let parts = cid_parts_with(&[("a@h", "image/png", &[0xFF])]);

        let out = super::inline_cid_images(html, &parts);
        assert!(out.contains(r#"<a href="cid:a@h""#));
        assert!(out.contains("<img src=\"data:image/png;base64,"));
    }

    #[test]
    fn parse_message_inlines_multipart_related_image() {
        let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
        let raw = format!(
            "From: a@b.com\r\n\
             To: c@d.com\r\n\
             Subject: inline image\r\n\
             MIME-Version: 1.0\r\n\
             Content-Type: multipart/related; boundary=BOUNDARY\r\n\
             \r\n\
             --BOUNDARY\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Content-Transfer-Encoding: 7bit\r\n\
             \r\n\
             <html><body><p>see image</p><img src=\"cid:pix@iphone\"></body></html>\r\n\
             --BOUNDARY\r\n\
             Content-Type: image/png\r\n\
             Content-Transfer-Encoding: base64\r\n\
             Content-ID: <pix@iphone>\r\n\
             Content-Disposition: inline\r\n\
             \r\n\
             {}\r\n\
             --BOUNDARY--\r\n",
            png_b64
        );

        let parsed = super::parse_message(raw.as_bytes());
        let html = parsed.sanitized_html.expect("sanitized_html present");
        assert!(
            html.contains("data:image/png;base64,"),
            "expected data: URL in sanitized html, got: {}",
            html
        );
        assert!(
            !html.contains("cid:pix@iphone"),
            "cid: ref should be replaced, got: {}",
            html
        );
    }
}

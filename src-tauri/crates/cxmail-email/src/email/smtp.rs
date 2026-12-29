use crate::db::accounts::Account;
use crate::email::gmail_alias;
use crate::email::imap;
use crate::email::oauth2;
use crate::email::providers;
use crate::error::AppError;
use crate::keychain;
use base64::Engine;
use mail_builder::MessageBuilder;
use mail_send::{Credentials, SmtpClientBuilder};
use serde::{Deserialize, Serialize};

/// Connect + auth timeout for SMTP. `mail-send`'s own default is 3600s.
const SMTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Auth mechanism to use against the SMTP server. Gmail/Outlook reject OAuth2
/// access tokens sent via AUTH PLAIN/LOGIN ("535 5.7.8 Username and Password
/// not accepted"); they must be wrapped in SASL XOAUTH2.
enum SmtpAuth {
    Plain { username: String, password: String },
    XOauth2 { username: String, token: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailRecipient {
    pub name: Option<String>,
    pub email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub content_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutgoingEmail {
    pub from_email: String,
    pub from_name: Option<String>,
    pub to: Vec<EmailRecipient>,
    pub cc: Vec<EmailRecipient>,
    pub bcc: Vec<EmailRecipient>,
    pub subject: String,
    pub html_body: String,
    pub plain_body: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub track_opens: Option<bool>,
    #[serde(default)]
    pub attachments: Vec<OutgoingAttachment>,
    #[serde(default)]
    pub list_unsubscribe: Option<String>,
}

/// Convert recipients into a single `Address::List`. Used everywhere we hand
/// off to `mail_builder::MessageBuilder` so the `To:` / `Cc:` / `Bcc:` fields
/// each emit exactly one header line. See the comment in
/// `send_email_with_message_id` for why the per-recipient loop variant is wrong.
// `pub`: shared by the Tauri compose path (`commands::compose`) and the MCP
// send path (`mcp::server`), both of which are now other crates.
pub fn to_address_list(
    recipients: &[EmailRecipient],
) -> Vec<mail_builder::headers::address::Address<'_>> {
    recipients
        .iter()
        .map(|r| match &r.name {
            Some(name) => (name.as_str(), r.email.as_str()).into(),
            None => r.email.as_str().into(),
        })
        .collect()
}

/// Strip the surrounding angle brackets from a Message-ID before handing it to
/// mail-builder's `.in_reply_to()` (or `.message_id()`), which wrap the value in
/// `<` `>` themselves. Stored Message-IDs keep their brackets (the parser does
/// not strip them), so passing one straight through yields a malformed `<<id>>`
/// `In-Reply-To` header. Trimming all leading `<` / trailing `>` is also
/// defensive against an already-doubled value.
// `pub` for the same reason as `to_address_list` above.
pub fn strip_message_id_brackets(id: &str) -> &str {
    id.trim().trim_start_matches('<').trim_end_matches('>')
}

/// Send an email via SMTP for the given account. Returns the generated Message-ID.
/// Every address the message is delivered to: To, Cc and Bcc, trimmed and
/// de-duplicated case-insensitively, in that order. The SMTP envelope is the
/// only place Bcc recipients appear (see `send_email_with_message_id`).
pub fn envelope_rcpts(email: &OutgoingEmail) -> Vec<&str> {
    let mut seen = std::collections::HashSet::new();
    email
        .to
        .iter()
        .chain(&email.cc)
        .chain(&email.bcc)
        .map(|r| r.email.trim())
        .filter(|e| !e.is_empty() && seen.insert(e.to_ascii_lowercase()))
        .collect()
}

pub async fn send_email(account: &Account, email: &OutgoingEmail) -> Result<String, AppError> {
    send_email_with_message_id(account, email, None).await
}

/// Build the RFC-5322 wire bytes and bracketed Message-ID for an `OutgoingEmail`
/// via the Bcc-safe `outgoing_headers` path.
pub fn build_outgoing_wire_message(
    email: &OutgoingEmail,
    message_id: Option<&str>,
) -> Result<(String, Vec<u8>), AppError> {
    let msg_id = outgoing_message_id(message_id);
    let styled_html = if !email.html_body.is_empty() {
        Some(super::inline_styles::apply_inline_font_styles(&email.html_body))
    } else {
        None
    };
    let wire = {
        let mut message = outgoing_headers(email, &msg_id);
        if let Some(ref html) = styled_html {
            message.html_body = Some(super::body_images::html_part(html));
        }
        if let Some(plain) = &email.plain_body {
            message = message.text_body(plain);
        } else if styled_html.is_none() {
            message = message.text_body("");
        }

        // Attachments
        for att in &email.attachments {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(&att.data_base64)
                .map_err(|e| AppError::General(format!("Invalid base64 attachment: {}", e)))?;
            message = message.attachment(&att.content_type, &att.filename, decoded);
        }

        serialize_message(message)?
    };

    Ok((msg_id, wire))
}

/// Send an email via SMTP, optionally forcing a pre-generated Message-ID.
pub async fn send_email_with_message_id(
    account: &Account,
    email: &OutgoingEmail,
    message_id: Option<&str>,
) -> Result<String, AppError> {
    let (msg_id, wire) = build_outgoing_wire_message(email, message_id)?;
    deliver(account, email, &msg_id, wire).await
}

/// Send an already reviewed draft with its original MIME body intact.
pub async fn send_reviewed_draft(
    account: &Account,
    email: &OutgoingEmail,
    raw: &[u8],
) -> Result<String, AppError> {
    let msg_id = outgoing_message_id(None);
    let message = build_reviewed_draft(email, &msg_id, raw)?;
    deliver(account, email, &msg_id, message).await
}

fn build_reviewed_draft(
    email: &OutgoingEmail,
    msg_id: &str,
    raw: &[u8],
) -> Result<Vec<u8>, AppError> {
    let (mime_headers, body) = super::parser::reviewed_draft_mime(raw)
        .map_err(|reason| AppError::Parse(reason.into()))?;
    let mut message = serialize_message(
        outgoing_headers(email, msg_id).body(mail_builder::mime::MimePart::raw(mime_headers)),
    )?;
    message.extend_from_slice(body);
    Ok(message)
}

fn serialize_message(message: MessageBuilder<'_>) -> Result<Vec<u8>, AppError> {
    message
        .write_to_vec()
        .map_err(|e| AppError::General(format!("Build message failed: {e}")))
}

fn outgoing_message_id(message_id: Option<&str>) -> String {
    // The public API returns bracketed IDs, matching IMAP threading headers.
    let id = message_id
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("<{}@cxmail.app>", uuid::Uuid::new_v4()));
    if id.starts_with('<') && id.ends_with('>') {
        id
    } else {
        format!("<{id}>")
    }
}

fn outgoing_headers<'a>(email: &'a OutgoingEmail, msg_id: &'a str) -> MessageBuilder<'a> {
    let bare_message_id = strip_message_id_brackets(msg_id);
    let mut message = MessageBuilder::new();
    message = message.message_id(bare_message_id);

    // From
    if let Some(name) = &email.from_name {
        message = message.from((name.as_str(), email.from_email.as_str()));
    } else {
        message = message.from(email.from_email.as_str());
    }

    // mail-builder 0.3.2's `.to()` / `.cc()` / `.bcc()` push a fresh header
    // each call, so a per-recipient loop produces multiple `To:` lines and
    // Gmail rejects with `550 5.7.1 multiple To headers`. Build one
    // `Address::List` per field instead.
    if !email.to.is_empty() {
        message = message.to(to_address_list(&email.to));
    }
    if !email.cc.is_empty() {
        message = message.cc(to_address_list(&email.cc));
    }
    // Bcc is deliberately NOT written as a header. mail-send's
    // `IntoMessage for MessageBuilder` reads To/Cc/Bcc for the envelope but
    // then writes the builder verbatim, `Bcc:` line included, so every
    // recipient could see who was Bcc'd unless the server happened to strip
    // it. Bcc recipients travel in the SMTP envelope only (`envelope_rcpts`).
    message = message.subject(&email.subject);
    if let Some(reply_to) = &email.in_reply_to {
        // Pass the bare ID — mail-builder re-wraps in `<` `>`. See strip_message_id_brackets.
        message = message.in_reply_to(strip_message_id_brackets(reply_to));
    }

    if let Some(refs) = &email.references {
        message = message.header("References", mail_builder::headers::raw::Raw::new(refs.as_str()));
    }

    if let Some(unsub) = &email.list_unsubscribe {
        if !unsub.contains('\r') && !unsub.contains('\n') && !unsub.trim().is_empty() {
            message = message.header(
                "List-Unsubscribe",
                mail_builder::headers::raw::Raw::new(unsub.trim()),
            );
        }
    }

    message
}

async fn deliver(
    account: &Account,
    email: &OutgoingEmail,
    msg_id: &str,
    message: Vec<u8>,
) -> Result<String, AppError> {
    // smtp.gmail.com can't sign for another domain (gotcha #77).
    if account.provider == "gmail" && gmail_alias::on_another_domain(&account.email, &email.from_email) {
        let token = oauth2::get_valid_access_token(&account.email).await?;
        if gmail_alias::has_own_server(&token, &email.from_email).await? {
            log::info!("Sending email via the Gmail API as {}", email.from_email);
            return gmail_alias::send(&token, email, msg_id, message).await;
        }
    }
    let transport = get_smtp_transport(account).await?;
    let SmtpTransport {
        host,
        port,
        implicit_tls,
        auth,
    } = transport;

    log::info!("Sending email via {}:{} as {}", host, port, email.from_email);

    // `mail-send`'s builder default is a 3600-SECOND timeout, so a dead socket
    // parks a send for an hour with no signal. Everything else in CXMail that
    // touches a mail server is bounded (IMAP connect is 15s); match that order.
    let builder = SmtpClientBuilder::new(host, port)
        .implicit_tls(implicit_tls)
        .timeout(SMTP_TIMEOUT);
    let builder = match auth {
        SmtpAuth::Plain { username, password } => {
            builder.credentials(Credentials::new(username, password))
        }
        SmtpAuth::XOauth2 { username, token } => {
            builder.credentials(Credentials::new_xoauth2(username, token))
        }
    };
    // `connect()`, never `connect_plain()`: with implicit_tls(false) mail-send
    // returns Err(MissingStartTls) when the EHLO response has no STARTTLS, so
    // the TLS-enforced invariant holds on the SMTP side for free.
    builder
        .connect()
        .await
        .map_err(|e| AppError::Imap(format!("SMTP connection failed: {}", e)))?
        .send(mail_send::smtp::message::Message::new(
            email.from_email.as_str(),
            envelope_rcpts(email),
            message,
        ))
        .await
        .map_err(|_| AppError::DeliveryUnconfirmed)?;

    log::info!("Email sent successfully with Message-ID: {}", msg_id);
    Ok(msg_id.to_owned())
}

/// Open and immediately close an SMTP session at a generic server, with a
/// password that isn't saved yet.
///
/// `mail-send`'s `connect()` runs the full EHLO → STARTTLS → AUTH handshake and
/// sends nothing, so this is a complete credential check rather than a probe —
/// which is what makes it safe to run during account setup.
pub async fn verify_transport(account: &Account, password: &str) -> Result<(), AppError> {
    let SmtpTransport { host, port, implicit_tls, auth } =
        generic_transport(account, password.to_string())?;
    let SmtpAuth::Plain { username, password } = auth else {
        return Err(AppError::General("A password account signs in with its password.".into()));
    };
    let client = SmtpClientBuilder::new(host, port)
        .implicit_tls(implicit_tls)
        .timeout(SMTP_TIMEOUT)
        .credentials(Credentials::new(username, password))
        .connect()
        .await
        .map_err(|e| AppError::Imap(format!("{}", e)))?;
    let _ = client.quit().await;
    Ok(())
}

/// Everything needed to open an authenticated SMTP session.
struct SmtpTransport {
    host: String,
    port: u16,
    /// TLS before the greeting (465) vs STARTTLS upgrade (587).
    implicit_tls: bool,
    auth: SmtpAuth,
}

/// Resolve the account's SMTP transport, refreshing OAuth tokens as needed.
///
/// Takes the whole `Account` for the same reason `imap::connect_for_account`
/// does: the generic provider's host/port/security/login live on the row.
async fn get_smtp_transport(account: &Account) -> Result<SmtpTransport, AppError> {
    let email = account.email.as_str();
    match account.provider.as_str() {
        "gmail" => {
            let token = oauth2::get_valid_access_token(email).await?;
            Ok(SmtpTransport {
                host: "smtp.gmail.com".to_string(),
                port: 587,
                implicit_tls: false,
                auth: SmtpAuth::XOauth2 { username: email.to_string(), token },
            })
        }
        "outlook" => {
            let token = oauth2::get_valid_outlook_access_token(email).await?;
            Ok(SmtpTransport {
                host: "smtp.office365.com".to_string(),
                port: 587,
                implicit_tls: false,
                auth: SmtpAuth::XOauth2 { username: email.to_string(), token },
            })
        }
        "icloud" => {
            let password = keychain::get_credential(&imap::password_key("icloud", email))?
                .ok_or_else(|| AppError::AuthFailed("No iCloud password found".to_string()))?;
            Ok(SmtpTransport {
                host: "smtp.mail.me.com".to_string(),
                port: 587,
                implicit_tls: false,
                auth: SmtpAuth::Plain { username: email.to_string(), password },
            })
        }
        "imap" => {
            let password = keychain::get_credential(&imap::password_key("imap", email))?
                .ok_or_else(|| {
                    AppError::AuthFailed(format!(
                        "No stored password for {} — reconnect the account.",
                        email
                    ))
                })?;
            generic_transport(account, password)
        }
        other => Err(AppError::General(format!("Unsupported SMTP provider: {}", other))),
    }
}

fn generic_transport(account: &Account, password: String) -> Result<SmtpTransport, AppError> {
    let host = providers::validate_host(&account.smtp_host)?;
    let port = providers::port_from_i32(account.smtp_port, "SMTP")?;
    let security = providers::TlsMode::parse(&account.smtp_security)?;
    // Called for its rejections (port 25 relay, POP3 ports), not its
    // answer — a host may legitimately run implicit TLS on an odd port.
    providers::security_for_port(port)?;

    // One password serves both transports (the setup form collects
    // one), and an SMTP login defaults to the IMAP one before the
    // email — servers that want a non-email login almost always want
    // the same login on both.
    let username = account
        .smtp_username
        .as_deref()
        .or(account.imap_username.as_deref())
        .filter(|u| !u.trim().is_empty())
        .unwrap_or(&account.email)
        .to_string();
    Ok(SmtpTransport {
        host,
        port,
        implicit_tls: security.is_implicit(),
        auth: SmtpAuth::Plain { username, password },
    })
}

#[cfg(test)]
mod tests {
    use super::strip_message_id_brackets;

    fn rcpt(e: &str) -> super::EmailRecipient {
        super::EmailRecipient { name: None, email: e.into() }
    }

    fn outgoing_email() -> super::OutgoingEmail {
        super::OutgoingEmail {
            from_email: "me@example.com".into(),
            from_name: None,
            to: vec![rcpt("ann@example.org"), rcpt(" ")],
            cc: vec![rcpt("ANN@example.org"), rcpt("bob@example.org")],
            bcc: vec![rcpt("secret@example.org")],
            subject: "s".into(),
            html_body: "<p>x</p>".into(),
            plain_body: None,
            in_reply_to: None,
            references: None,
            track_opens: None,
            attachments: vec![],
            list_unsubscribe: None,
        }
    }

    #[test]
    fn envelope_carries_bcc_and_dedupes() {
        assert_eq!(
            super::envelope_rcpts(&outgoing_email()),
            ["ann@example.org", "bob@example.org", "secret@example.org"]
        );
    }

    /// The send path must never hand Bcc to the builder: mail-send writes the
    /// builder's headers verbatim, so a `.bcc(...)` there shows every Bcc
    /// recipient to everyone (gotcha #67). Drafts are different: they keep
    /// Bcc. Both send entry points build headers in `outgoing_headers` and go
    /// out through `deliver`, so those two bodies are what this scans.
    #[test]
    fn send_path_never_writes_a_bcc_header() {
        let src = include_str!("smtp.rs");
        let body = |sig: &str| -> String {
            let start = src.find(sig).unwrap_or_else(|| panic!("{sig} not found"));
            let end = start + src[start..].find("\n}\n").unwrap();
            src[start..end].lines().map(|l| l.split("//").next().unwrap_or("")).collect()
        };
        let headers = body("fn outgoing_headers");
        let deliver = body("async fn deliver");
        assert!(!headers.contains(".bcc("), "outgoing_headers writes a Bcc header");
        assert!(!deliver.contains(".bcc("), "deliver writes a Bcc header");
        assert!(deliver.contains("envelope_rcpts(email)"), "the envelope must carry every recipient");
        let asks = deliver.find("has_own_server(").expect("deliver must ask how Gmail sends the address");
        assert!(asks < deliver.find("get_smtp_transport(").unwrap(), "and ask before it sends");
        for entry in ["pub async fn send_email_with_message_id", "pub async fn send_reviewed_draft"] {
            assert!(body(entry).contains("deliver("), "{entry} must send through deliver");
        }
    }

    #[test]
    fn reviewed_draft_keeps_files_and_inline_images_without_copying_bcc() {
        let raw = concat!(
            "From: draft@example.com\r\n",
            "To: original@example.org\r\n",
            "Bcc: secret@example.org\r\n",
            "X-CXMail-Draft-Id: private\r\n",
            "Message-ID: <old@example.com>\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed;\r\n boundary=mixed\r\n\r\n",
            "--mixed\r\nContent-Type: multipart/related; boundary=related\r\n\r\n",
            "--related\r\nContent-Type: text/html\r\n\r\n<p>See attached<img src=\"cid:logo\"></p>\r\n",
            "--related\r\nContent-Type: image/png\r\nContent-ID: <logo>\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nAAECAw==\r\n--related--\r\n",
            "--mixed\r\nContent-Type: application/vnd.openxmlformats-officedocument.wordprocessingml.document\r\n",
            "Content-Disposition: attachment; filename=plan.docx\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nUEsDBA==\r\n",
            "--mixed\r\nContent-Type: image/png\r\n",
            "Content-Disposition: attachment; filename=photo.png\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\nBAUGBw==\r\n--mixed--\r\n",
        );
        let id = "<new@example.com>";
        let wire = super::build_reviewed_draft(&outgoing_email(), id, raw.as_bytes()).unwrap();
        let wire_text = std::str::from_utf8(&wire).unwrap();
        let (headers, body) = wire_text.split_once("\r\n\r\n").unwrap();
        assert!(headers.contains("Message-ID: <new@example.com>"));
        assert!(headers.contains("From: <me@example.com>"));
        for private in ["Bcc:", "secret@example.org", "X-CXMail-Draft-Id", "<old@example.com>"] {
            assert!(!headers.contains(private), "{private} leaked into the message");
        }
        assert_eq!(body, raw.split_once("\r\n\r\n").unwrap().1);
        assert_eq!(
            crate::email::parser::draft_attachment_names(&wire),
            ["plan.docx", "photo.png"],
        );
        let attachments = crate::email::parser::extract_all_attachments(&wire);
        let (_, _, bytes, _) = attachments.iter().find(|part| part.0 == "plan.docx").unwrap();
        assert_eq!(bytes, b"PK\x03\x04");
        let parser = crate::email::parser::reviewed_draft_attachment;
        assert_eq!(parser(raw.as_bytes(), 0, 4).unwrap(), b"PK\x03\x04");
        assert_eq!(parser(raw.as_bytes(), 1, 4).unwrap(), [4, 5, 6, 7]);
        assert!(parser(raw.as_bytes(), 0, 3).is_err());
        assert!(parser(raw.as_bytes(), 2, 4).is_err());
        let parsed = mail_parser::MessageParser::default().parse(&wire).unwrap();
        assert!(parsed.body_html(0).unwrap().contains("cid:logo"));
    }

    #[test]
    fn reviewed_text_attachment_keeps_original_charset() {
        let raw = b"From: me@example.com\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHello\r\n--b\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Disposition: attachment; filename=notes.txt\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\ncaf=E9\r\n--b--\r\n";
        assert_eq!(
            crate::email::parser::reviewed_draft_attachment(raw, 0, 4).unwrap(),
            b"caf\xe9",
        );
    }

    #[test]
    fn reviewed_draft_refuses_bare_cr_in_mime_header() {
        let raw = b"Content-Type: text/plain\rBcc: secret@example.org\r\n\r\nhello\r\n";
        assert!(super::build_reviewed_draft(&outgoing_email(), "<new@example.com>", raw).is_err());
    }

    #[test]
    fn strips_single_brackets() {
        // The normal case: a parser-stored Message-ID arrives bracketed.
        assert_eq!(strip_message_id_brackets("<abc@example.com>"), "abc@example.com");
    }

    #[test]
    fn strips_doubled_brackets() {
        // Defensive: an already-malformed `<<id>>` is normalized too.
        assert_eq!(strip_message_id_brackets("<<abc@example.com>>"), "abc@example.com");
    }

    #[test]
    fn leaves_bare_id_untouched() {
        assert_eq!(strip_message_id_brackets("abc@example.com"), "abc@example.com");
    }

    #[test]
    fn trims_surrounding_whitespace() {
        assert_eq!(strip_message_id_brackets("  <abc@example.com>  "), "abc@example.com");
    }
}

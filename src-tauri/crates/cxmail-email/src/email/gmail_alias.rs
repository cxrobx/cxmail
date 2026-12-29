//! Mail from a Gmail account's address on ANOTHER domain (gotcha #77).
//!
//! Gmail lets an address carry its own mail server ("Send mail as" → SMTP).
//! gmail.com and Gmail's API use that server. `smtp.gmail.com` ignores it and
//! sends the mail itself, unsigned for that domain, so it fails DMARC and a
//! domain that asks for `p=reject` loses it. So this mail goes through the API.

use super::smtp::OutgoingEmail;
use crate::error::AppError;
use reqwest::StatusCode;
use serde_json::Value;
use std::time::Duration;

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const UPLOAD: &str = "https://gmail.googleapis.com/upload/gmail/v1/users/me/messages/send?uploadType=media";

/// Only an address on another domain can need this. Gmail signs for the
/// account's own domain, so those sends skip the question.
pub(crate) fn on_another_domain(account: &str, from: &str) -> bool {
    let domain = |a: &str| a.trim().rsplit_once('@').map(|(_, d)| d.to_ascii_lowercase());
    domain(account) != domain(from)
}

fn client(timeout: Duration) -> Result<reqwest::Client, AppError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .build()
        .map_err(|e| AppError::General(format!("Could not reach Gmail: {e}")))
}

/// Whether Gmail sends this address's mail through a server of its own.
/// Not knowing is an error: the other route would look sent and get lost.
pub(crate) async fn has_own_server(token: &str, from: &str) -> Result<bool, AppError> {
    let unknown = |why: String| {
        AppError::General(format!(
            "Could not check with Gmail how mail from {from} is sent ({why}). Nothing was sent. Try again."
        ))
    };
    let url = format!("{API}/settings/sendAs/{}", urlencoding::encode(from.trim()));
    let answer = client(Duration::from_secs(20))?
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| unknown(e.without_url().to_string()))?;
    let status = answer.status();
    let body = answer.json().await.unwrap_or(Value::Null);
    own_server(status, &body).ok_or_else(|| unknown(status.to_string()))
}

fn own_server(status: StatusCode, body: &Value) -> Option<bool> {
    match status {
        StatusCode::OK if body["sendAsEmail"].is_string() => {
            Some(body["smtpMsa"]["host"].as_str().is_some_and(|h| !h.trim().is_empty()))
        }
        // Gmail doesn't know the address, or this build's Google project has no
        // Gmail API. smtp.gmail.com decides, as it did before.
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN => Some(false),
        _ => None,
    }
}

/// Send finished wire bytes. Returns the Message-ID of the copy in Sent:
/// Gmail replaces the one we wrote.
pub(crate) async fn send(
    token: &str,
    email: &OutgoingEmail,
    msg_id: &str,
    wire: Vec<u8>,
) -> Result<String, AppError> {
    let wire = with_bcc(email, wire)?;
    let http = client(Duration::from_secs(120))?;
    let answer = http
        .post(UPLOAD)
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "message/rfc822")
        .body(wire)
        .send()
        .await
        // Without a connection nothing was sent. Past that, it may have been.
        .map_err(|e| match e.is_connect() {
            true => AppError::General("Could not reach Gmail. Nothing was sent.".into()),
            false => AppError::DeliveryUnconfirmed,
        })?;
    let status = answer.status();
    let body: Value = answer.json().await.unwrap_or(Value::Null);
    accepted(status, &body)?;

    // Sent. Nothing below may turn that into an error.
    let Some(id) = body["id"].as_str() else { return Ok(msg_id.to_owned()) };
    let copy = http
        .get(format!("{API}/messages/{id}?format=metadata&metadataHeaders=Message-ID"))
        .timeout(Duration::from_secs(15))
        .bearer_auth(token)
        .send()
        .await;
    let copy: Value = match copy {
        Ok(answer) => answer.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    Ok(copy["payload"]["headers"][0]["value"]
        .as_str()
        .filter(|v| v.starts_with('<') && v.ends_with('>'))
        .unwrap_or(msg_id)
        .to_owned())
}

/// A 4xx is a refusal, so nothing was sent and it is safe to try again. Any
/// other failure may have come after Gmail took the message.
fn accepted(status: StatusCode, body: &Value) -> Result<(), AppError> {
    if status.is_success() {
        return Ok(());
    }
    if status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT {
        let why = body["error"]["message"].as_str().unwrap_or("no reason given");
        return Err(AppError::General(format!("Gmail did not send this ({status}): {why}")));
    }
    Err(AppError::DeliveryUnconfirmed)
}

/// The API has no envelope: it delivers to the header's recipients. So Bcc has
/// to be written here, and only here. Gmail removes it before delivery (checked
/// live), which the SMTP route can't count on (gotcha #67).
fn with_bcc(email: &OutgoingEmail, wire: Vec<u8>) -> Result<Vec<u8>, AppError> {
    let shown: Vec<_> = email.to.iter().chain(&email.cc).map(|r| r.email.trim().to_ascii_lowercase()).collect();
    let hidden: Vec<_> = super::smtp::envelope_rcpts(email)
        .into_iter()
        .filter(|a| !shown.contains(&a.to_ascii_lowercase()))
        .collect();
    if hidden.is_empty() {
        return Ok(wire);
    }
    if hidden.iter().any(|a| a.chars().any(|c| c.is_control() || c.is_whitespace() || "<>,;:\"()".contains(c))) {
        return Err(AppError::General("A Bcc address is not valid. Nothing was sent.".into()));
    }
    let list = hidden.iter().map(|a| format!("<{a}>")).collect::<Vec<_>>().join(",\r\n ");
    let mut out = format!("Bcc: {list}\r\n").into_bytes();
    out.extend_from_slice(&wire);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::email::smtp::{build_outgoing_wire_message, EmailRecipient};
    use serde_json::json;

    fn email(bcc: &[&str]) -> OutgoingEmail {
        let to = |e: &str| EmailRecipient { name: None, email: e.into() };
        serde_json::from_value(json!({
            "from_email": "hi@shop.example", "from_name": null, "to": [to("ann@example.org")],
            "cc": [to("bob@example.org")], "bcc": bcc.iter().map(|b| to(b)).collect::<Vec<_>>(),
            "subject": "s", "html_body": "", "plain_body": "hello", "in_reply_to": null, "references": null,
            "track_opens": null
        }))
        .unwrap()
    }

    #[test]
    fn only_another_domain_asks_gmail() {
        assert!(on_another_domain("me@example.com", "hi@shop.example"));
        assert!(!on_another_domain("me@example.com", " Sales@EXAMPLE.com"));
    }

    #[test]
    fn an_unknown_route_is_never_guessed() {
        let relay = json!({"sendAsEmail": "hi@shop.example", "smtpMsa": {"host": "smtp.relay.example", "port": 587}});
        assert_eq!(own_server(StatusCode::OK, &relay), Some(true));
        assert_eq!(own_server(StatusCode::OK, &json!({"sendAsEmail": "hi@shop.example"})), Some(false));
        assert_eq!(own_server(StatusCode::NOT_FOUND, &Value::Null), Some(false));
        for (status, body) in [(StatusCode::OK, Value::Null), (StatusCode::UNAUTHORIZED, Value::Null),
                               (StatusCode::TOO_MANY_REQUESTS, Value::Null), (StatusCode::BAD_GATEWAY, Value::Null)] {
            assert_eq!(own_server(status, &body), None, "{status}");
        }
    }

    #[test]
    fn only_a_clear_refusal_may_be_retried() {
        assert!(accepted(StatusCode::OK, &Value::Null).is_ok());
        for status in [StatusCode::BAD_REQUEST, StatusCode::FORBIDDEN, StatusCode::TOO_MANY_REQUESTS] {
            assert!(matches!(accepted(status, &Value::Null), Err(AppError::General(_))), "{status}");
        }
        for status in [StatusCode::REQUEST_TIMEOUT, StatusCode::BAD_GATEWAY, StatusCode::SERVICE_UNAVAILABLE] {
            assert!(matches!(accepted(status, &Value::Null), Err(AppError::DeliveryUnconfirmed)), "{status}");
        }
    }

    #[test]
    fn every_recipient_is_in_the_headers_once() {
        let out = email(&["eve@example.org", "ANN@example.org", "eve@example.org", "dan@example.org"]);
        let wire = with_bcc(&out, build_outgoing_wire_message(&out, None).unwrap().1).unwrap();
        let parsed = mail_parser::MessageParser::default().parse(&wire).unwrap();
        let list = |a: Option<&mail_parser::Address>| -> Vec<String> {
            a.into_iter().flat_map(|a| a.iter()).filter_map(|a| a.address().map(str::to_owned)).collect()
        };
        assert_eq!(list(parsed.to()), ["ann@example.org"]);
        assert_eq!(list(parsed.cc()), ["bob@example.org"]);
        assert_eq!(list(parsed.bcc()), ["eve@example.org", "dan@example.org"]);
        assert_eq!(parsed.body_text(0).unwrap().trim(), "hello");
        assert!(!String::from_utf8(build_outgoing_wire_message(&email(&[]), None).unwrap().1).unwrap().contains("Bcc"));
        assert!(with_bcc(&email(&["x@example.org>\r\nTo: y@example.org"]), vec![]).is_err());
    }
}

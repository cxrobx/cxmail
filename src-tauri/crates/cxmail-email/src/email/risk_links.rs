//! Where a known sender's links go, compared with where their earlier mail
//! went: the one local fact that separates a hijacked vendor mailbox from the
//! vendor. A hijacker inherits the address, the thread and passing
//! SPF/DKIM/DMARC, but the payment page, sign-in or "shared document" lives
//! on a domain that never appeared in that sender's mail before.
//!
//! The model never sees link targets (they are redacted to `[link]`), so
//! without this fact an invoice link from a familiar vendor reads as a
//! billing discussion. Measured with `cxmail-mcp --risk-eval --known`; see
//! `docs/risk-eval-known.md`.
//!
//! Only domains are compared, never paths or text, and nothing here leaves
//! the machine.
//!
//! For a known sender (`Direction::Known`) with a link to a new domain:
//! * `unfamiliar_link_ask` (HIGH) when the subject asks to pay, sign in or
//!   open a document, or the body asks it within `ASK_WINDOW` bytes of a link
//!   to the new domain. An ask elsewhere in the body does not count: an agency
//!   report that cites competitors' pages as examples and, a screen later,
//!   lists a "Shopify login" it needs is not a lure (2026-12-17). Every
//!   synthetic lure with a link and a body ask puts the two within 150 bytes;
//!   `lure_asks_sit_next_to_their_links` in `risk_eval::known` pins that;
//! * otherwise `unfamiliar_link` (MEDIUM), raised to `unfamiliar_link_model`
//!   (HIGH) when the model's phishing probability is at least
//!   `MODEL_ESCALATION`. The model's own HIGH bar (0.8) is set for all mail;
//!   given a new link domain from a known sender the lure is far likelier,
//!   so mild suspicion is enough. Measured 2026-12-16: the 4 of 400 real
//!   known messages with a new link domain scored 0.04-0.06; every lure with
//!   one scored 0.23 or more.
//!
//! Like every signal, these only raise.

use crate::email::attachment_safety::safe_label;
use crate::email::risk::{base_domain, Severity, Signal};
use regex::Regex;
use rusqlite::{params, Connection};
use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

/// How many of the sender's earlier messages are read for their link domains.
pub const HISTORY_LIMIT: i64 = 100;

/// How far, in bytes, a body's ask may sit from a link to a new domain and
/// still count as asking about that link. See the module note.
pub const ASK_WINDOW: usize = 300;

/// Model phishing probability that, with a new link domain from a known
/// sender, makes the message HIGH. See the module note for the measurement.
pub const MODEL_ESCALATION: f64 = 0.2;

static HREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bhref\s*=\s*["']?\s*(?:https?:)?//([a-z0-9.-]+\.[a-z]{2,})"#).unwrap());
static BARE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:https?://|www\.)([a-z0-9.-]+\.[a-z]{2,})").unwrap());

/// Registrable domains of every http(s) link in a message.
pub fn link_domains(html: Option<&str>, plain: Option<&str>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (re, text) in [(&*HREF, html), (&*BARE, plain), (&*BARE, html)] {
        for c in re.captures_iter(text.unwrap_or("")) {
            let d = base_domain(c[1].trim_start_matches("www."));
            if d.contains('.') {
                out.insert(d);
            }
        }
    }
    out
}

/// Link domains in up to `HISTORY_LIMIT` messages from this address dated
/// strictly before `before` (so other folder copies of the same message, such
/// as Gmail's All Mail, never vouch for it).
pub fn sender_history(conn: &Connection, from_email: &str, before: &str) -> rusqlite::Result<BTreeSet<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT b.sanitized_html, b.plain_text
           FROM messages m JOIN message_bodies b USING (account_id, folder_name, uid)
          WHERE lower(m.from_email) = lower(?1) AND m.date < ?2
          ORDER BY m.date DESC LIMIT ?3",
    )?;
    let mut out = BTreeSet::new();
    let rows = stmt.query_map(params![from_email.trim(), before, HISTORY_LIMIT], |r| {
        Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
    })?;
    for row in rows {
        let (html, plain) = row?;
        out.extend(link_domains(html.as_deref(), plain.as_deref()));
    }
    Ok(out)
}

/// Link domains that are not the sender's own, not a domain the user writes
/// to, and not in the sender's earlier mail.
pub fn unfamiliar(
    links: &BTreeSet<String>,
    from_email: &str,
    known_domains: &HashSet<String>,
    history: &BTreeSet<String>,
) -> Vec<String> {
    let own = base_domain(from_email.rsplit_once('@').map(|(_, d)| d).unwrap_or(""));
    links
        .iter()
        .filter(|d| **d != own && !known_domains.contains(*d) && !history.contains(*d))
        .cloned()
        .collect()
}

/// A request to pay, sign in or open a document: what an unfamiliar link is
/// for in a business-email-compromise lure.
pub fn asks_for_action(text: &str) -> bool {
    ASK.is_match(text)
}

static ASK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)\b(?:",
            r"(?:view|pay|settle|review|open)\s+(?:and\s+\w+\s+)?(?:the\s+|your\s+|this\s+)?(?:invoice|statement|balance|bill|document|file|contract|agreement|report|quote)",
            r"|invoice\s+is\s+(?:now\s+)?available|payment\s+(?:link|portal)|billing\s+(?:portal|system|provider)",
            r"|remit(?:tance)?\b|deposit\b|card\s+on\s+file|re-?enter\s+your",
            r"|sign\s+in|log\s*in\b|login\b|verify\s+your|re-?verif|e-?sign",
            r"|shared\s+(?:a\s+|the\s+)?(?:document|file|folder|drive)|open\s+in\s+(?:docs|drive)|expires?\s+in",
            r"|download\b|bank(?:ing)?\s+(?:details|information|info)|tax\s+id|\bssn\b|\bein\b",
            r"|(?:complete|fill\s+(?:in|out))\s+(?:the\s+|our\s+|this\s+|your\s+)?(?:\w+\s+)?form",
            r")"
        ))
        .unwrap()
    });

/// HTML as text, with each link's tag replaced by its URL's host, so an
/// anchor's words sit next to where it goes however long the tag is.
pub fn html_link_text(html: &str) -> String {
    static ANCHOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<a\b[^>]*?\bhref\s*=\s*["']?\s*(?:https?:)?//([a-z0-9.-]+\.[a-z]{2,})[^>]*>"#).unwrap()
    });
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    let linked = ANCHOR.replace_all(html, " https://$1 ");
    TAG.replace_all(&linked, " ").into_owned()
}

/// True when the text asks to pay, sign in or open a document within
/// `ASK_WINDOW` bytes of a link to one of `domains`.
pub fn asks_near_link(text: &str, domains: &[String]) -> bool {
    let links: Vec<(usize, usize)> = BARE
        .captures_iter(text)
        .filter(|c| domains.contains(&base_domain(c[1].trim_start_matches("www."))))
        .map(|c| (c.get(0).unwrap().start(), c.get(0).unwrap().end()))
        .collect();
    if links.is_empty() {
        return false;
    }
    ASK.find_iter(text).any(|ask| {
        links.iter().any(|&(start, end)| {
            let gap = if ask.end() <= start { start - ask.end() } else { ask.start().saturating_sub(end) };
            gap <= ASK_WINDOW
        })
    })
}

/// The local signal for one known sender's message, if it links somewhere
/// new: HIGH with an ask, else MEDIUM (which the model can escalate).
pub fn local_signal(unfamiliar: &[String], asks: bool) -> Option<Signal> {
    if unfamiliar.is_empty() {
        return None;
    }
    let shown: Vec<String> = unfamiliar.iter().take(3).map(|d| safe_label(d)).collect();
    let domains = shown.join(", ");
    Some(if asks {
        Signal {
            code: "unfamiliar_link_ask".into(),
            severity: Severity::High,
            detail: format!("a known sender asks you to pay, sign in or open a document at a domain absent from their earlier mail ({domains})"),
        }
    } else {
        Signal {
            code: "unfamiliar_link".into(),
            severity: Severity::Medium,
            detail: format!("a known sender links to a domain absent from their earlier mail ({domains})"),
        }
    })
}

/// Everything `local_signal` needs, from the database: link domains of this
/// message against the sender's earlier mail. Call for `Direction::Known`
/// only: a first-time sender has no history, so every link would be new.
#[allow(clippy::too_many_arguments)]
pub fn assess(
    conn: &Connection,
    from_email: &str,
    date: &str,
    subject: &str,
    plain: Option<&str>,
    html: Option<&str>,
    known_domains: &HashSet<String>,
) -> rusqlite::Result<Option<Signal>> {
    let links = link_domains(html, plain);
    if links.is_empty() {
        return Ok(None);
    }
    let history = sender_history(conn, from_email, date)?;
    let new = unfamiliar(&links, from_email, known_domains, &history);
    if new.is_empty() {
        return Ok(None);
    }
    let asks = asks_for_action(subject)
        || plain.is_some_and(|p| asks_near_link(p, &new))
        || html.is_some_and(|h| asks_near_link(&html_link_text(h), &new));
    Ok(local_signal(&new, asks))
}

/// Raise a MEDIUM `unfamiliar_link` to HIGH on mild model suspicion.
pub fn model_signal(signals: &[Signal], p_phishing: f64) -> Option<Signal> {
    (p_phishing >= MODEL_ESCALATION && signals.iter().any(|s| s.code == "unfamiliar_link")).then(|| Signal {
        code: "unfamiliar_link_model".into(),
        severity: Severity::High,
        detail: format!(
            "a known sender links to a new domain and the model sees a possible lure (p={p_phishing:.2}, threshold {MODEL_ESCALATION:.2} given the new domain)"
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_from_html_and_text() {
        let d = link_domains(
            Some(r#"<a href="https://www.Example.co.uk/x">x</a> <a href='//cdn.hubspot.net/y'>y</a> <a href="mailto:a@b.com">m</a>"#),
            Some("see https://docs.google.com.share-view.io/d/1 and www.vendor-agency.co"),
        );
        let want: BTreeSet<String> =
            ["example.co.uk", "hubspot.net", "share-view.io", "vendor-agency.co"].iter().map(|s| s.to_string()).collect();
        assert_eq!(d, want);
    }

    #[test]
    fn unfamiliar_excludes_own_known_and_history() {
        let links: BTreeSet<String> =
            ["vendor.com", "client.com", "hubspot.net", "billing-portal-secure.com"].iter().map(|s| s.to_string()).collect();
        let known: HashSet<String> = ["client.com".to_string()].into();
        let history: BTreeSet<String> = ["hubspot.net".to_string()].into();
        assert_eq!(unfamiliar(&links, "ap@mail.vendor.com", &known, &history), vec!["billing-portal-secure.com"]);
    }

    #[test]
    fn asks() {
        for t in [
            "The invoice is now available on our secure billing portal, you can view and pay it here",
            "Sign in with your Microsoft account to view and e-sign",
            "just sign in when it asks",
            "re-enter your card on file here",
            "I've shared a document with you for review",
            "This link expires in 48 hours.",
            "Download: https://files-transfer-dl.com/get/77ab.zip",
            "complete our onboarding form including tax ID and banking details",
        ] {
            assert!(asks_for_action(t), "{t}");
        }
        for t in ["Here are the notes from today's call.", "Thanks, see you Thursday", "The blog post is live"] {
            assert!(!asks_for_action(t), "{t}");
        }
    }

    #[test]
    fn an_ask_counts_only_next_to_the_new_link() {
        let new = vec!["lure.example".to_string()];
        assert!(asks_near_link("Please review and pay the invoice here: https://pay.lure.example/i/88", &new));
        assert!(asks_near_link("https://www.lure.example/d/1\n\nSign in to open it.", &new));
        let filler = "Rankings held steady this month. ".repeat(20);
        let report = format!("Examples: https://www.lure.example/contact-us/\n{filler}\nAccess we'll need: Shopify login");
        assert!(asks_for_action(&report));
        assert!(!asks_near_link(&report, &new), "an ask a screen away from the link is not about it");
        assert!(!asks_near_link("Sign in at https://known.example/x", &new), "the ask must be next to a NEW domain");
        let html = format!(r#"<p>{filler}</p><a style="color:#123" href="https://docs.lure.example/{}">View the document</a>"#, "x".repeat(800));
        assert!(asks_near_link(&html_link_text(&html), &new), "a long href never separates an anchor from its words");
        assert!(!asks_near_link(&html_link_text(&format!(r#"<a href="https://lure.example/a">example</a><p>{filler}</p><p>Shopify login</p>"#)), &new));
    }

    #[test]
    fn signals_raise_only_with_a_new_domain() {
        assert!(local_signal(&[], true).is_none());
        let ask = local_signal(&["lure.example".into()], true).unwrap();
        assert_eq!((ask.code.as_str(), ask.severity), ("unfamiliar_link_ask", Severity::High));
        let plain = local_signal(&["lure.example".into()], false).unwrap();
        assert_eq!((plain.code.as_str(), plain.severity), ("unfamiliar_link", Severity::Medium));
        let s = vec![plain];
        assert!(model_signal(&s, 0.19).is_none());
        assert_eq!(model_signal(&s, 0.23).unwrap().severity, Severity::High);
        assert!(model_signal(&[], 0.95).is_none(), "no new domain, nothing to escalate");
    }

    #[test]
    fn history_is_strictly_earlier_and_per_sender() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE messages (account_id TEXT, folder_name TEXT, uid INTEGER, from_email TEXT, date TEXT);
             CREATE TABLE message_bodies (account_id TEXT, folder_name TEXT, uid INTEGER, sanitized_html TEXT, plain_text TEXT);
             INSERT INTO messages VALUES ('a','INBOX',1,'Sean@Vendor.com','2026-05-01'),('a','INBOX',2,'sean@vendor.com','2026-06-01'),
                                         ('a','All',3,'sean@vendor.com','2026-06-01'),('a','INBOX',4,'other@x.com','2026-01-01');
             INSERT INTO message_bodies VALUES ('a','INBOX',1,NULL,'https://lookerstudio.google.com/r'),
                                               ('a','INBOX',2,NULL,'https://lure.example/pay'),
                                               ('a','All',3,NULL,'https://lure.example/pay'),
                                               ('a','INBOX',4,NULL,'https://other.example');",
        )
        .unwrap();
        let h = sender_history(&conn, "sean@vendor.com", "2026-06-01").unwrap();
        assert_eq!(h, ["google.com".to_string()].into());
    }
}

//! Only closed, locally derived facts may accompany the gated payload. None
//! authenticates a human author, grants permission or removes quoted text.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    External,
    Known,
    SelfClaim,
    SentCopy,
    DraftCopy,
    TrackedDraft,
}

#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub direction: Direction,
    pub reply: bool,
    pub quoted: bool,
    pub forwarded: bool,
    pub excerpt: bool,
    pub auth_failure: bool,
    pub link_mismatch: bool,
}

impl Context {
    pub fn detect(
        direction: Direction,
        subject: &str,
        plain: &str,
        html: &str,
        signals: &[crate::email::risk::Signal],
    ) -> Self {
        static QUOTE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"(?im)^\s*(?:>|on .{1,300} wrote:|from:.{1,200}@|[- ]+original message)|<blockquote\b|gmail_quote|divrplyfwdmsg"
        ).unwrap()
        });
        static FORWARD: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?im)^\s*(?:(?:re:\s*)*fw(?:d)?:|(?:-+\s*|begin )?forwarded message)")
                .unwrap()
        });
        Self {
            direction,
            reply: subject.trim_start().to_ascii_lowercase().starts_with("re:"),
            quoted: QUOTE.is_match(plain) || QUOTE.is_match(html),
            forwarded: FORWARD.is_match(subject)
                || FORWARD.is_match(plain)
                || FORWARD.is_match(html),
            excerpt: plain.chars().count() > crate::email::triage_gate::MAX_BODY_CHARS,
            auth_failure: signals
                .iter()
                .any(|s| matches!(s.code.as_str(), "spf_fail" | "dkim_fail" | "dmarc_fail")),
            link_mismatch: signals.iter().any(|s| s.code == "link_mismatch"),
        }
    }

    pub fn describe(&self) -> String {
        let role = match self.direction {
            Direction::External => "external or unknown sender",
            Direction::Known => "previous correspondent, identity unverified",
            Direction::SelfClaim => "claims an account identity outside a corroborated sent/draft context; possible spoof",
            Direction::SentCopy => "likely outbound copy (account's Sent role, matching identity and recipients); authorship unverified",
            Direction::DraftCopy => "possible outgoing draft (account's Drafts role and matching identity); authorship unverified",
            Direction::TrackedDraft => "outgoing draft tracked by CXMail in this account; authorship unverified",
        };
        let mut facts = vec![role];
        for (present, fact) in [
            (self.reply, "reply"),
            (self.quoted, "quoted content"),
            (self.forwarded, "forwarded content"),
            (
                self.excerpt,
                "head and tail only; may span different authors",
            ),
            (self.auth_failure, "authentication failure reported"),
            (self.link_mismatch, "displayed and target domains differ"),
        ] {
            if present {
                facts.push(fact);
            }
        }
        facts.join("; ")
    }
}

use super::{intelligence, needs_you};
mod outbound;
use crate::error::AppError;
use chrono::{Datelike, Duration, NaiveDate};
pub use outbound::track_promise;
use regex::Regex;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize)]
pub struct ActionItem {
    #[serde(flatten)]
    pub message: needs_you::NeedsYouItem,
    pub lane: String,
    pub request: String,
    /// Date-only: email prose rarely establishes a trustworthy time zone.
    pub deadline: Option<String>,
    pub suggestion: Option<intelligence::ReplySuggestion>,
    pub thread_key: Option<String>,
    pub thread_count: u32,
    pub deadline_source: Option<String>,
    pub reminder_id: Option<i64>,
    pub remind_at: Option<String>,
    /// Monotonic messages.id distinguishes a mailbox reset reusing a UID.
    pub source_id: i64,
}

/// Only the writer's words can trigger a promise, request or deadline.
fn authored(text: &str) -> String {
    let mut authored = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if (lower.starts_with("on ") && lower.contains("wrote:"))
            || lower.starts_with("-----original message-----")
            || lower.starts_with("---------- forwarded message")
            || lower.starts_with("begin forwarded message:")
            || lower.starts_with("from: ")
            || trimmed == "--"
        {
            break;
        }
        if !trimmed.starts_with('>') {
            authored.push_str(line);
            authored.push('\n');
        }
    }
    authored
}

fn sentences(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive(['?', '!', '.', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn asks_for_response(text: &str) -> bool {
    static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:please|could you|can you|will you|would you|let me know|looking forward to (?:your|hearing)|any (?:thoughts|updates)|your (?:input|feedback|thoughts|approval)|need (?:you|your))\b").unwrap()
    });
    text.ends_with('?') || REQUEST.is_match(text)
}

pub fn deadline(text: &str, received: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:due(?:\s+by|\s+on)?|deadline(?:\s+is)?|respond\s+by|reply\s+by|by|before)\s*[:\-]?\s*(?:(?:1[0-2]|0?[1-9])(?::[0-5]\d)?\s*[ap]m\s+(?:on\s+)?)?(\d{4}-\d{2}-\d{2}|today|tomorrow|monday|tuesday|wednesday|thursday|friday|saturday|sunday|(?:january|february|march|april|may|june|july|august|september|october|november|december)\s+\d{1,2}(?:,?\s+\d{4})?)\b").unwrap()
    });
    let base = NaiveDate::parse_from_str(received.get(..10)?, "%Y-%m-%d").ok()?;
    let authored = authored(text);
    let caps = RE.captures(&authored)?;
    let raw = caps[1].to_ascii_lowercase();
    let day = if raw == "today" {
        base
    } else if raw == "tomorrow" {
        base.checked_add_signed(Duration::days(1))?
    } else if let Ok(day) = NaiveDate::parse_from_str(&raw, "%Y-%m-%d") {
        day
    } else if let Some(weekday) = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ]
    .iter()
    .position(|d| *d == raw)
    {
        let delta = (weekday as i64 - base.weekday().num_days_from_monday() as i64 + 7) % 7;
        base.checked_add_signed(Duration::days(delta))?
    } else {
        let normalized = raw.replace(',', "");
        if normalized.split_whitespace().count() == 3 {
            NaiveDate::parse_from_str(&normalized, "%B %d %Y").ok()?
        } else {
            let mut day =
                NaiveDate::parse_from_str(&format!("{normalized} {}", base.year()), "%B %d %Y")
                    .ok()?;
            if day < base - Duration::days(30) {
                day = day.with_year(base.year() + 1)?;
            }
            day
        }
    };
    Some(day.to_string())
}

fn enrich(
    c: &Connection,
    item: needs_you::NeedsYouItem,
    lane: &str,
) -> Result<ActionItem, AppError> {
    // A lookup by source coordinates and the account/thread index. Avoid
    // loading raw HTML or attachments when only a short excerpt is needed.
    let (id, thread_key, thread_count, plain): (i64, Option<String>, u32, Option<String>) = c.query_row(
        "SELECT m.id, m.thread_root_id,
                (SELECT count(*) FROM messages x
                  WHERE x.account_id=m.account_id AND x.thread_root_id=m.thread_root_id AND x.id<>m.id),
                substr(b.plain_text,1,8192)
         FROM messages m LEFT JOIN message_bodies b
           ON b.account_id=m.account_id AND b.folder_name=m.folder_name AND b.uid=m.uid
         WHERE m.account_id=?1 AND m.folder_name=?2 AND m.uid=?3",
        params![item.account_id, item.folder_name, item.uid],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    )?;
    let body = authored(
        plain
            .as_deref()
            .unwrap_or_else(|| item.snippet.as_deref().unwrap_or("")),
    );
    let ask = sentences(&body).find(|s| asks_for_response(s));
    let request = ask
        .or(item.evidence.as_deref())
        .or_else(|| sentences(&body).next())
        .unwrap_or(&item.reason)
        .chars()
        .take(280)
        .collect::<String>();
    let (deadline, deadline_source) = ask
        .into_iter()
        .chain(sentences(&body))
        .chain(item.subject.as_deref())
        .find_map(|s| {
            deadline(s, &item.date).map(|date| (Some(date), Some(s.chars().take(280).collect())))
        })
        .unwrap_or_default();
    Ok(ActionItem {
        suggestion: if lane == "needs_response" {
            intelligence::suggestion(c, id)?
        } else {
            None
        },
        message: item,
        lane: lane.into(),
        request,
        deadline,
        deadline_source,
        thread_key,
        thread_count,
        reminder_id: None,
        remind_at: None,
        source_id: id,
    })
}

/// Keep the two-lane wire contract for existing phone clients.
pub fn list(c: &Connection, limit: u32, use_triage: bool) -> Result<Vec<ActionItem>, AppError> {
    build(c, limit, use_triage, false)
}

pub fn desktop_list(
    c: &Connection,
    limit: u32,
    use_triage: bool,
) -> Result<Vec<ActionItem>, AppError> {
    build(c, limit, use_triage, true)
}

fn build(
    c: &Connection,
    limit: u32,
    use_triage: bool,
    promises: bool,
) -> Result<Vec<ActionItem>, AppError> {
    let corr = needs_you::load_correspondence(c)?;
    let mut items = needs_you::list_with_correspondence(c, limit, use_triage, &corr)?
        .into_iter()
        .map(|m| enrich(c, m, "needs_response"))
        .collect::<Result<Vec<_>, _>>()?;
    // Preserve the classifier's newest-first order for equal or absent dates.
    items.sort_by(|a, b| match (&a.deadline, &b.deadline) {
        (Some(x), Some(y)) => x.cmp(y),
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        _ => std::cmp::Ordering::Equal,
    });
    items.extend(outbound::list(c, &corr, limit as usize, promises)?);
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadlines_require_an_explicit_ask_and_parse_relative_to_the_email() {
        assert_eq!(
            deadline("Please reply by tomorrow.", "2026-12-31T12:00:00Z").as_deref(),
            Some("2027-01-01")
        );
        assert_eq!(
            deadline("Please send it by Friday", "2026-09-30T12:00:00Z").as_deref(),
            Some("2026-10-02")
        );
        assert_eq!(
            deadline("Deadline: October 4, 2026", "2026-09-30T12:00:00Z").as_deref(),
            Some("2026-10-04")
        );
        assert_eq!(
            deadline("Can you confirm by 3 PM today?", "2026-09-30").as_deref(),
            Some("2026-09-30")
        );
        assert!(deadline("We met on 2026-09-12", "2026-09-30").is_none());
        assert!(deadline("due 2026-02-31", "2026-09-30").is_none());
        assert!(deadline(
            "Thanks!\nOn Tuesday, Sam wrote:\nPlease reply by tomorrow.",
            "2026-09-30"
        )
        .is_none());
        assert!(deadline("> Please reply by Friday.", "2026-09-30").is_none());
    }
}

//! Waiting opens the actual sent message. Inbox badges retain their own
//! projection in nudges.rs. Personal promises survive replies independently.
use super::{asks_for_response, authored, deadline, enrich, needs_you, sentences, ActionItem};
use crate::error::AppError;
use chrono::{DateTime, Utc};
use cxmail_core::mail::message_id::normalize_message_id;
use regex::Regex;
use rusqlite::{params, Connection};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

/// This namespace cannot collide with an RFC Message-ID. A reply to the real
/// message can close its waiting reminder but can never fulfil a promise.
fn promise_key(id: &str) -> String {
    format!("cxmail:promise:{id}")
}

fn promise(text: &str) -> Option<String> {
    static COMMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)^(?:(?:yes|sure|absolutely|thanks|also|great|of course)[,!]?\s+)?i(?:['’]ll| will)\s+(?:send|share|confirm|review|deliver|submit|prepare|draft|check|call|book|schedule|finish|pay|update|forward|follow up|circle back|get back|take care|bring|provide|upload|return|complete|sign|post|reply|write|fix)\b"
    ).unwrap()
    });
    static CONDITIONAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:if|assuming|unless|provided|depending|might|maybe|perhaps|possibly|out of (?:the )?office|on vacation|automatic reply|auto-?reply)\b"
    ).unwrap()
    });
    let authored = authored(text);
    let lower = authored.to_lowercase();
    if lower.contains("out of office")
        || lower.contains("out of the office")
        || lower.contains("automatic reply")
    {
        return None;
    }
    let found = sentences(&authored)
        .find(|s| {
            s.len() < 360 && !s.ends_with('?') && COMMIT.is_match(s) && !CONDITIONAL.is_match(s)
        })
        .map(str::to_owned);
    found
}

fn promise_due(text: &str, received: &str) -> Option<String> {
    static WHEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(today|tomorrow|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b",
        )
        .unwrap()
    });
    deadline(text, received).or_else(|| {
        if text.to_lowercase().contains("next ") {
            return None;
        }
        let day = WHEN.find(text)?;
        deadline(&format!("by {}", day.as_str()), received)
    })
}

fn automated(subject: Option<&str>, recipient: &str) -> bool {
    static AUTO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:out of (?:the )?office|automatic reply|auto[ -]?reply|vacation responder|undeliverable|delivery status notification)\b"
    ).unwrap()
    });
    let local = recipient.split('@').next().unwrap_or("");
    AUTO.is_match(subject.unwrap_or(""))
        || [
            "noreply",
            "no-reply",
            "no_reply",
            "donotreply",
            "do-not-reply",
            "mailer-daemon",
            "postmaster",
        ]
        .contains(&local)
}

// Both anti-joins deliberately match indexed thread and In-Reply-To fields
// separately. A reply can move straight to an archive or a label. Drafts,
// trash and junk are never evidence that a person answered.
const CURRENT: &str = "NOT EXISTS (
     SELECT 1 FROM messages x JOIN folders xf ON xf.account_id=x.account_id AND xf.name=x.folder_name
     WHERE m.thread_root_id IS NOT NULL AND x.account_id=m.account_id
       AND x.thread_root_id=m.thread_root_id AND xf.folder_type NOT IN ('drafts','trash','junk','spam')
       AND (julianday(x.date)>julianday(m.date) OR (julianday(x.date)=julianday(m.date) AND x.id>m.id))
       AND (x.message_id IS NULL OR m.message_id IS NULL OR trim(x.message_id,'<>')<>trim(m.message_id,'<>'))
    ) AND NOT EXISTS (
     SELECT 1 FROM messages x JOIN folders xf ON xf.account_id=x.account_id AND xf.name=x.folder_name
     WHERE m.message_id IS NOT NULL AND x.in_reply_to IN (trim(m.message_id,'<>'),'<'||trim(m.message_id,'<>')||'>')
       AND +x.account_id=m.account_id AND xf.folder_type NOT IN ('drafts','trash','junk','spam')
       AND julianday(x.date)>=julianday(m.date)
    )";

struct Sent {
    source_id: i64,
    account: String,
    folder: String,
    uid: u32,
    message_id: String,
    sender: String,
    to: Vec<String>,
    subject: Option<String>,
    snippet: Option<String>,
    date: String,
    files: bool,
    current: bool,
    dismissed: bool,
    recent: bool,
    body: Option<String>,
}

impl Sent {
    fn item(&self, recipient: &str, is_promise: bool) -> needs_you::NeedsYouItem {
        needs_you::NeedsYouItem {
            account_id: self.account.clone(),
            folder_name: self.folder.clone(),
            uid: self.uid,
            subject: self.subject.clone(),
            from_name: None,
            from_email: Some(recipient.into()),
            date: self.date.clone(),
            snippet: self.snippet.clone(),
            is_read: true,
            has_attachments: self.files,
            action_type: "follow_up".into(),
            reason: if is_promise {
                "You offered to follow up"
            } else {
                "Waiting for their response"
            }
            .into(),
            evidence: None,
            duplicate_count: 1,
            members: vec![needs_you::MessageRef {
                source_id: self.source_id,
                account_id: self.account.clone(),
                folder_name: self.folder.clone(),
                uid: self.uid,
            }],
            score: 0.0,
            urgency: None,
        }
    }
}

fn sent_rows(c: &Connection, promises: bool, source: Option<i64>) -> Result<Vec<Sent>, AppError> {
    let sql = format!("SELECT m.account_id,m.folder_name,m.uid,m.message_id,m.from_email,m.to_list,m.cc_list,
        m.subject,m.snippet,m.date,m.has_attachments,({CURRENT}),
        EXISTS(SELECT 1 FROM needs_you_dismissals d WHERE d.account_id=m.account_id AND d.folder_name=m.folder_name AND d.uid=m.uid),
        datetime(m.date)>=datetime('now','-30 days'),
        CASE WHEN ?1 THEN substr(b.plain_text,1,4096) END, m.id
        FROM messages m JOIN folders f ON f.account_id=m.account_id AND f.name=m.folder_name
        LEFT JOIN message_bodies b ON b.account_id=m.account_id AND b.folder_name=m.folder_name AND b.uid=m.uid
        WHERE f.folder_type='sent' AND m.from_email IS NOT NULL AND m.message_id IS NOT NULL
         AND m.is_muted=0 AND m.list_unsubscribe IS NULL AND {}
         AND (lower(m.from_email)=(SELECT lower(email) FROM accounts WHERE id=m.account_id)
           OR EXISTS(SELECT 1 FROM identities i WHERE i.account_id=m.account_id AND lower(i.email)=lower(m.from_email)))
         AND datetime(m.date)<=datetime('now') AND {}
         AND NOT EXISTS(SELECT 1 FROM messages x WHERE x.account_id=m.account_id
                        AND x.thread_root_id=m.thread_root_id AND x.is_muted=1)
         AND NOT EXISTS(SELECT 1 FROM message_headers h WHERE h.account_id=m.account_id AND h.folder_name=m.folder_name
                        AND h.uid=m.uid AND lower(h.raw_headers) LIKE '%auto-submitted: auto-%')
         ORDER BY julianday(m.date) DESC,m.id DESC",
        crate::db::accounts::visible_in_aggregates_sql("m.account_id"),
        if source.is_some() {"m.id=?2"} else {
            "(datetime(m.date)>=datetime('now','-30 days') OR
               EXISTS(SELECT 1 FROM followup_reminders r WHERE r.account_id=m.account_id AND r.status IN ('pending','fired')
                      AND r.sent_message_id IN (trim(m.message_id,'<>'),'<'||trim(m.message_id,'<>')||'>',
                                                'cxmail:promise:<'||trim(m.message_id,'<>')||'>')))"
        });
    let mut stmt = c.prepare(&sql)?;
    let read = |row: &rusqlite::Row<'_>| {
        let mut to = needs_you::extract_addresses(row.get::<_, Option<String>>(5)?.as_deref());
        to.extend(needs_you::extract_addresses(
            row.get::<_, Option<String>>(6)?.as_deref(),
        ));
        let id: String = row.get(3)?;
        Ok(Sent {
            source_id: row.get(15)?,
            account: row.get(0)?,
            folder: row.get(1)?,
            uid: row.get(2)?,
            message_id: normalize_message_id(&id).unwrap_or(id),
            sender: row.get(4)?,
            to,
            subject: row.get(7)?,
            snippet: row.get(8)?,
            date: row.get(9)?,
            files: row.get(10)?,
            current: row.get(11)?,
            dismissed: row.get(12)?,
            recent: row.get(13)?,
            body: row.get(14)?,
        })
    };
    let rows = if let Some(id) = source {
        stmt.query_map(params![promises, id], read)?
    } else {
        stmt.query_map([promises], read)?
    };
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(super) fn list(
    c: &Connection,
    corr: &needs_you::Correspondence,
    limit: usize,
    promises: bool,
) -> Result<Vec<ActionItem>, AppError> {
    let unsubscribed = super::super::nudges::load_unsubscribed(c)?;
    let dismissals = super::super::nudges::load_dismissals(c)?;
    let mut reminders = HashMap::new();
    let mut stmt =
        c.prepare("SELECT account_id,sent_message_id,id,status,remind_at FROM followup_reminders")?;
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })? {
        let (account, id, reminder, status, when) = row?;
        let key = if id.starts_with("cxmail:promise:") {
            id
        } else {
            normalize_message_id(&id).unwrap_or(id)
        };
        reminders.insert((account, key), (reminder, status, when));
    }
    let mut waiting = Vec::new();
    let mut commitments = Vec::new();
    let mut seen = HashSet::new();
    for sent in sent_rows(c, promises, None)? {
        let key = (sent.account.clone(), sent.message_id.clone());
        if !seen.insert(key.clone()) {
            continue;
        }
        let tracked = reminders
            .get(&key)
            .is_some_and(|r| matches!(r.1.as_str(), "pending" | "fired"));
        let eligible = |addr: &&String| {
            !corr.own_addresses.contains(*addr)
                && !addr.eq_ignore_ascii_case(&sent.sender)
                && !unsubscribed.contains(&(sent.account.clone(), (*addr).clone()))
                && !automated(sent.subject.as_deref(), addr)
        };
        if sent.current && (tracked || sent.recent) && !sent.dismissed {
            if let Some(person) = sent
                .to
                .iter()
                .filter(eligible)
                .find(|a| tracked || corr.repliers.contains(*a))
            {
                let mut item = enrich(c, sent.item(person, false), "waiting")?;
                let root = item
                    .thread_key
                    .clone()
                    .unwrap_or_else(|| sent.message_id.clone());
                // “Thanks!” and an ordinary closing are poor reasons to add
                // more work to a person's day. An explicit reminder always wins.
                if (tracked || asks_for_response(&item.request))
                    && !dismissals.contains(&(sent.account.clone(), root, "follow_up".into()))
                {
                    if let Some((id, _, when)) = reminders.get(&key).filter(|_| tracked) {
                        item.reminder_id = Some(*id);
                        item.remind_at = Some(when.clone());
                    }
                    waiting.push(item);
                }
            }
        }
        if !promises {
            continue;
        }
        let Some(person) = sent.to.iter().find(eligible) else {
            continue;
        };
        let Some(quote) = sent.body.as_deref().and_then(promise) else {
            continue;
        };
        let state = reminders.get(&(sent.account.clone(), promise_key(&sent.message_id)));
        if state.is_some_and(|r| !matches!(r.1.as_str(), "pending" | "fired")) {
            continue;
        }
        let mut item = enrich(c, sent.item(person, true), "promise")?;
        item.deadline = promise_due(&quote, &sent.date);
        item.deadline_source = item.deadline.as_ref().map(|_| quote.clone());
        item.request = quote;
        if let Some((id, _, when)) = state {
            item.reminder_id = Some(*id);
            item.remind_at = Some(when.clone());
        }
        commitments.push(item);
    }
    // Waiting is an aging list. A fresh request should not displace a stale one.
    waiting.reverse();
    waiting.truncate(limit);
    commitments.sort_by_key(|i| i.reminder_id.is_none());
    commitments.truncate(limit);
    waiting.extend(commitments);
    Ok(waiting)
}

/// A caller may identify a row and pick a time, never supply its account,
/// recipient or quoted content. Reread it under the same write transaction.
pub fn track_promise(
    c: &mut Connection,
    source_id: i64,
    expected: &str,
    when: &str,
) -> Result<i64, AppError> {
    if !DateTime::parse_from_rfc3339(when).is_ok_and(|t| t > Utc::now()) {
        return Err(AppError::General("Choose a future reminder time.".into()));
    }
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let sent = sent_rows(&tx, true, Some(source_id))?
        .pop()
        .ok_or_else(|| AppError::NotFound("Refresh Needs You.".into()))?;
    let quote = sent
        .body
        .as_deref()
        .and_then(promise)
        .filter(|v| v == expected)
        .ok_or_else(|| AppError::General("The promise has changed. Refresh Needs You.".into()))?;
    let key = promise_key(&sent.message_id);
    let excluded = {
        let mut stmt = tx.prepare(
            "SELECT lower(email) FROM accounts UNION SELECT lower(email) FROM identities
             UNION SELECT lower(sender_email) FROM unsubscribed_senders WHERE account_id=?1",
        )?;
        let rows = stmt.query_map([&sent.account], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<HashSet<_>, _>>()?
    };
    let recipient = sent
        .to
        .iter()
        .find(|a| {
            !a.eq_ignore_ascii_case(&sent.sender)
                && !automated(sent.subject.as_deref(), a)
                && !excluded.contains(*a)
        })
        .ok_or_else(|| AppError::General("No recipient for this promise.".into()))?;
    tx.execute("INSERT INTO followup_reminders(account_id,sent_message_id,sender_email,to_email,subject,remind_at)
        VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(account_id,sent_message_id) DO NOTHING",
        params![sent.account,key,sent.sender,recipient,quote,when])?;
    let id = tx.query_row("SELECT id FROM followup_reminders WHERE account_id=?1 AND sent_message_id=?2 AND status IN ('pending','fired')",
        params![sent.account,key],|r|r.get(0))?;
    tx.commit()?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        action_queue::{desktop_list, list},
        followup, schema,
    };

    fn data() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        schema::initialize(&c).unwrap();
        c.execute_batch(
            r#"INSERT INTO accounts(id,email,provider,imap_host,smtp_host) VALUES
               ('a','me@example.org','imap','test','test'),('b','other@example.org','imap','test','test');
             INSERT INTO folders(account_id,name,folder_type) VALUES
               ('a','Sent','sent'),('a','Inbox','inbox'),('a','Archive','archive'),('b','Inbox','inbox');
             INSERT INTO messages(account_id,folder_name,uid,from_email,to_list,subject,date,message_id,thread_root_id,snippet)
             VALUES('a','Sent',1,'me@example.org','[{"email":"sam@example.org"}]','Artwork',datetime('now','-3 days'),'art@local','<art@local>','The attached proof is ready.');
             INSERT INTO message_bodies(account_id,folder_name,uid,plain_text) VALUES
               ('a','Sent',1,'The attached proof is ready. Can you approve by tomorrow? I’ll send the deck Friday.');
             INSERT INTO followup_reminders(account_id,sent_message_id,sender_email,to_email,subject,remind_at)
             VALUES('a','<art@local>','me@example.org','sam@example.org','Artwork',datetime('now','+1 day'));"#
        ).unwrap();
        c
    }

    #[test]
    fn sent_only_opens_latest_message_and_keeps_its_own_deadline() {
        let c = data();
        let q = list(&c, 50, false).unwrap();
        assert_eq!(q.len(), 1);
        let row = &q[0];
        assert_eq!(row.lane, "waiting");
        assert_eq!(row.message.folder_name, "Sent");
        assert_eq!(row.message.uid, 1);
        assert_eq!(row.request, "Can you approve by tomorrow?");
        assert_eq!(row.deadline_source.as_deref(), Some(row.request.as_str()));
        assert!(row.deadline.is_some());
        assert!(row.reminder_id.is_some());
        c.execute("DELETE FROM followup_reminders", []).unwrap();
        assert!(
            list(&c, 50, false).unwrap().is_empty(),
            "a cold send cannot auto-enrol"
        );
        c.execute_batch("INSERT INTO messages(account_id,folder_name,uid,from_email,date,message_id,in_reply_to)
          VALUES('a','Inbox',18,'sam@example.org',datetime('now','-65 days'),'<prior@x>','<art@local>');").unwrap();
        assert!(
            list(&c, 50, false)
                .unwrap()
                .iter()
                .any(|i| i.lane == "waiting"),
            "proven relationship"
        );
    }

    #[test]
    fn a_closing_and_quoted_request_do_not_create_work() {
        let c = data();
        c.execute_batch("DELETE FROM followup_reminders;
            INSERT INTO messages(account_id,folder_name,uid,from_email,date,message_id,in_reply_to)
            VALUES('a','Inbox',18,'sam@example.org',datetime('now','-65 days'),'<prior@x>','<art@local>');
            UPDATE message_bodies SET plain_text='Thanks!\nOn Tuesday, Sam wrote:\nCan you approve?'").unwrap();
        assert!(desktop_list(&c, 50, false).unwrap().is_empty());
    }

    #[test]
    fn conditional_tracking_is_per_message_and_a_reply_does_not_complete_a_promise() {
        let mut c = data();
        c.execute_batch("INSERT INTO messages(account_id,folder_name,uid,from_email,to_list,subject,date,message_id,thread_root_id)
            SELECT account_id,folder_name,2,from_email,to_list,subject,date,'<art@local>',thread_root_id FROM messages WHERE uid=1;
            INSERT INTO message_bodies(account_id,folder_name,uid,plain_text)
            SELECT account_id,folder_name,2,plain_text FROM message_bodies WHERE uid=1;").unwrap();
        let q = desktop_list(&c, 50, false).unwrap();
        assert_eq!(q.len(), 2);
        let p = q.iter().find(|v| v.lane == "promise").unwrap();
        assert_eq!(p.request, "I’ll send the deck Friday.");
        assert!(p.deadline.is_some());
        let when = "2999-01-01T12:00:00Z";
        assert!(track_promise(&mut c, p.source_id, "stale", when).is_err());
        let id = track_promise(&mut c, p.source_id, &p.request, when).unwrap();
        assert_eq!(
            id,
            track_promise(&mut c, p.source_id, &p.request, when).unwrap()
        );
        c.execute_batch(
            "INSERT INTO messages(account_id,folder_name,uid,from_email,date,in_reply_to)
             VALUES('b','Inbox',27,'sam@example.org',datetime('now'),'art@local');",
        )
        .unwrap();
        assert_eq!(followup::auto_cancel_replied(&c).unwrap(), 0);
        c.execute_batch(
            "INSERT INTO messages(account_id,folder_name,uid,from_email,date,in_reply_to)
             VALUES('a','Archive',27,'sam@example.org',datetime('now'),'art@local');",
        )
        .unwrap();
        assert_eq!(followup::auto_cancel_replied(&c).unwrap(), 1);
        let q = desktop_list(&c, 50, false).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].lane, "promise");
        assert_eq!(q[0].reminder_id, Some(id));
        c.execute(
            "UPDATE followup_reminders SET remind_at=datetime('now','-1 day')",
            [],
        )
        .unwrap();
        assert!(followup::fire_if_pending(&c, id).unwrap());
        assert!(!followup::fire_if_pending(&c, id).unwrap());
    }

    #[test]
    fn dismissal_only_hides_waiting_and_undo_is_scoped() {
        let mut c = data();
        let q = desktop_list(&c, 50, false).unwrap();
        let members = &q[0].message.members;
        let token = needs_you::dismiss_with_undo(&mut c, members).unwrap();
        let later = needs_you::dismiss_with_undo(&mut c, members).unwrap();
        needs_you::restore_group(&c, &later).unwrap();
        let q = desktop_list(&c, 50, false).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].lane, "promise");
        needs_you::restore_group(&c, &token).unwrap();
        assert_eq!(desktop_list(&c, 50, false).unwrap().len(), 2);
        c.execute("UPDATE messages SET is_muted=1", []).unwrap();
        assert!(desktop_list(&c, 50, false).unwrap().is_empty());
        c.execute_batch(
            "UPDATE messages SET is_muted=0; UPDATE accounts SET hidden_from_aggregates=1",
        )
        .unwrap();
        assert!(desktop_list(&c, 50, false).unwrap().is_empty());
    }

    #[test]
    fn a_stale_done_cannot_hide_reused_uids() {
        let mut c = data();
        let stale = desktop_list(&c, 50, false)
            .unwrap()
            .remove(0)
            .message
            .members;
        c.execute_batch(
            "DELETE FROM messages WHERE uid=1;
            INSERT INTO messages(account_id,folder_name,uid,from_email,to_list,date,message_id)
            VALUES('a','Sent',1,'me@example.org','[]',datetime('now'),'<fresh@local>');",
        )
        .unwrap();
        needs_you::dismiss_with_undo(&mut c, &stale).unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM needs_you_dismissals", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn promises_require_explicit_authored_words() {
        for text in [
            "> I'll send it tomorrow.",
            "Thanks!\nOn Tuesday, Sam wrote:\nI'll send the deck Friday.",
            "I will send the file if approved.",
            "Maybe I’ll send the file.",
            "I'll send the file?",
            "I'm out of the office. I’ll reply tomorrow.",
            "Thanks\n-- \nI'll send a better email.",
        ] {
            assert!(promise(text).is_none(), "{text}");
        }
    }
}

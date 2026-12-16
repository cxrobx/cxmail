//! Read-only evidence for the human handling a campaign reply. Never reconstruct
//! a historical send from today's template, signature, or experiment plan.
use super::*;
use cxmail_core::campaigns::{is_unsubscribe_reply, normalize_message_id};

#[derive(Debug, Serialize)]
pub struct ReplyContext {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    pub message_id: Option<String>,
    pub from_email: String,
    pub subject: String,
    pub date: String,
    pub text: String,
    pub status: String,
    pub can_reply: bool,
    pub direct: bool,
    pub step: Option<SentStep>,
}

#[derive(Debug, Serialize)]
pub struct SentStep {
    pub position: i32,
    pub subject: String,
    pub text: Option<String>,
    pub sent_at: String,
}

/// Only use an exact In-Reply-To match for attribution. Address-based stop
/// rules can stop several campaigns, so label a fallback as the latest send.
pub fn get(conn: &Connection, id: &str, rid: i64) -> Result<ReplyContext, AppError> {
    let (mut reply, recipient, in_reply_to, root_matches) = conn
        .query_row(
            "SELECT m.account_id,m.folder_name,m.uid,m.message_id,coalesce(m.from_email,''),
                coalesce(m.subject,''),m.date,coalesce(nullif(b.plain_text,''),m.snippet,''),
                r.status,r.email,coalesce(m.in_reply_to,''),
                (r.reply_thread_root_id IS NULL OR m.thread_root_id IS r.reply_thread_root_id)
           FROM campaign_recipients r
           JOIN campaigns c ON c.id=r.campaign_id AND c.account_id=r.reply_account_id
           JOIN messages m ON m.account_id=r.reply_account_id
             AND m.folder_name=r.reply_folder_name AND m.uid=r.reply_message_uid
           LEFT JOIN message_bodies b ON b.account_id=m.account_id
             AND b.folder_name=m.folder_name AND b.uid=m.uid
          WHERE r.campaign_id=?1 AND r.id=?2 AND r.status IN ('replied','unsubscribed')",
            params![id, rid],
            |r| {
                Ok((
                    ReplyContext {
                        account: r.get(0)?,
                        folder: r.get(1)?,
                        uid: r.get(2)?,
                        message_id: r.get(3)?,
                        from_email: r.get(4)?,
                        subject: r.get(5)?,
                        date: r.get(6)?,
                        text: r.get(7)?,
                        status: r.get(8)?,
                        can_reply: false,
                        direct: false,
                        step: None,
                    },
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, bool>(11)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| {
            AppError::NotFound(
                "Reply unavailable. Refresh the campaign or sync this mailbox.".into(),
            )
        })?;

    let parent = normalize_message_id(&in_reply_to);
    let mut stmt = conn.prepare(
        "SELECT step_order,coalesce(rendered_subject,''),rendered_body_plain,sent_at,message_id
         FROM campaign_sends WHERE campaign_id=?1 AND recipient_id=?2 AND account_id=?3
         AND status='sent' AND sent_at IS NOT NULL ORDER BY step_order DESC",
    )?;
    let sends = stmt.query_map(params![id, rid, reply.account], |r| {
        Ok((
            SentStep {
                position: r.get(0)?,
                subject: r.get(1)?,
                text: r.get(2)?,
                sent_at: r.get(3)?,
            },
            r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        ))
    })?;
    let mut chosen = None;
    for sent in sends {
        let (step, mid) = sent?;
        if !parent.is_empty() && parent == normalize_message_id(&mid) {
            reply.direct = true;
            chosen = Some((step, mid));
            break;
        }
        if chosen.is_none()
            && parse_utc(&step.sent_at)
                .zip(parse_utc(&reply.date))
                .is_some_and(|(s, r)| s <= r)
        {
            chosen = Some((step, mid));
        }
    }
    let sender_matches = normalize_email(&recipient) == normalize_email(&reply.from_email);
    if !root_matches || (!sender_matches && !reply.direct) {
        return Err(AppError::NotFound(
            "The saved reply no longer matches this conversation.".into(),
        ));
    }
    if let Some((mut step, mid)) = chosen {
        if step.text.is_none() && !mid.is_empty() {
            // Legacy sends only have a subject and Message-ID. Use a verified
            // copy from this account's Sent folder when available.
            step.text = conn
                .query_row(
                    "SELECT b.plain_text FROM messages m JOIN message_bodies b
                    ON b.account_id=m.account_id AND b.folder_name=m.folder_name AND b.uid=m.uid
                 JOIN folders f ON f.account_id=m.account_id AND f.name=m.folder_name
                 JOIN accounts a ON a.id=m.account_id
                 WHERE m.account_id=?1 AND m.message_id IN (?2,?3) AND f.folder_type='sent'
                   AND lower(m.from_email)=lower(a.email) AND length(b.plain_text)>0 LIMIT 1",
                    params![reply.account, mid, mid.trim_matches(['<', '>'])],
                    |r| r.get(0),
                )
                .optional()?;
        }
        reply.step = Some(step);
    }
    reply.can_reply = reply.status == "replied"
        && sender_matches
        && is_valid_email(&reply.from_email)
        && reply.message_id.as_deref().is_some_and(|s| !s.is_empty())
        && !is_unsubscribe_reply(Some(&reply.subject), Some(&reply.text))
        && check_suppressed(conn, &recipient)?.is_none();
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attribution_uses_the_replied_to_step_and_suppression_wins_over_classification() {
        let c = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&c).unwrap();
        c.execute_batch("INSERT INTO accounts(id,email,provider,imap_host,smtp_host)
            VALUES('a','sender@example.org','gmail','test','test');
            INSERT INTO campaigns(id,account_id,name) VALUES('c','a','January');
            INSERT INTO campaign_recipients(id,campaign_id,email,status,reply_account_id,reply_folder_name,reply_message_uid,reply_thread_root_id)
              VALUES(10,'c','iris@example.org','replied','a','INBOX',2,'root');
            INSERT INTO campaign_sends(campaign_id,recipient_id,account_id,status,step_order,message_id,sent_at,rendered_body_plain)
              VALUES('c',10,'a','sent',1,'<first@example.org>','2026-12-01T14:00:00Z','First copy'),
                    ('c',10,'a','sent',2,'<second@example.org>','2026-12-02T14:00:00Z','Second copy');
            INSERT INTO messages(account_id,folder_name,uid,message_id,in_reply_to,thread_root_id,from_email,date,snippet)
              VALUES('a','INBOX',2,'<reply@example.org>','first@example.org','root','iris@example.org','2026-12-03T14:00:00Z','Send a sample?');").unwrap();
        let direct = get(&c, "c", 10).unwrap();
        assert!(direct.direct && direct.can_reply);
        assert_eq!(direct.step.unwrap().text.as_deref(), Some("First copy"));
        assert!(get(&c, "different", 10).is_err());
        c.execute("UPDATE messages SET in_reply_to=NULL", [])
            .unwrap();
        let inferred = get(&c, "c", 10).unwrap();
        assert!(!inferred.direct);
        assert_eq!(inferred.step.unwrap().position, 2);
        c.execute("INSERT INTO suppressions(pattern,kind,source) VALUES('iris@example.org','address','unsubscribe')",[]).unwrap();
        studio::record(&c, "c", 10, "reply", "interested").unwrap();
        assert!(!get(&c, "c", 10).unwrap().can_reply);
        c.execute("UPDATE messages SET thread_root_id='different'", [])
            .unwrap();
        assert!(get(&c, "c", 10).is_err());
        let status: String = c
            .query_row(
                "SELECT status FROM campaign_recipients WHERE id=10",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "replied");
    }
}

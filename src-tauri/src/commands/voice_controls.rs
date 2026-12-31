//! Local writing voice preferences. No status or rule operation calls a model.
use crate::db::{
    accounts, voice_edits, voice_pinned_rules as rules, voice_profiles, voice_profiles_recipient as profiles,
};
use crate::{error::AppError, AppState, LockExt};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Pin {
        text: String,
        #[serde(default)]
        suggestion: bool,
    },
    Unpin {
        id: i64,
    },
    /// Turn a rule into a suggestion, or back.
    Move {
        id: i64,
        suggestion: bool,
    },
    Exclude { enabled: bool },
    Reset,
    /// Answer a pattern CXMail noticed. Kept ones become style suggestions.
    Lesson { id: i64, keep: bool },
}

#[derive(Serialize)]
pub struct VoiceControls {
    rules: Vec<Rule>,
    excluded: bool,
    exclusions: Vec<String>,
    sample_count: i64,
    model: Option<String>,
    /// Patterns waiting for an answer. For the account, everyone's.
    lessons: Vec<voice_edits::Lesson>,
    /// Emails changed between first draft and sent, to look for patterns in.
    changed_emails: i64,
    /// Average rounds of changes: the latest ten emails, and the ten before.
    rounds: Option<(f64, f64)>,
}

#[derive(Serialize)]
struct Rule {
    id: i64,
    recipient: String,
    text: String,
    suggestion: bool,
}

fn kind_of(suggestion: bool) -> rules::Kind {
    if suggestion {
        rules::Kind::Suggestion
    } else {
        rules::Kind::Rule
    }
}

fn has_room(
    conn: &Connection,
    account: &str,
    scope: rules::Scope,
    recipient: &str,
    kind: rules::Kind,
) -> Result<(), AppError> {
    if rules::count_for_scope(conn, account, scope, recipient, kind)? < rules::MAX_RULES_PER_SCOPE {
        return Ok(());
    }
    Err(AppError::General(format!(
        "Remove a {} before adding another.",
        kind.as_str()
    )))
}

fn controls(
    conn: &Connection,
    account: &str,
    recipient: &str,
    change: Option<Change>,
) -> Result<VoiceControls, AppError> {
    if accounts::get_by_id(conn, account)?.is_none() {
        return Err(AppError::NotFound("Account not found".into()));
    }
    let recipient = rules::normalize_recipient(recipient);
    if !recipient.is_empty() && !cxmail_core::campaigns::is_valid_email(&recipient) {
        return Err(AppError::General("Choose a valid contact address.".into()));
    }
    let scope = if recipient.is_empty() {
        rules::Scope::Account
    } else {
        rules::Scope::Recipient
    };
    match change {
        Some(Change::Pin { text, suggestion }) => {
            let kind = kind_of(suggestion);
            let text = text.trim();
            if text.is_empty()
                || text.chars().count() > rules::MAX_RULE_CHARS
                || text.contains('\0')
            {
                return Err(AppError::General(format!(
                    "Enter a {} up to {} characters.",
                    kind.as_str(),
                    rules::MAX_RULE_CHARS
                )));
            }
            let tx = conn.unchecked_transaction()?;
            has_room(&tx, account, scope, &recipient, kind)?;
            rules::add(&tx, account, scope, &recipient, kind, text)?;
            tx.commit()?;
        }
        Some(Change::Move { id, suggestion }) => {
            let kind = kind_of(suggestion);
            let tx = conn.unchecked_transaction()?;
            let row = rules::get_by_id(&tx, id)?.filter(|r| {
                r.account_id == account && r.scope == scope && r.recipient_email == recipient
            });
            let Some(row) = row else {
                return Err(AppError::NotFound(
                    "This entry no longer belongs to this scope.".into(),
                ));
            };
            if row.kind != kind {
                has_room(&tx, account, scope, &recipient, kind)?;
                rules::set_kind(&tx, id, kind)?;
            }
            tx.commit()?;
        }
        Some(Change::Unpin { id }) => {
            let changed = conn.execute(
                "DELETE FROM voice_pinned_rules WHERE account_id=?1 AND recipient_email=?2 AND scope=?3 AND id=?4",
                rusqlite::params![account,recipient,scope.as_str(),id],
            )?;
            if changed != 1 {
                return Err(AppError::NotFound(
                    "This rule no longer belongs to this scope.".into(),
                ));
            }
        }
        Some(Change::Exclude { enabled }) => {
            if recipient.is_empty() {
                return Err(AppError::General("Select a contact to exclude.".into()));
            }
            profiles::set_preference(conn, account, &recipient, enabled)?;
        }
        Some(Change::Lesson { id, keep }) => {
            let tx = conn.unchecked_transaction()?;
            let lesson = voice_edits::list_lessons(&tx, account, "proposed")?
                .into_iter()
                .find(|l| l.id == id)
                .ok_or_else(|| AppError::NotFound("This pattern was already answered.".into()))?;
            if keep {
                let scope = if lesson.recipient.is_empty() {
                    rules::Scope::Account
                } else {
                    rules::Scope::Recipient
                };
                // `add` moves an entry with the same words between the two lists.
                // Keeping a pattern must never soften a rule the user wrote.
                let already = rules::list_effective(&tx, account, &lesson.recipient, rules::Kind::Rule)?
                    .iter()
                    .any(|r| r.rule.eq_ignore_ascii_case(&lesson.text));
                if !already {
                    has_room(&tx, account, scope, &lesson.recipient, rules::Kind::Suggestion)?;
                    rules::add(&tx, account, scope, &lesson.recipient, rules::Kind::Suggestion, &lesson.text)?;
                }
            }
            voice_edits::answer_lesson(&tx, id, keep)?;
            tx.commit()?;
        }
        Some(Change::Reset) => {
            let excluded = profiles::preference(conn, account, &recipient)?.0;
            profiles::set_preference(conn, account, &recipient, excluded)?;
        }
        None => {}
    }
    let mut stmt = conn.prepare("SELECT recipient_email FROM voice_preferences WHERE account_id=?1 AND excluded=1 ORDER BY recipient_email")?;
    let exclusions = stmt
        .query_map([account], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let profile = if recipient.is_empty() {
        voice_profiles::get_by_account(conn, account)?.map(|p| (p.sample_count, p.model_used))
    } else {
        profiles::get(conn, account, &recipient)?.map(|p| (p.sample_count, p.model_used))
    };
    let mut entries = rules::list_effective(conn, account, &recipient, rules::Kind::Rule)?;
    entries.extend(rules::list_effective(conn, account, &recipient, rules::Kind::Suggestion)?);
    let rules = entries
        .into_iter()
        .map(|r| Rule {
            id: r.id,
            recipient: r.recipient_email,
            text: r.rule,
            suggestion: r.kind == rules::Kind::Suggestion,
        })
        .collect();
    let (sample_count, model) = profile.unwrap_or_default();
    let lessons = voice_edits::list_lessons(conn, account, "proposed")?
        .into_iter()
        .filter(|l| recipient.is_empty() || l.recipient == recipient)
        .collect();
    Ok(VoiceControls {
        lessons,
        changed_emails: voice_edits::count_changed_edits(conn, account)?,
        rounds: voice_edits::rounds_trend(conn, account)?,
        rules,
        excluded: exclusions.contains(&recipient),
        exclusions,
        sample_count,
        model,
    })
}

#[tauri::command]
pub async fn writing_voice(
    state: State<'_, AppState>,
    account_id: String,
    recipient: String,
    change: Option<Change>,
) -> Result<VoiceControls, AppError> {
    controls(&state.db.safe_lock(), &account_id, &recipient, change)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_and_contact_rules_have_independent_permissions() {
        let c = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&c).unwrap();
        profiles::create_preferences(&c).unwrap();
        c.execute("INSERT INTO accounts(id,email,provider,imap_host,smtp_host) VALUES('a','me@example.org','imap','example.org','example.org')",[]).unwrap();
        let global = controls(
            &c,
            "a",
            "",
            Some(Change::Pin {
                text: "Keep it short.".into(),
                suggestion: false,
            }),
        )
        .unwrap()
        .rules[0]
            .id;
        let contact = controls(
            &c,
            "a",
            "sam@example.org",
            Some(Change::Pin {
                text: "Use a greeting.".into(),
                suggestion: true,
            }),
        )
        .unwrap();
        assert_eq!(contact.rules.len(), 2);
        assert_eq!(
            contact.rules.iter().map(|r| r.suggestion).collect::<Vec<_>>(),
            [false, true]
        );
        // Moving obeys the same scope limits as removing.
        let moved = controls(
            &c,
            "a",
            "",
            Some(Change::Move { id: global, suggestion: true }),
        )
        .unwrap();
        assert!(moved.rules[0].suggestion && moved.rules[0].id == global);
        assert!(controls(
            &c,
            "a",
            "sam@example.org",
            Some(Change::Move { id: global, suggestion: false })
        )
        .is_err());
        // What the app sends, and what a window from before suggestions sends.
        assert!(matches!(
            serde_json::from_str(r#"{"kind":"move","id":1,"suggestion":true}"#).unwrap(),
            Change::Move { id: 1, suggestion: true }
        ));
        assert!(matches!(
            serde_json::from_str(r#"{"kind":"pin","text":"x"}"#).unwrap(),
            Change::Pin { suggestion: false, .. }
        ));
        assert!(controls(
            &c,
            "a",
            "sam@example.org",
            Some(Change::Unpin { id: global })
        )
        .is_err());
        assert!(controls(&c, "a", "", Some(Change::Exclude { enabled: true })).is_err());
        assert_eq!(controls(&c, "a", "", None).unwrap().rules.len(), 1);
        assert!(
            controls(
                &c,
                "a",
                "sam@example.org",
                Some(Change::Exclude { enabled: true })
            )
            .unwrap()
            .excluded
        );
        assert_eq!(
            controls(&c, "a", "", None).unwrap().exclusions,
            ["sam@example.org"]
        );
    }

    #[test]
    fn a_pattern_waits_for_an_answer_and_never_softens_a_rule() {
        let c = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&c).unwrap();
        c.execute("INSERT INTO accounts(id,email,provider,imap_host,smtp_host) VALUES('a','me@example.org','imap','example.org','example.org')",[]).unwrap();
        let act = |change| controls(&c, "a", "", change);
        act(Some(Change::Pin { text: "Close warmly.".into(), suggestion: false })).unwrap();
        for (text, to) in [("Close warmly.", ""), ("Skip background.", ""), ("Lead with dates.", "sam@example.org")] {
            assert!(voice_edits::propose_lesson(&c, "a", text, to, 4, 2).unwrap());
        }
        let before = act(None).unwrap();
        assert_eq!((before.lessons.len(), before.rules.len()), (3, 1));
        let id = |text: &str| before.lessons.iter().find(|l| l.text == text).unwrap().id;

        act(Some(Change::Lesson { id: id("Close warmly."), keep: true })).unwrap();
        act(Some(Change::Lesson { id: id("Skip background."), keep: false })).unwrap();
        let after = act(Some(Change::Lesson { id: id("Lead with dates."), keep: true })).unwrap();
        assert!(after.lessons.is_empty());
        assert_eq!(after.rules.len(), 1);
        assert!(!after.rules[0].suggestion);
        let sam = controls(&c, "a", "sam@example.org", None).unwrap();
        assert!(sam.rules.iter().any(|r| r.text == "Lead with dates." && r.suggestion));
        // Answered once is answered for good.
        assert!(act(Some(Change::Lesson { id: id("Skip background."), keep: true })).is_err());
        assert!(!voice_edits::propose_lesson(&c, "a", "Skip background.", "", 9, 3).unwrap());
    }
}

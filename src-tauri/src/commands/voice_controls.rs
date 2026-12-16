//! Local writing voice preferences. No status or rule operation calls a model.
use crate::db::{
    accounts, voice_pinned_rules as rules, voice_profiles, voice_profiles_recipient as profiles,
};
use crate::{error::AppError, AppState, LockExt};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Pin { text: String },
    Unpin { id: i64 },
    Exclude { enabled: bool },
    Reset,
}

#[derive(Serialize)]
pub struct VoiceControls {
    rules: Vec<Rule>,
    excluded: bool,
    exclusions: Vec<String>,
    sample_count: i64,
    model: Option<String>,
}

#[derive(Serialize)]
struct Rule {
    id: i64,
    recipient: String,
    text: String,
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
        Some(Change::Pin { text }) => {
            let text = text.trim();
            if text.is_empty()
                || text.chars().count() > rules::MAX_RULE_CHARS
                || text.contains('\0')
            {
                return Err(AppError::General(format!(
                    "Enter a rule up to {} characters.",
                    rules::MAX_RULE_CHARS
                )));
            }
            let tx = conn.unchecked_transaction()?;
            if rules::count_for_scope(&tx, account, scope, &recipient)?
                >= rules::MAX_RULES_PER_SCOPE
            {
                return Err(AppError::General(
                    "Remove a rule before adding another.".into(),
                ));
            }
            rules::add(&tx, account, scope, &recipient, text)?;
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
    let rules = rules::list_effective(conn, account, &recipient)?
        .into_iter()
        .map(|r| Rule {
            id: r.id,
            recipient: r.recipient_email,
            text: r.rule,
        })
        .collect();
    let (sample_count, model) = profile.unwrap_or_default();
    Ok(VoiceControls {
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
            }),
        )
        .unwrap();
        assert_eq!(contact.rules.len(), 2);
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
}

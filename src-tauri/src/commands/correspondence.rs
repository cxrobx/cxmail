//! Local, account-scoped checks. Only use actual sent envelopes for
//! familiarity. An inbound sender can't train the recipient hints.
use crate::{email::smtp::EmailRecipient, error::AppError, AppState};
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use tauri::State;

fn recent(conn: &Connection, account: &str) -> Result<Vec<EmailRecipient>, AppError> {
    let mut statement = conn.prepare(
        "SELECT m.to_list,m.cc_list FROM messages m JOIN folders f
         ON m.account_id=f.account_id AND m.folder_name=f.name
         WHERE m.account_id=?1 AND f.folder_type='sent' ORDER BY m.id DESC LIMIT 500",
    )?;
    let mut rows = statement.query([account])?;
    let mut result = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while let Some(row) = rows.next()? {
        for index in [0, 1] {
            if let Some(list) = row.get::<_, Option<String>>(index)? {
                if let Ok(addresses) = serde_json::from_str::<Vec<EmailRecipient>>(&list) {
                    for address in addresses {
                        if address.email.len() <= 320 && seen.insert(address.email.to_lowercase()) {
                            result.push(address);
                            if result.len() >= 600 {
                                return Ok(result);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(result)
}

#[tauri::command]
pub async fn recent_correspondents(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<Vec<EmailRecipient>, AppError> {
    recent(&state.open_read_conn()?, &account_id)
}

type Destination = (String, String, u32, Option<String>);

// Bind a local link to the exact original row. Never resolve reused IDs by
// subject, sender, or by following a URL supplied in the message itself.
fn source(conn: &Connection, id: i64) -> Result<(String, Destination), AppError> {
    let (account, folder, uid, subject, message_id, date): (
        String,
        String,
        u32,
        Option<String>,
        Option<String>,
        String,
    ) = conn
        .query_row(
            "SELECT account_id,folder_name,uid,subject,message_id,date FROM messages WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(missing)?;
    let bytes = serde_json::to_vec(&(id, &account, &folder, uid, message_id, date))
        .map_err(|_| missing())?;
    let fingerprint = Sha256::digest(bytes);
    Ok((
        format!("{id}/{fingerprint:x}"),
        (account, folder, uid, subject),
    ))
}

fn missing() -> AppError {
    AppError::NotFound("This message is no longer available on this Mac.".into())
}

#[tauri::command]
pub async fn message_link(
    state: State<'_, AppState>,
    id: i64,
    account_id: String,
    folder: String,
    uid: u32,
) -> Result<String, AppError> {
    let (key, (a, f, u, _)) = source(&state.open_read_conn()?, id)?;
    if a != account_id || f != folder || u != uid {
        return Err(missing());
    }
    Ok(format!("cxmail://message/{key}"))
}

fn resolve(conn: &Connection, key: &str) -> Result<Destination, AppError> {
    let id = key
        .split_once('/')
        .and_then(|(id, _)| id.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .ok_or_else(missing)?;
    let (expected, destination) = source(conn, id)?;
    if expected != key {
        return Err(missing());
    }
    Ok(destination)
}

#[tauri::command]
pub async fn resolve_message_link(
    state: State<'_, AppState>,
    key: String,
) -> Result<Destination, AppError> {
    resolve(&state.open_read_conn()?, &key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_expire_and_familiarity_uses_only_the_sending_account() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(r#"CREATE TABLE messages(id INTEGER PRIMARY KEY,account_id,folder_name,uid,subject,message_id,date,to_list,cc_list);
            CREATE TABLE folders(account_id,name,folder_type);
            INSERT INTO folders VALUES('a','Sent','sent'),('b','Sent','sent'),('a','INBOX','inbox');
            INSERT INTO messages VALUES
              (1,'a','Sent',42,'Proof','id1','today','[{"email":"sam@example.org"}]',NULL),
              (2,'b','Sent',42,'Proof','id2','today','[{"email":"other@example.org"}]',NULL),
              (3,'a','INBOX',42,'Proof','id3','today','[{"email":"spoof@example.org"}]',NULL);"#).unwrap();
        let contacts = recent(&c, "a").unwrap();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].email, "sam@example.org");
        let (key, expected) = source(&c, 1).unwrap();
        assert_eq!(resolve(&c, &key).unwrap(), expected);
        assert!(resolve(&c, &key.replace("1/", "2/")).is_err());
        c.execute("UPDATE messages SET message_id='reused' WHERE id=1", [])
            .unwrap();
        assert!(resolve(&c, &key).is_err());
    }
}

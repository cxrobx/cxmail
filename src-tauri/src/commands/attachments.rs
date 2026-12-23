//! Attachment history is metadata-only. A preview or scan fetches only the
//! selected message and checks the immutable mailbox identity and file bytes.
use crate::{
    db,
    email::{attachment_safety, document_text, parser},
    error::AppError,
    AppState, LockExt,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::State;
use tauri_plugin_dialog::DialogExt;

#[derive(Deserialize)]
pub struct Member {
    folder: String,
    uid: u32,
}

#[derive(Serialize)]
pub struct Version {
    folder: String,
    uid: u32,
    date: String,
    index: usize,
    attachment: parser::AttachmentMeta,
}

#[tauri::command]
pub async fn attachment_history(
    state: State<'_, AppState>,
    account_id: String,
    members: Vec<Member>,
) -> Result<Vec<Version>, AppError> {
    if members.len() > 200 {
        return Err(AppError::General("Choose up to 200 messages.".into()));
    }
    let c = state.open_read_conn()?;
    let mut versions = Vec::new();
    for m in members {
        let Some(message) = db::messages::get_by_uid(&c, &account_id, &m.folder, m.uid)? else {
            continue;
        };
        for (index, attachment) in db::messages::get_attachments(&c, &account_id, &m.folder, m.uid)?
            .into_iter()
            .enumerate()
        {
            if attachment.is_inline && attachment.content_id.is_some() {
                continue;
            }
            versions.push(Version {
                folder: m.folder.clone(),
                uid: m.uid,
                date: message.date.clone(),
                index,
                attachment,
            });
        }
    }
    Ok(versions)
}

fn file_label(raw: &str) -> String {
    let raw = raw.rsplit([':', '/', '\\']).next().unwrap_or("");
    let label = attachment_safety::clean_text(raw).0;
    let name: String = label.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().trim_start_matches('.');
    if name.is_empty() || name.len() > 240 {
        "attachment".into()
    } else {
        name.into()
    }
}

/// What a message must still be on the server for its files to be the ones
/// listed here: in the same mailbox, and the same email (gotcha #75).
#[derive(PartialEq)]
pub(super) struct Expected {
    epoch: u32,
    stored: Vec<(u32, Option<String>)>,
}

pub(super) fn expected_at(
    c: &rusqlite::Connection,
    account_id: &str,
    folder: &str,
    uid: u32,
) -> Result<Expected, AppError> {
    let epoch = db::sync_state::get(c, account_id, folder)?
        .and_then(|state| state.uidvalidity)
        .filter(|v| *v != 0 && uid != 0)
        .ok_or_else(|| AppError::General("Sync this folder before opening attachments.".into()))?;
    Ok(Expected { epoch, stored: db::old_mail::message_ids(c, account_id, folder, &[uid])? })
}

pub(super) async fn fetch_message(
    account: &db::accounts::Account,
    folder: &str,
    uid: u32,
    expected: &Expected,
    for_indexing: bool,
) -> Result<Vec<u8>, AppError> {
    use crate::email::imap;
    const LIMIT: usize = 80 * 1024 * 1024;
    db::old_mail::check_on_server(folder)?;
    let mut session = imap::connect_for_account(account).await?;
    let fetched = async {
        let mailbox = session
            .examine(folder)
            .await
            .map_err(|e| AppError::Imap(e.to_string()))?;
        if mailbox.uid_validity != Some(expected.epoch)
            || !imap::other_emails(&mut session, &expected.stored).await?.is_empty()
        {
            return Err(AppError::General(
                "The mailbox changed. Reopen the message.".into(),
            ));
        }
        if !for_indexing {
            return imap::fetch_body(&mut session, uid).await;
        }
        let bytes = imap::fetch_body_prefix(&mut session, uid, LIMIT + 1)
            .await
            .map_err(|e| AppError::Imap(e.to_string()))?
            .ok_or_else(|| AppError::NotFound("Message no longer available.".into()))?;
        if bytes.len() > LIMIT {
            return Err(AppError::General(
                "This message is too large to index.".into(),
            ));
        }
        Ok(bytes)
    }
    .await;
    let _ = imap::disconnect(session, &account.email).await;
    fetched
}

/// Only the native Save panel chooses a destination. Never join a sender's
/// path to Downloads or accept an unchecked write path from the webview.
#[tauri::command]
pub async fn download_attachment(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    account_id: String,
    folder: String,
    uid: u32,
    attachment_index: usize,
) -> Result<bool, AppError> {
    let (account, meta, expected) = {
        let c = state.open_read_conn()?;
        let account = db::accounts::get_by_id(&c, &account_id)?
            .filter(|a| a.is_active)
            .ok_or_else(|| AppError::NotFound("Account not found".into()))?;
        let meta = db::messages::get_attachments(&c, &account_id, &folder, uid)?
            .into_iter()
            .nth(attachment_index)
            .ok_or_else(|| AppError::NotFound("Attachment not found".into()))?;
        let expected = expected_at(&c, &account_id, &folder, uid)?;
        (account, meta, expected)
    };
    let name = file_label(meta.filename.as_deref().unwrap_or("attachment"));
    let dest = tokio::task::spawn_blocking(move || {
        app.dialog().file().set_file_name(name).blocking_save_file()
    })
    .await
    .map_err(|_| AppError::General("Could not open the Save panel.".into()))?;
    let Some(dest) = dest else {
        return Ok(false);
    };
    let path = dest
        .into_path()
        .map_err(|_| AppError::General("Choose a local file.".into()))?;
    let raw = fetch_message(&account, &folder, uid, &expected, false).await?;
    tokio::task::spawn_blocking(move || {
        let bytes = std::panic::catch_unwind(|| {
            parser::received_attachment(
                &raw,
                attachment_index,
                meta.filename.as_deref(),
                usize::MAX,
            )
        })
        .map_err(|_| AppError::Parse("Could not decode the file.".into()))?
        .map_err(|e| AppError::General(e.into()))?;
        check_digest(meta.content_sha256.as_deref(), &bytes)?;
        save_file(&path, &bytes)?;
        Ok(true)
    })
    .await
    .map_err(|_| AppError::General("Could not save the file.".into()))?
}

fn save_file(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    use std::io::Write;
    let mut builder = std::fs::OpenOptions::new();
    builder.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        builder.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = builder.open(path)?;
    file.write_all(bytes)?;
    Ok(())
}

fn check_digest(wanted: Option<&str>, bytes: &[u8]) -> Result<String, AppError> {
    let actual = parser::file_digest(bytes);
    if wanted.is_some_and(|hash| hash != actual) {
        return Err(AppError::General(
            "This file changed. Reopen the message.".into(),
        ));
    }
    Ok(actual)
}

fn preview_extension(bytes: &[u8]) -> Result<&'static str, AppError> {
    match attachment_safety::sniff(bytes) {
        "pdf" => Ok("pdf"),
        "png" => Ok("png"),
        "jpeg" => Ok("jpg"),
        "gif" => Ok("gif"),
        "text" if !bytes.contains(&0) => Ok("txt"),
        _ => Err(AppError::General(
            "Quick Look supports PDF, images and plain text here.".into(),
        )),
    }
}

#[cfg(target_os = "macos")]
fn quick_look(bytes: &[u8]) -> Result<(), AppError> {
    use std::{
        os::unix::fs::DirBuilderExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let ext = preview_extension(bytes)?;
    let dir = std::env::temp_dir().join(format!("cxmail-preview-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let path = dir.join(format!("Attachment.{ext}"));
    let result = (|| {
        save_file(&path, bytes)?;
        let mut child = Command::new("/usr/bin/qlmanage")
            .arg("-p")
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(AppError::General(
                        "Quick Look could not open this file.".into(),
                    ));
                }
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(600) {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    })();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
    result
}

#[cfg(not(target_os = "macos"))]
fn quick_look(_: &[u8]) -> Result<(), AppError> {
    Err(AppError::General("Quick Look requires macOS.".into()))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Inspection {
    Preview,
    Verify,
    Recognize,
}

#[tauri::command]
pub async fn inspect_attachment(
    state: State<'_, AppState>,
    account_id: String,
    folder: String,
    uid: u32,
    attachment_index: usize,
    action: Inspection,
) -> Result<usize, AppError> {
    let (epoch, id, meta) = {
        let c = state.open_read_conn()?;
        let epoch = expected_at(&c, &account_id, &folder, uid)?.epoch;
        let id = db::intelligence::message_id(&c, &account_id, &folder, uid)?;
        let meta = db::messages::get_attachments(&c, &account_id, &folder, uid)?
            .into_iter()
            .nth(attachment_index)
            .ok_or_else(|| AppError::NotFound("File not found.".into()))?;
        (epoch, id, meta)
    };
    let bytes = crate::mcp_remote_send::received_attachment(
        &state.db_path.to_string_lossy(),
        &account_id,
        &folder,
        uid,
        epoch,
        attachment_index,
    )
    .await?;
    let hash = check_digest(meta.content_sha256.as_deref(), &bytes)?;
    let filename = meta.filename.as_deref().unwrap_or("attachment").to_owned();
    let passages = tokio::task::spawn_blocking(move || match action {
        Inspection::Preview => quick_look(&bytes).map(|()| vec![]),
        Inspection::Verify => Ok(vec![]),
        Inspection::Recognize => {
            let text = document_text::recognize_scan(&bytes).ok_or_else(|| {
                AppError::General("No readable scan. Try a PDF, PNG or JPEG under 5 MB.".into())
            })?;
            Ok(parser::document_passages(
                attachment_index,
                &filename,
                &text,
                bytes.starts_with(b"%PDF-"),
                true,
            ))
        }
    })
    .await
    .map_err(|_| AppError::General("File inspection stopped.".into()))??;
    let c = state.db.safe_lock();
    let tx = c.unchecked_transaction()?;
    if db::intelligence::message_id(&tx, &account_id, &folder, uid)? != id
        || db::sync_state::get(&tx, &account_id, &folder)?.and_then(|r| r.uidvalidity)
            != Some(epoch)
    {
        return Err(AppError::General(
            "Mailbox changed. Reopen the message.".into(),
        ));
    }
    tx.execute(
        "UPDATE attachments SET content_sha256=?1 WHERE id=(
        SELECT id FROM attachments WHERE account_id=?2 AND folder_name=?3 AND message_uid=?4
        ORDER BY id LIMIT 1 OFFSET ?5) AND content_sha256 IS NULL AND filename IS ?6",
        rusqlite::params![
            hash,
            account_id,
            folder,
            uid,
            attachment_index,
            meta.filename
        ],
    )?;
    for (source, text) in &passages {
        db::knowledge::index_source(&tx, id, source, text)?;
    }
    tx.commit()?;
    Ok(passages.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_file_type_comes_from_bytes_and_download_stays_a_leaf() {
        assert_eq!(file_label("../../secret/proof.pdf"), "proof.pdf");
        assert_eq!(file_label("..\\hidden\\.test\u{202e}.txt"), "test.txt");
        assert_eq!(file_label(".."), "attachment");
        assert_eq!(preview_extension(b"%PDF-1.7").unwrap(), "pdf");
        assert!(preview_extension(b"#!/bin/sh").is_err());
        assert!(preview_extension(b"<html>not text</html>").is_err());
        assert!(check_digest(Some("unrelated"), b"file").is_err());
    }
}

use crate::db;
use crate::email::{draft_local, draft_revisions, imap, smtp};
use crate::error::AppError;
use crate::AppState;
use crate::LockExt;

// Moved into `cxmail-email` so the MCP send path can reach it without
// depending on the app crate. Re-exported at the old name.
pub(crate) use crate::email::attachment_file::read_attachment_from_path;
use base64::Engine;
use serde::Serialize;
use tauri::{Emitter, State};

#[derive(Debug, Clone, Serialize)]
pub struct SendResult {
    pub send_id: Option<String>,
    pub message_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SavedDraftRef {
    pub folder: String,
    pub uid: u32,
    /// The draft's stable identity (`db::drafts`, v60) — names the draft
    /// itself, where `uid` names one revision of it. Set for every draft saved
    /// since v60.
    pub draft_id: Option<String>,
}

#[tauri::command]
pub async fn send_email(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    account_id: String,
    email: smtp::OutgoingEmail,
    delay_seconds: Option<u32>,
    followup_at: Option<String>,
    source_draft: Option<super::schedule::SourceDraft>,
) -> Result<SendResult, AppError> {
    let account = {
        let conn = state.db.safe_lock();
        db::accounts::get_by_id(&conn, &account_id)?
            .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?
    };

    let mut email = email;
    // Validate the From before anything reaches SMTP. Unlike the draft path,
    // `smtp::send_email` has always honoured `from_email` verbatim — so
    // without this an arbitrary address from the frontend would go out on the
    // wire. Resolving also normalizes the spelling and picks up the alias's
    // own display name.
    let from = resolve_from(&state, &account, &email)?;
    email.from_email = from.email.clone();
    if let Some(name) = from.display_name.clone() {
        email.from_name = Some(name);
    }

    crate::email::scheduling::validate(&email)?;
    let delay = delay_seconds.unwrap_or(0);
    if delay > 300 {
        return Err(AppError::General("Invalid Undo delay".into()));
    }
    let message_id = format!("<{}@cxmail.app>", uuid::Uuid::new_v4());
    let db = state.db.clone();
    let id = super::schedule::enqueue(&state, &account_id, source_draft, |tx, source| {
        let json = crate::email::scheduling::snapshot(&email, &message_id, source)?;
        let id = db::scheduled::hold(tx, &account_id, &json, delay)?;
        db::scheduled::set_reminder(tx, id, followup_at.as_deref())?;
        Ok(id)
    })?;
    let send_id = id.to_string();

    // No external side effects (including tracker registration) before claim.
    let delivery_id = message_id.clone();
    let deliver = async move {
        if !db::scheduled::release(&db.safe_lock(), id)? {
            return Ok::<_, AppError>(false);
        }
        crate::delivery::maybe_inject_tracking_pixel(&db, &account, &mut email).await;
        let result = smtp::send_email_with_message_id(&account, &email, Some(&delivery_id)).await;
        crate::delivery::record_delivery(&db.safe_lock(), id, &result);
        if result.is_ok() { crate::delivery_cleanup::after_send(&db, id); }
        result.map(|_| true)
    };
    if delay == 0 {
        if !deliver.await? {
            return Err(AppError::General("Delivery was interrupted. Review Outbox.".into()));
        }
        let _ = app.emit("scheduled-send-processed", 1);
        return Ok(SendResult { send_id: None, message_id });
    }
    let event_id = send_id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(delay.into())).await;
        let event = match deliver.await {
            Ok(true) => app.emit("send-completed", &event_id),
            Ok(false) => app.emit("send-cancelled", &event_id),
            Err(e) => app.emit("send-failed", serde_json::json!({
                "sendId": event_id,
                "error": e.to_string(),
            })),
        };
        if let Err(e) = event {
            log::warn!("Could not notify the compose window of delivery: {e}");
        }
        let _ = app.emit("scheduled-send-processed", 1);
    });
    Ok(SendResult { send_id: Some(send_id), message_id })
}

#[tauri::command]
pub async fn cancel_send(
    state: State<'_, AppState>,
    send_id: String,
) -> Result<(), AppError> {
    let id = send_id.parse::<i64>()
        .map_err(|_| AppError::General("Invalid send ID".into()))?;
    db::scheduled::undo(&state.db.safe_lock(), id)
}

/// Build the draft's raw MIME.
///
/// `from` is the RESOLVED send-as address (`db::identities::resolve_send_as`),
/// not the raw `email.from_email`: a draft's `From:` used to be hardcoded to
/// the account's own address, so a draft saved while an alias was selected
/// came back addressed from the primary — the send path honoured
/// `from_email` and the draft path did not, and they disagreed silently.
/// Resolving above this call is also what keeps a `From` the user never
/// configured from reaching IMAP.
fn build_draft_raw(
    from: &db::identities::SendAsAddress,
    email: &smtp::OutgoingEmail,
    message_id_bare: &str,
    draft_id: &str,
) -> Result<String, AppError> {
    let mut message = mail_builder::MessageBuilder::new();
    // mail-builder wraps the value in `<` `>` itself — pass the bare ID.
    message = message.message_id(message_id_bare);
    // The draft's stable identity rides in the MIME (v60) so the folder sync
    // can re-link a revision this process never saw — see `db::drafts`.
    message = message.header(
        draft_local::DRAFT_ID_HEADER,
        mail_builder::headers::raw::Raw::new(draft_id),
    );
    // The display name follows the address: an alias may carry its own, and
    // falling back to the caller's keeps the account's name when it does not.
    match from.display_name.as_deref().or(email.from_name.as_deref()) {
        Some(name) => message = message.from((name, from.email.as_str())),
        None => message = message.from(from.email.as_str()),
    }
    // One `.to()` / `.cc()` / `.bcc()` call per field — see `smtp::to_address_list`.
    if !email.to.is_empty() {
        message = message.to(smtp::to_address_list(&email.to));
    }
    if !email.cc.is_empty() {
        message = message.cc(smtp::to_address_list(&email.cc));
    }
    if !email.bcc.is_empty() {
        message = message.bcc(smtp::to_address_list(&email.bcc));
    }
    message = message.subject(&email.subject);
    if let Some(reply_to) = &email.in_reply_to {
        // Pass the bare ID — mail-builder re-wraps in `<` `>` (matches message_id above).
        message = message.in_reply_to(smtp::strip_message_id_brackets(reply_to));
    }
    if let Some(refs) = &email.references {
        message = message.header(
            "References",
            mail_builder::headers::raw::Raw::new(refs.as_str()),
        );
    }
    let styled_html = crate::email::inline_styles::apply_inline_font_styles(&email.html_body);
    message.html_body = Some(crate::email::body_images::html_part(&styled_html));

    for att in &email.attachments {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&att.data_base64)
            .map_err(|e| AppError::General(format!("Invalid base64 attachment: {}", e)))?;
        message = message.attachment(att.content_type.as_str(), att.filename.as_str(), decoded);
    }

    message
        .write_to_string()
        .map_err(|e| AppError::General(format!("Failed to build draft: {}", e)))
}

/// Which address this outgoing message may be sent / saved FROM.
///
/// `OutgoingEmail.from_email` arrives from the frontend, so it is validated
/// here rather than trusted (architecture invariant #6). Blank means "the
/// account's own address", which is what every caller sent before send-as
/// existed; anything the account is not configured to send as is refused with
/// a message naming the remedy. One matcher for the whole app
/// (`db::identities::resolve_for_account`) — the MCP draft handlers call the
/// same one.
pub(crate) fn resolve_from(
    state: &AppState,
    account: &db::accounts::Account,
    email: &smtp::OutgoingEmail,
) -> Result<db::identities::SendAsAddress, AppError> {
    let conn = state.db.safe_lock();
    db::identities::resolve_for_account(
        &conn,
        &account.id,
        &account.email,
        account.display_name.as_deref(),
        Some(email.from_email.as_str()),
    )
}

fn resolve_drafts_folder(state: &AppState, account_id: &str, provider: &str) -> String {
    let conn = state.db.safe_lock();
    db::folders::folder_for_account(&conn, account_id, provider, "drafts")
}

/// Where a `cxmail://draft/…` link points, resolved against THIS Mac's DB.
#[derive(Debug, Serialize)]
pub struct DraftLocation {
    pub account_id: String,
    pub folder: String,
    pub uid: u32,
}

/// Resolve a `cxmail://draft/…` deep link to the draft's current revision.
/// Either `draft_id` (stable across saves, and across Macs — account ids are
/// per machine) or `account_id` + `uid`. `Ok(None)` = not known here (yet):
/// the caller retries, since a draft saved moments ago can lag into the DB.
#[tauri::command]
pub async fn resolve_draft_link(
    state: State<'_, AppState>,
    draft_id: Option<String>,
    account_id: Option<String>,
    uid: Option<u32>,
) -> Result<Option<DraftLocation>, AppError> {
    let clean = |v: Option<String>| {
        v.map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.len() <= 128)
    };
    let conn = state.db.safe_lock();
    let location = match (clean(draft_id), clean(account_id), uid) {
        (Some(id), None, None) => Ok(db::drafts::open_target(&conn, &id)?.map(|r| DraftLocation {
            account_id: r.account_id,
            folder: r.folder_name,
            uid: r.current_uid,
        })),
        (None, Some(acct), Some(uid)) => {
            let Some(account) = db::accounts::get_by_id(&conn, &acct)? else {
                return Ok(None);
            };
            let folder =
                db::folders::folder_for_account(&conn, &account.id, &account.provider, "drafts");
            Ok(Some(DraftLocation {
                account_id: account.id,
                folder,
                uid,
            }))
        }
        _ => Err(AppError::General(
            "a draft link names a draft_id, or an account id and a UID".to_string(),
        )),
    }?;
    if let Some(loc) = &location {
        db::draft_cleanup::ensure_current(&conn, &loc.account_id, &loc.folder, loc.uid)?;
    }
    Ok(location)
}

#[tauri::command]
pub async fn save_draft(
    state: State<'_, AppState>,
    account_id: String,
    email: smtp::OutgoingEmail,
) -> Result<SavedDraftRef, AppError> {
    let account = {
        let conn = state.db.safe_lock();
        db::accounts::get_by_id(&conn, &account_id)?
            .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?
    };

    // Resolve the From before any IMAP work (#30's ordering): an address the
    // account is not configured to send as is a caller error, and a caller
    // error must not leave a draft on the server.
    let from = resolve_from(&state, &account, &email)?;

    let drafts_folder = resolve_drafts_folder(&state, &account_id, &account.provider);
    let message_id_bare = format!("{}@cxmail.app", uuid::Uuid::new_v4());
    let message_id_header = format!("<{}>", message_id_bare);
    // First save mints the draft's identity (v60).
    let draft_id = uuid::Uuid::new_v4().to_string();
    let raw = build_draft_raw(&from, &email, &message_id_bare, &draft_id)?;

    let mut session = imap::connect_for_account(&account).await?;
    // The drafts row records the UIDVALIDITY the UID was issued under — a UID
    // means nothing outside its mailbox generation.
    let (uidvalidity, _) = imap::select_folder(&mut session, &drafts_folder).await?;
    // \Seen so the post-save folder sync doesn't treat the draft as new unread mail
    // (would fire desktop notifications + inflate the tray badge per autosave).
    // \Draft is the RFC 3501 marker every IMAP client sets for drafts.
    session
        .append(&drafts_folder, Some("(\\Seen \\Draft)"), None, raw.as_bytes())
        .await
        .map_err(|e| AppError::Imap(format!("APPEND to Drafts failed: {}", e)))?;

    let uid = imap::find_uid_by_message_id(&mut session, &drafts_folder, &message_id_header).await?;
    crate::draft_watch::note_own_revision(&account_id, &drafts_folder, uid);
    let may_store = draft_local::may_store(&mut session, &state.db, &account_id, &drafts_folder).await;
    let _ = imap::disconnect(session, &account.email).await;

    // Persist the freshly-APPENDed draft into the local cache so it shows up
    // in search immediately (the FTS triggers index the insert). IMAP is
    // still the source of truth — if this fails the next Drafts sync
    // reconciles state.
    persist_draft_to_local(&state, &account_id, &drafts_folder, uid, raw.as_bytes(), may_store);
    {
        let conn = state.db.safe_lock();
        if let Err(e) =
            db::drafts::link(&conn, &draft_id, &account_id, &drafts_folder, uidvalidity, uid, Some(&message_id_header))
        {
            log::warn!("save_draft: drafts row for {} not written: {}", draft_id, e);
        }
    }

    log::info!(
        "Draft saved to {} (UID {}, draft {}) for {}",
        drafts_folder, uid, draft_id, account.email
    );
    Ok(SavedDraftRef {
        folder: drafts_folder,
        uid,
        draft_id: Some(draft_id),
    })
}

/// Shared between save_draft and edit_draft: parse the raw MIME we just
/// APPENDed and write it to messages/message_bodies (tightly scoped DB lock,
/// Gotcha #11). The v40 FTS triggers index the write — no search-side call.
fn persist_draft_to_local(
    state: &AppState,
    account_id: &str,
    folder: &str,
    uid: u32,
    raw: &[u8],
    may_store: bool,
) {
    let conn = state.db.safe_lock();
    if let Err(e) = draft_local::persist_local_draft(&conn, account_id, folder, uid, raw, may_store) {
        log::warn!(
            "save/edit_draft: local DB write failed for UID {} in {}: {}",
            uid, folder, e
        );
    }
}

/// Replace an existing draft: APPEND the updated version, then delete the old UID.
/// APPEND runs first so a failed delete leaves a duplicate draft rather than losing content.
/// The delete is a targeted `UID EXPUNGE` — a mailbox-wide EXPUNGE would also purge
/// whatever another client had marked `\Deleted` in the folder (gotcha #57).
///
/// v60: `uid` is resolved to the logical draft (`db::drafts`) and the row is
/// CLAIMED — a compare-and-set on `current_uid` — before any IMAP work. If the
/// MCP (or another instance) has already replaced this revision, or holds the
/// claim, this returns a `Draft conflict:` error and writes nothing. The
/// composer keeps its dirty content on a failed save, adopts the live UID from
/// the bridge's `draft-updated` event, and its next autosave lands on that
/// revision. A draft with no row (saved before v60) proceeds unclaimed and
/// gets its row on this save.
#[tauri::command]
pub async fn edit_draft(
    state: State<'_, AppState>,
    account_id: String,
    folder: String,
    uid: u32,
    email: smtp::OutgoingEmail,
) -> Result<SavedDraftRef, AppError> {
    let account = {
        let conn = state.db.safe_lock();
        db::accounts::get_by_id(&conn, &account_id)?
            .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?
    };

    // Above the claim and every IMAP call (#30/#57's ordering): a From the
    // account cannot send as must not cost the draft its claim, let alone
    // reach the server.
    let from = resolve_from(&state, &account, &email)?;

    let drafts_folder = resolve_drafts_folder(&state, &account_id, &account.provider);
    // The folder the user saw is usually drafts_folder, but trust the caller's
    // value in case of non-standard mailbox layouts.
    let old_folder = if folder.is_empty() {
        drafts_folder.clone()
    } else {
        folder.clone()
    };

    let (existing, stored) = {
        let conn = state.db.safe_lock();
        db::draft_cleanup::ensure_current(&conn, &account_id, &old_folder, uid)?;
        (
            db::drafts::find_by_uid(&conn, &account_id, &old_folder, uid)?,
            db::old_mail::message_ids(&conn, &account_id, &old_folder, &[uid])?,
        )
    };
    let draft_id = existing
        .as_ref()
        .map(|r| r.draft_id.clone())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let claim_token = uuid::Uuid::new_v4().to_string();
    let claimed = if existing.is_some() {
        let outcome = {
            let conn = state.db.safe_lock();
            db::drafts::claim(&conn, &draft_id, uid, &claim_token)?
        };
        match outcome {
            db::drafts::ClaimOutcome::Claimed => true,
            db::drafts::ClaimOutcome::Moved { current_uid } => {
                return Err(AppError::General(format!(
                    "Draft conflict: UID {uid} is no longer the current revision of draft {draft_id} (now UID {current_uid}); nothing was saved"
                )));
            }
            db::drafts::ClaimOutcome::Busy { expires_at } => {
                return Err(AppError::General(format!(
                    "Draft conflict: draft {draft_id} is being saved by another writer (claim held until {expires_at}); nothing was saved"
                )));
            }
            // The row vanished between lookup and claim — proceed as a
            // pre-v60 draft would and re-create it on success.
            db::drafts::ClaimOutcome::Missing => false,
        }
    } else {
        false
    };

    let result = replace_draft_revision(
        &state,
        &account,
        &account_id,
        &old_folder,
        uid,
        &email,
        &from,
        &drafts_folder,
        &draft_id,
        &claim_token,
        claimed,
        &stored,
    )
    .await;
    if result.is_err() && claimed {
        let conn = state.db.safe_lock();
        if let Err(e) = db::drafts::release(&conn, &draft_id, &claim_token) {
            log::warn!("edit_draft: releasing claim on {} failed: {}", draft_id, e);
        }
    }
    result
}

/// The IMAP half of `edit_draft`, split out so the caller can release the
/// claim on any failure. Returns only after the new revision is on the server
/// and the drafts row points at it.
#[allow(clippy::too_many_arguments)]
async fn replace_draft_revision(
    state: &AppState,
    account: &db::accounts::Account,
    account_id: &str,
    old_folder: &str,
    uid: u32,
    email: &smtp::OutgoingEmail,
    from: &db::identities::SendAsAddress,
    drafts_folder: &str,
    draft_id: &str,
    claim_token: &str,
    claimed: bool,
    stored: &[(u32, Option<String>)],
) -> Result<SavedDraftRef, AppError> {
    let mut session = imap::connect_for_account(account).await?;

    // T666 — ask the SERVER which revision is current before writing. This
    // Mac's `drafts` row only knows what this Mac wrote or synced, so a
    // compose window here would otherwise autosave its stale text as a new
    // revision over an edit another machine (the MCP on another Mac) made
    // since. A newer revision refuses the save before the APPEND; the composer
    // adopts the UID named in the error (`now UID N`) and reloads or asks.
    let scan = match draft_revisions::scan(&mut session, old_folder).await {
        Ok(s) => s,
        Err(e) => {
            let _ = imap::disconnect(session, &account.email).await;
            return Err(e);
        }
    };
    // A draft this Mac has no row for (synced before v60, or opened before the
    // sync linked it) still carries its real id on the server; use that, so
    // the check below and the cleanup after see every revision of it.
    //
    // Unless a new mailbox has another draft there (gotcha #75): that one keeps
    // its id and its place, and this one is saved next to it.
    let known = claimed.then_some(draft_id);
    let ours = match draft_revisions::is_same_draft(&mut session, &scan, uid, known, stored).await {
        Ok(ours) => ours,
        Err(e) => {
            let _ = imap::disconnect(session, &account.email).await;
            return Err(e);
        }
    };
    let kept = draft_revisions::id_to_keep(&scan, uid, known, ours).map(str::to_string);
    let claimed = if claimed && kept.is_none() {
        let released = db::drafts::release(&state.db.safe_lock(), draft_id, claim_token);
        if let Err(e) = released {
            let _ = imap::disconnect(session, &account.email).await;
            return Err(e);
        }
        false
    } else {
        claimed
    };
    let draft_id = kept.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let draft_id = draft_id.as_str();
    let revisions = scan.revisions(draft_id).to_vec();
    if let draft_revisions::Resolution::Moved { current } =
        draft_revisions::resolve(&revisions, uid, false)
    {
        let _ = imap::disconnect(session, &account.email).await;
        {
            let conn = state.db.safe_lock();
            if let Err(e) =
                db::drafts::link(&conn, draft_id, account_id, old_folder, scan.uidvalidity, current, scan.name_of(current))
            {
                log::warn!("edit_draft: linking newer revision {current} of {draft_id}: {e}");
            }
        }
        return Err(AppError::General(format!(
            "Draft conflict: UID {uid} is no longer the current revision of draft {draft_id} (now UID {current}); nothing was saved"
        )));
    }

    let message_id_bare = format!("{}@cxmail.app", uuid::Uuid::new_v4());
    let message_id_header = format!("<{}>", message_id_bare);
    let raw = match build_draft_raw(from, email, &message_id_bare, draft_id) {
        Ok(r) => r,
        Err(e) => {
            let _ = imap::disconnect(session, &account.email).await;
            return Err(e);
        }
    };
    let (uidvalidity, _) = imap::select_folder(&mut session, drafts_folder).await?;

    // Same flag rationale as save_draft: \Seen suppresses new-mail notification +
    // unread badge from the post-save sync; \Draft is the RFC 3501 marker.
    session
        .append(drafts_folder, Some("(\\Seen \\Draft)"), None, raw.as_bytes())
        .await
        .map_err(|e| AppError::Imap(format!("APPEND to Drafts failed: {}", e)))?;

    let new_uid =
        imap::find_uid_by_message_id(&mut session, drafts_folder, &message_id_header).await?;
    crate::draft_watch::note_own_revision(account_id, drafts_folder, new_uid);

    // The new revision is on the server: move the pointer NOW, before the
    // old-UID delete. From here on the old revision is the duplicate.
    {
        let conn = state.db.safe_lock();
        let name = Some(message_id_header.as_str());
        let moved = if claimed {
            db::drafts::advance(&conn, draft_id, claim_token, uidvalidity, new_uid, name)
        } else {
            db::drafts::link(&conn, draft_id, account_id, drafts_folder, uidvalidity, new_uid, name)
        };
        if let Err(e) = moved {
            log::warn!(
                "edit_draft: drafts row for {} not advanced to UID {}: {}",
                draft_id, new_uid, e
            );
        }
    }

    let may_store = draft_local::may_store(&mut session, &state.db, account_id, drafts_folder).await;

    // Now retire the old revision, plus any older revision of this draft a
    // cross-machine race left behind (T666), so Drafts holds one copy.
    // Never anything at or above `new_uid`: that is a newer writer's.
    let to_retire = draft_revisions::superseded(&revisions, ours.then_some(uid), new_uid);
    let retired = draft_revisions::retire(&mut session, old_folder, &to_retire).await;
    if retired.len() != to_retire.len() {
        log::warn!(
            "edit_draft: retired {:?} of {:?} for draft {} (the rest stay as duplicates until the next save)",
            retired, to_retire, draft_id
        );
    }

    let _ = imap::disconnect(session, &account.email).await;

    // Evict the old UID from the local cache (the FTS delete trigger evicts
    // the search row in the same transaction), then persist the new one.
    {
        let conn = state.db.safe_lock();
        if let Err(e) = draft_revisions::evict(&conn, account_id, old_folder, &retired) {
            log::warn!(
                "edit_draft: local DB delete of old UID {} in {} failed: {}",
                uid, old_folder, e
            );
        }
    }

    persist_draft_to_local(state, account_id, drafts_folder, new_uid, raw.as_bytes(), may_store);

    log::info!(
        "Draft UID {} replaced with UID {} in {} (draft {}) for {}",
        uid, new_uid, drafts_folder, draft_id, account.email
    );
    Ok(SavedDraftRef {
        folder: drafts_folder.to_string(),
        uid: new_uid,
        draft_id: Some(draft_id.to_string()),
    })
}

/// Read a file from disk and return it as base64 with metadata for compose attachments.
#[tauri::command]
pub async fn read_file_as_base64(
    path: String,
) -> Result<(String, String, String), AppError> {
    let (filename, content_type, data) = read_attachment_from_path(&path)?;
    let b64 = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        &data,
    );
    Ok((filename, content_type, b64))
}


/// Fetch a message's real (non-inline) attachments as `OutgoingAttachment`s
/// (filename, content_type, base64 bytes) so they can be reloaded into the
/// compose window when editing an existing draft. Without this, opening a draft
/// shows no attachments AND re-saving rebuilds the draft without them — silently
/// dropping the files. Inline cid: body images are excluded (already embedded as
/// data: URIs in the HTML body). Mirrors `download_attachment`'s IMAP fetch path.
#[tauri::command]
pub async fn fetch_outgoing_attachments(
    state: State<'_, AppState>,
    account_id: String,
    folder: String,
    uid: u32,
) -> Result<Vec<smtp::OutgoingAttachment>, AppError> {
    let to_outgoing = |b: db::draft_blobs::DraftBlob| smtp::OutgoingAttachment {
        filename: b.filename,
        content_type: b.content_type,
        data_base64: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &b.data),
    };

    // Local first. A draft this software saved has its parts cached
    // (`persist_local_draft`), so the common reopen never touches IMAP —
    // which on 2026-08-25 was a fresh connection, an 8.8 MB FETCH and a 5 s
    // LOGOUT timeout, per open, on an account that could barely connect.
    // A cache with fewer files than the draft lists was written when an attached
    // image counted as a body picture; it goes to IMAP instead.
    let (cached, listed) = {
        let conn = state.db.safe_lock();
        let listed = db::messages::get_attachments(&conn, &account_id, &folder, uid)?
            .iter()
            .filter(|a| !(a.is_inline && a.content_id.is_some()))
            .count();
        (db::draft_blobs::get(&conn, &account_id, &folder, uid)?, listed)
    };
    if !cached.is_empty() && cached.len() >= listed {
        log::info!(
            "fetch_outgoing_attachments: account={} folder={} uid={} -> {} attachment(s) (cached)",
            account_id,
            folder,
            uid,
            cached.len()
        );
        return Ok(cached.into_iter().map(to_outgoing).collect());
    }

    let (account, stored) = {
        let conn = state.db.safe_lock();
        let account = db::accounts::get_by_id(&conn, &account_id)?
            .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?;
        (account, db::old_mail::message_ids(&conn, &account_id, &folder, &[uid])?)
    };

    let mut session = imap::connect_for_account(&account).await?;
    // Caches them, so the NEXT open of this draft is local: this is the path
    // drafts saved before v59 (or by another client) take once.
    let blobs = draft_local::download_files(&mut session, &state.db, &account_id, &folder, uid, &stored).await;
    // The bytes are in hand; the LOGOUT is hygiene, not part of the answer.
    // Awaiting it here put its 5 s timeout on the critical path of every open.
    let email = account.email.clone();
    tokio::spawn(async move {
        let _ = imap::disconnect(session, &email).await;
    });

    let blobs = blobs?;
    log::info!(
        "fetch_outgoing_attachments: account={} folder={} uid={} -> {} attachment(s) (fetched from IMAP)",
        account_id,
        folder,
        uid,
        blobs.len()
    );
    Ok(blobs.into_iter().map(to_outgoing).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gmail strips `data:` pictures, so a saved draft carries them as parts,
    /// next to an attached image that stays a file.
    #[test]
    fn a_draft_carries_body_pictures_as_parts() {
        let email: smtp::OutgoingEmail = serde_json::from_value(serde_json::json!({
            "from_email": "me@example.com", "from_name": null,
            "to": [{ "name": null, "email": "friend@example.com" }], "cc": [], "bcc": [],
            "subject": "Pictures",
            "html_body": "<p>See <img src=\"data:image/png;base64,iVBORw0KGgo=\"></p>",
            "attachments": [{ "filename": "a.png", "content_type": "image/png", "data_base64": "iVBORw0KGgo=" }]
        })).unwrap();
        let from = db::identities::SendAsAddress {
            account_id: "acct".into(),
            email: "me@example.com".into(),
            display_name: None,
            signature_html: None,
            is_primary: true,
            identity_id: None,
            from_sent: false,
        };
        let raw = build_draft_raw(&from, &email, "id@cxmail.app", "d1").unwrap();
        assert!(raw.contains("multipart/related") && raw.contains("cid:") && !raw.contains("data:image"));
        let files: Vec<_> = crate::email::parser::extract_all_attachments(raw.as_bytes())
            .into_iter().filter(|a| !a.3).map(|a| a.0).collect();
        assert_eq!(files, ["a.png"]);
        let (_, wire) = smtp::build_outgoing_wire_message(&email, None).unwrap();
        let wire = String::from_utf8(wire).unwrap();
        assert!(wire.contains("multipart/related") && !wire.contains("data:image"));
    }

    /// The draft path used to hardcode the account's own address, so an alias
    /// draft came back From the primary. The resolved send-as is what must
    /// reach the header, whatever the frontend's `from_email` said.
    #[test]
    fn a_draft_is_built_from_the_resolved_send_as_address() {
        let email: smtp::OutgoingEmail = serde_json::from_value(serde_json::json!({
            "from_email": "sidalias@icloud.com",
            "from_name": "Chris",
            "to": [{ "name": null, "email": "friend@example.com" }],
            "cc": [],
            "bcc": [],
            "subject": "Re: Hello",
            "html_body": "<p>hi</p>",
            "text_body": "hi",
            "attachments": []
        }))
        .expect("OutgoingEmail fixture");
        let alias = db::identities::SendAsAddress {
            account_id: "acct".into(),
            email: "rileyprime@icloud.com".into(),
            display_name: None,
            signature_html: None,
            is_primary: false,
            identity_id: Some(2),
            from_sent: false,
        };
        let raw = build_draft_raw(&alias, &email, "x@cxmail.app", "draft-1").unwrap();
        let text = raw.as_str();
        let from_line = text
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("from:"))
            .expect("a From header");
        assert!(from_line.contains("rileyprime@icloud.com"), "{from_line}");
        assert!(!from_line.contains("sidalias@"), "{from_line}");
        assert!(from_line.contains("Chris"), "the caller's name survives: {from_line}");
    }
}

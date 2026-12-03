use crate::db;
use crate::AppState;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

/// Minimum seconds between notification bursts.
const DEBOUNCE_SECS: u64 = 5;

/// Timestamp of last notification (epoch seconds).
static LAST_NOTIFIED: AtomicU64 = AtomicU64::new(0);

/// Information about a newly arrived message.
pub struct NewMailInfo {
    pub account_id: String,
    /// The folder the message landed in. Carried because the notification's
    /// "Open in Claude" action needs the full `(account_id, folder, uid)`
    /// triple — `account_id` + `uid` alone cannot address a message.
    pub folder: String,
    pub uid: u32,
    pub from_name: Option<String>,
    pub from_email: Option<String>,
    pub subject: Option<String>,
}

/// Keep only the new mail that deserves a popup: messages categorized
/// `primary` (or not yet categorized, which reads as primary). Social, updates,
/// promotions and junk still count toward the badge but never notify.
///
/// The ONE place this decision is made — both the periodic sync
/// (`commands::messages::notify_new_mail`) and the real-time IDLE path
/// (`idle::mini_sync`) call it. The IDLE path used to skip it, so every
/// LinkedIn/newsletter arrival popped a banner.
///
/// Must run after `apply_header_batch`, which is what writes the category.
pub fn primary_only(
    conn: &rusqlite::Connection,
    account_id: &str,
    folder: &str,
    mail: Vec<NewMailInfo>,
) -> Vec<NewMailInfo> {
    if mail.is_empty() {
        return mail;
    }
    let uids: Vec<u32> = mail.iter().map(|m| m.uid).collect();
    let categories = db::categories::get_message_categories(conn, account_id, folder, &uids)
        .unwrap_or_default();
    mail.into_iter()
        .filter(|m| categories.get(&m.uid).map_or(true, |c| c == "primary"))
        .collect()
}

/// Called after sync detects new unread mail. Handles notifications + badge.
pub fn on_new_mail(app: &AppHandle, messages: &[NewMailInfo]) {
    if messages.is_empty() {
        return;
    }

    // Always update badge/tooltip regardless of notification debounce
    update_badge(app);

    // Skip notification if window is active (user sees it in-app)
    if is_window_active(app) {
        return;
    }

    // Debounce: skip if we notified recently
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let last = LAST_NOTIFIED.load(Ordering::Relaxed);
    if now.saturating_sub(last) < DEBOUNCE_SECS {
        return;
    }
    LAST_NOTIFIED.store(now, Ordering::Relaxed);

    // Build and send native macOS notifications with click-to-open support
    if messages.len() <= 3 {
        for msg in messages {
            let title = msg
                .from_name
                .as_deref()
                .or(msg.from_email.as_deref())
                .unwrap_or("New Message");
            let body = msg.subject.as_deref().unwrap_or("(no subject)");
            crate::notify_macos::show_notification(
                &msg.account_id,
                &msg.folder,
                msg.uid,
                title,
                body,
            );
        }
    } else {
        crate::notify_macos::show_summary_notification(messages.len());
    }
}

/// Returns true if the given account has notifications enabled.
/// Fails open (returns true) on any DB error so a transient lookup failure
/// never silently swallows legitimate notifications.
///
/// Uses `open_read_conn()` — same pattern as `get_total_unread` — so this is
/// safe to call from inside sync code holding the write mutex.
pub fn account_notify_enabled(app: &AppHandle, account_id: &str) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return true;
    };
    let conn = match state.open_read_conn() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("account_notify_enabled: failed to open read conn: {e}");
            return true;
        }
    };
    match db::accounts::get_by_id(&conn, account_id) {
        Ok(Some(acct)) => acct.notify_enabled,
        Ok(None) => true,
        Err(e) => {
            log::warn!("account_notify_enabled: lookup failed for {account_id}: {e}");
            true
        }
    }
}

/// Update tray tooltip with current unread count.
pub fn update_badge(app: &AppHandle) {
    let count = get_total_unread(app);

    // Update tray tooltip
    if let Some(tray) = app.tray_by_id("main-tray") {
        let tooltip = if count > 0 {
            format!("CXMail — {} unread", count)
        } else {
            "CXMail".to_string()
        };
        let _ = tray.set_tooltip(Some(&tooltip));
    }
}

/// Check if main window is visible and focused.
fn is_window_active(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false))
        .unwrap_or(false)
}

/// Query total unread inbox messages from DB.
///
/// Uses a fresh read-only connection so this call can never deadlock on the
/// write mutex — critical because it's called from `update_badge` which runs
/// inside `on_new_mail`, which is in turn called from `notify_new_mail` while
/// sync is processing headers.
fn get_total_unread(app: &AppHandle) -> u32 {
    let Some(state) = app.try_state::<AppState>() else {
        return 0;
    };
    match state.open_read_conn() {
        Ok(conn) => db::messages::count_total_inbox_unread(&conn).unwrap_or(0),
        Err(e) => {
            log::warn!("get_total_unread: failed to open read conn: {e}");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{params, Connection};

    fn mail(uid: u32) -> NewMailInfo {
        NewMailInfo {
            account_id: "a".into(),
            folder: "INBOX".into(),
            uid,
            from_name: None,
            from_email: None,
            subject: None,
        }
    }

    /// Social/updates/promotions/junk never pop a banner; primary and
    /// not-yet-categorized mail does. Pins the IDLE-path LinkedIn leak.
    #[test]
    fn only_primary_or_uncategorized_mail_notifies() {
        let conn = Connection::open_in_memory().unwrap();
        db::schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id,email,provider,imap_host,smtp_host)
             VALUES ('a','a@example.com','imap','imap.example.com','smtp.example.com')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO folders (account_id,name,folder_type) VALUES ('a','INBOX','inbox')",
            [],
        )
        .unwrap();
        for (uid, cat) in [
            (1, Some("primary")),
            (2, Some("social")),
            (3, Some("updates")),
            (4, Some("promotions")),
            (5, Some("junk")),
            (6, None),
        ] {
            conn.execute(
                "INSERT INTO messages (account_id,folder_name,uid,subject,date,is_read,category)
                 VALUES ('a','INBOX',?1,'s','2026-12-01T00:00:00+00:00',0,?2)",
                params![uid, cat],
            )
            .unwrap();
        }
        // uid 7 has no row at all (not yet stored): fails open.
        let kept: Vec<u32> = primary_only(&conn, "a", "INBOX", (1..=7).map(mail).collect())
            .into_iter()
            .map(|m| m.uid)
            .collect();
        assert_eq!(kept, vec![1, 6, 7]);
    }
}

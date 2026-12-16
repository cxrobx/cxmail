use crate::db;
use crate::error::AppError;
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
    /// "Open in Session" action needs the full `(account_id, folder, uid)`
    /// triple — `account_id` + `uid` alone cannot address a message.
    pub folder: String,
    pub uid: u32,
    pub from_name: Option<String>,
    pub from_email: Option<String>,
    pub subject: Option<String>,
}

// ─── Which categories notify ───────────────────────────────────────────
//
// A file in app data, like the menu bar preference: the backend reads it at
// arrival time with no window open. Missing or unreadable → Primary only.

const NOTIFY_CATEGORIES_FILE: &str = "notify-categories.json";

/// Every category a message can carry, in display order.
pub const ALL_CATEGORIES: [&str; 5] = ["primary", "updates", "social", "promotions", "junk"];

fn default_notify_categories() -> Vec<String> {
    vec!["primary".to_string()]
}

/// Validate, dedupe and order a category list. Unknown names are refused so
/// a typo can't silently mute everything.
pub fn normalize_notify_categories(input: &[String]) -> Result<Vec<String>, AppError> {
    if let Some(bad) = input.iter().find(|c| !ALL_CATEGORIES.contains(&c.as_str())) {
        return Err(AppError::General(format!("Unknown category: {bad}")));
    }
    Ok(ALL_CATEGORIES
        .iter()
        .filter(|c| input.iter().any(|i| i == *c))
        .map(|c| c.to_string())
        .collect())
}

pub fn read_notify_categories(app_dir: &std::path::Path) -> Vec<String> {
    let parsed = std::fs::read(app_dir.join(NOTIFY_CATEGORIES_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
        .and_then(|list| normalize_notify_categories(&list).ok());
    parsed.unwrap_or_else(default_notify_categories)
}

pub fn write_notify_categories(app_dir: &std::path::Path, list: &[String]) -> Result<(), AppError> {
    let pending = app_dir.join("notify-categories.json.tmp");
    let bytes = serde_json::to_vec(list).map_err(|e| AppError::Parse(e.to_string()))?;
    std::fs::write(&pending, bytes)?;
    std::fs::rename(pending, app_dir.join(NOTIFY_CATEGORIES_FILE))?;
    Ok(())
}

/// The categories the user wants banners for (Settings → Notifications).
pub fn notify_categories(app: &AppHandle) -> Vec<String> {
    match app.path().app_data_dir() {
        Ok(dir) => read_notify_categories(&dir),
        Err(_) => default_notify_categories(),
    }
}

/// Keep only the new mail that deserves a popup: messages whose category is
/// in `allowed` (Settings → Notifications; Primary only by default). Mail not
/// yet categorized reads as primary. Everything else still counts toward the
/// badge but never notifies.
///
/// The ONE place this decision is made — both the periodic sync
/// (`commands::messages::notify_new_mail`) and the real-time IDLE path
/// (`idle::mini_sync`) call it. The IDLE path used to skip it, so every
/// LinkedIn/newsletter arrival popped a banner.
///
/// Must run after `apply_header_batch`, which is what writes the category.
pub fn notifiable(
    conn: &rusqlite::Connection,
    account_id: &str,
    folder: &str,
    allowed: &[String],
    mail: Vec<NewMailInfo>,
) -> Vec<NewMailInfo> {
    if mail.is_empty() || allowed.is_empty() {
        return Vec::new();
    }
    let uids: Vec<u32> = mail.iter().map(|m| m.uid).collect();
    let categories = db::categories::get_message_categories(conn, account_id, folder, &uids)
        .unwrap_or_default();
    mail.into_iter()
        .filter(|m| {
            let cat = categories.get(&m.uid).map_or("primary", String::as_str);
            allowed.iter().any(|a| a == cat)
        })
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

    /// Only the chosen categories pop a banner; uncategorized mail reads as
    /// primary. Pins the IDLE-path LinkedIn leak.
    #[test]
    fn only_chosen_categories_notify() {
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
        let kept = |allowed: &[&str]| -> Vec<u32> {
            let allowed: Vec<String> = allowed.iter().map(|s| s.to_string()).collect();
            notifiable(&conn, "a", "INBOX", &allowed, (1..=7).map(mail).collect())
                .into_iter()
                .map(|m| m.uid)
                .collect()
        };
        assert_eq!(kept(&["primary"]), vec![1, 6, 7]);
        assert_eq!(kept(&["primary", "social"]), vec![1, 2, 6, 7]);
        assert_eq!(kept(&["updates"]), vec![3]);
        assert_eq!(kept(&[]), Vec::<u32>::new());
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    fn dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("cxmail-notify-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&d).unwrap();
        let _ = std::fs::remove_file(d.join(NOTIFY_CATEGORIES_FILE));
        d
    }

    #[test]
    fn missing_or_corrupt_file_means_primary_only() {
        let d = dir();
        assert_eq!(read_notify_categories(&d), vec!["primary"]);
        std::fs::write(d.join(NOTIFY_CATEGORIES_FILE), b"not json").unwrap();
        assert_eq!(read_notify_categories(&d), vec!["primary"]);
    }

    #[test]
    fn round_trips_in_display_order_and_allows_none() {
        let d = dir();
        let list = normalize_notify_categories(&["social".into(), "primary".into(), "social".into()]).unwrap();
        assert_eq!(list, vec!["primary", "social"]);
        write_notify_categories(&d, &list).unwrap();
        assert_eq!(read_notify_categories(&d), list);
        write_notify_categories(&d, &[]).unwrap();
        assert!(read_notify_categories(&d).is_empty());
    }

    #[test]
    fn unknown_category_is_refused() {
        assert!(normalize_notify_categories(&["primry".into()]).is_err());
    }
}

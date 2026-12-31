mod quickask;
pub mod account_share;
pub mod appearance_macos;
mod commands;
// Stays in the app crate rather than moving with `email/`: its six `crate::notify`
// calls are tauri/objc2-bound, and `lib.rs` is its only consumer.
#[cfg(target_os = "macos")]
pub mod dock_menu_macos;
pub mod glass_macos;
pub mod delivery;
mod delivery_cleanup;
pub mod draft_watch;
pub mod fetch_missing;
pub mod idle;
pub mod launchd;
pub mod notify;
pub mod notify_macos;
pub mod plugins;
pub mod spellcheck_macos;
pub mod tracker;
pub mod vibrancy_macos;

// These live in `cxmail-core`; re-exported at old paths so existing files keep resolving.
pub use cxmail_core::{error, keychain, secrets, LockExt};
pub use cxmail_db::db;
pub use cxmail_email::email;
pub use cxmail_mcp::mcp;
pub use cxmail_mcp::remote_send as mcp_remote_send;
pub use cxmail_mcp::remote_campaigns as mcp_remote_campaigns;
pub use cxmail_mcp::send_proposals as mcp_send_proposals;
/// CXMail Remote's chat bridge (`cxmail-mcp remote chat`).
pub use commands::chat::{run_remote_chat, ChatSeed};
pub use commands::intelligence::{answer_mail, proposed_reply};

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Listener, Manager};

/// The Tauri half of [`cxmail_core::EventSink`]; the only place that knows both Tauri events and
/// the connection.
struct TauriEvents(tauri::AppHandle);

impl cxmail_core::EventSink for TauriEvents {
    fn emit_json(&self, event: &str, payload: serde_json::Value) {
        let _ = tauri::Emitter::emit(&self.0, event, payload);
    }
}

/// Build an [`AppCtx`] from a handle. Returns `None` before `AppState` is
/// managed, which in practice means before setup finished.
pub fn app_ctx(app: &tauri::AppHandle) -> Option<cxmail_core::AppCtx> {
    let state = app.try_state::<AppState>()?;
    Some(cxmail_core::AppCtx::new(
        std::sync::Arc::new(TauriEvents(app.clone())),
        state.db.clone(),
    ))
}

pub struct AppState {
    /// `Arc` so a detached background task can hold the connection without an
    /// `AppHandle` — see `cxmail_core::AppCtx`. Every `state.db.safe_lock()`
    /// call site is unaffected; `Arc<Mutex<_>>` derefs to `Mutex<_>`.
    pub db: std::sync::Arc<Mutex<rusqlite::Connection>>,
    /// Database path used to open short-lived read-only connections on demand.
    /// This avoids serializing all UI reads through a single mutexed connection.
    pub db_path: PathBuf,
    /// Set while a `sync_all_inboxes` is running. Both the frontend-triggered
    /// IPC and the backend periodic safety-net sync check this to avoid
    /// racing each other. Use compare_exchange/swap for atomic claiming.
    pub sync_in_flight: AtomicBool,
    /// Last full `sync_all_inboxes`, so the backend safety-net runs only when the frontend's
    /// 5-minute sync has stopped,
    /// avoiding double syncs.
    pub last_sync_finished: Mutex<Option<std::time::Instant>>,
}

impl AppState {
    pub fn open_read_conn(&self) -> Result<rusqlite::Connection, crate::error::AppError> {
        open_mail_read_conn(&self.db_path)
    }
}

pub fn open_mail_read_conn(path: &std::path::Path) -> Result<rusqlite::Connection, crate::error::AppError> {
    let conn = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // Same reason as schema::initialize: keep sort spills off the SSD.
    conn.execute_batch("PRAGMA temp_store = MEMORY;")?;
    Ok(conn)
}

/// The safety-net sync stands down when any full sync finished this recently.
/// Just under its own 5-minute cadence, so a healthy frontend schedule always
/// covers it and a stalled one is picked up within one more tick.
const SAFETY_NET_FRESH: Duration = Duration::from_secs(280);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry, ()>::new("external-links")
                .on_navigation(|webview, url| {
                    let scheme = url.scheme();
                    // Allow Tauri internal and data URLs
                    if scheme == "tauri" || scheme == "about" || scheme == "data" || scheme == "blob" {
                        return true;
                    }
                    // Allow dev server
                    if url.host_str() == Some("localhost") {
                        return true;
                    }
                    // Handle mailto: in-app. Never shell out to `open`: as default handler it
                    // would bounce back to us.
                    if scheme == "mailto" {
                        let _ = webview.app_handle().emit("mailto-open", url.as_str());
                        return false;
                    }
                    // Other external URLs (http/https) open in the system browser.
                    if scheme == "http" || scheme == "https" {
                        let _ = std::process::Command::new("open").arg(url.as_str()).spawn();
                        return false;
                    }
                    true
                })
                .build(),
        )
        .on_window_event(|window, event| {
            // Cmd+W and red close button hide the window instead of quitting
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            quickask::publish_quickask_selection,
            commands::auth::start_oauth2,
            commands::auth::start_calendar_oauth,
            commands::auth::calendar_connection_status,
            commands::auth::add_icloud_account,
            commands::auth::add_imap_account,
            commands::auth::discover_mail_config,
            commands::account_share::account_share_status,
            commands::account_share::account_share_turn_on,
            commands::account_share::account_share_turn_off,
            commands::account_share::account_share_send,
            commands::accounts::list_accounts,
            commands::accounts::remove_account,
            commands::accounts::rename_account,
            commands::accounts::reorder_accounts,
            commands::accounts::set_account_group,
            commands::accounts::set_account_notify_enabled,
            commands::accounts::set_account_hidden_from_aggregates,
            commands::triage::get_triage_status,
            commands::intelligence::get_intelligence_status,
            commands::intelligence::set_intelligence_account,
            commands::intelligence::save_embedding_settings,
            commands::intelligence::test_embeddings,
            commands::intelligence::run_intelligence_pass,
            commands::intelligence::get_reply_suggestion,
            commands::intelligence::dismiss_reply_suggestion,
            commands::intelligence::answer_mail_search,
            commands::intelligence::index_message_documents,
            commands::triage::set_triage_mode,
            commands::triage::set_triage_model,
            commands::triage::set_triage_effort,
            commands::triage::set_account_triage_enabled,
            commands::triage::run_triage_pass_now,
            commands::accounts::set_account_track_opens_enabled,
            commands::folders::list_folders,
            commands::folders::sync_folders,
            commands::folders::create_folder,
            commands::folders::delete_folder,
            commands::folders::rename_folder,
            commands::messages::fetch_messages,
            commands::messages::fetch_message_body,
            commands::messages::get_cached_message_body,
            commands::messages::sync_folder,
            commands::flags::pending_flag_count,
            commands::flags::retry_pending_flags,
            commands::messages::mark_as_read,
            commands::messages::mark_as_unread,
            commands::messages::fetch_unified_inbox,
            commands::messages::sync_all_inboxes,
            commands::messages::force_full_sync,
            commands::messages::move_messages,
            commands::messages::chosen_messages,
            commands::messages::archive_messages,
            commands::messages::delete_messages,
            commands::messages::toggle_star,
            commands::messages::toggle_mute,
            commands::messages::toggle_pin,
            commands::messages::search_messages,
            commands::messages::ai_search_messages,
            commands::messages::search_with_filters,
            commands::messages::server_search,
            commands::messages::get_thread,
            commands::messages::get_thread_uids_in_folder,
            commands::messages::resolve_message_id_link,
            commands::messages::search_contacts,
            commands::correspondence::recent_correspondents,
            commands::correspondence::message_link,
            commands::correspondence::resolve_message_link,
            commands::compose::send_email,
            commands::compose::save_draft,
            commands::compose::resolve_draft_link,
            fetch_missing::fetch_missing_mail,
            commands::compose::edit_draft,
            draft_watch::draft_watch_start,
            draft_watch::draft_watch_stop,
            commands::attachments::download_attachment,
            commands::attachments::inspect_attachment,
            commands::attachments::attachment_history,
            commands::compose::fetch_outgoing_attachments,
            commands::compose::cancel_send,
            commands::snooze::snooze_message,
            commands::snooze::unsnooze_message,
            commands::snooze::list_snoozed_messages,
            commands::schedule::schedule_send,
            commands::schedule::list_scheduled,
            commands::schedule::save_conflict_copy,
            commands::schedule::outbox_summary,
            commands::schedule::find_sent_copy,
            commands::companion::list_companion_schedules,
            commands::companion::cancel_companion_schedule,
            commands::schedule::recover_send,
            commands::schedule::dismiss_delivery,
            commands::schedule::cancel_scheduled,
            commands::schedule::send_scheduled_now,
            commands::schedule::edit_scheduled,
            commands::schedule::list_send_proposals,
            commands::schedule::approve_send_proposal,
            commands::schedule::reject_send_proposal,
            commands::settings::list_identities,
            commands::settings::create_identity,
            commands::settings::update_identity,
            commands::settings::delete_identity,
            commands::settings::list_send_as,
            commands::settings::remove_send_as,
            commands::settings::reply_from_for_message,
            commands::settings::suggest_send_as,
            commands::settings::list_signatures,
            commands::settings::upsert_signature,
            commands::settings::delete_signature,
            commands::settings::set_signature_default,
            commands::settings::resolve_signature,
            commands::plugins::list_plugins,
            commands::plugins::reload_plugins,
            commands::plugins::run_plugin,
            commands::import::import_mbox,
            commands::import::spam_classify,
            commands::import::spam_train,
            commands::summarize::summarize_message,
            commands::summarize::get_ai_api_key,
            commands::summarize::save_ai_api_key,
            commands::inference::get_ai_provider_settings,
            commands::inference::save_ai_provider_settings,
            commands::inference::test_ai_provider,
            commands::inference::get_writer_settings,
            commands::inference::save_writer_model,
            commands::inference::list_writer_models,
            commands::zoom::zoom_connection_status,
            commands::zoom::save_zoom_credentials,
            commands::zoom::clear_zoom_credentials,
            commands::zoom::test_zoom_connection,
            commands::needs_you::list_needs_you,
            commands::needs_you::mark_needs_you,
            commands::needs_you::restore_needs_you_mark,
            commands::needs_you::needs_you_history,
            commands::needs_you::decide_needs_you_rule,
            commands::needs_you::dismiss_needs_you,
            commands::needs_you::dismiss_needs_you_group,
            commands::needs_you::restore_needs_you_group,
            commands::needs_you::track_personal_promise,
            commands::needs_you::restore_personal_promise,
            commands::nudges::list_nudges,
            commands::nudges::dismiss_nudge,
            commands::license::get_license_status,
            commands::license::refresh_license_status,
            commands::license::activate_license,
            commands::ai::ai_generate_reply,
            commands::ai::ai_rewrite_text,
            commands::ai::ai_adjust_tone,
            commands::ai::ai_proofread,
            commands::ai::ai_validate_draft,
            commands::ai::ai_smart_replies,
            commands::ai::ai_suggest_subject,
            commands::ai::ai_extract_voice_profile,
            commands::ai::ai_get_voice_profile_status,
            commands::ai::ai_log_reply_edit,
            commands::ai::ai_get_recipient_profile,
            commands::voice_controls::writing_voice,
            commands::ai::ai_refresh_recipient_profile,
            commands::ai::ai_generate_compose,
            commands::ai::ai_list_archetypes,
            commands::ai::ai_extract_archetypes,
            commands::ai::ai_recluster_archetypes,
            commands::ai::ai_rename_archetype,
            commands::ai::ai_delete_archetype,
            commands::ai::ai_get_insight_status,
            commands::ai::ai_learn_from_edits,
            commands::tracking::get_tracking_config,
            commands::tracking::set_tracking_config,
            commands::tracking::list_tracking_pixels,
            commands::tracking::get_tracking_pixel,
            commands::tracking::get_tracking_pixel_for_message,
            commands::tracking::sync_tracking_events,
            commands::tracking::test_tracker_connection,
            commands::categories::get_category_counts,
            commands::categories::set_message_category,
            commands::categories::set_messages_category,
            commands::followup::create_followup_reminder,
            commands::followup::cancel_followup_reminder,
            commands::followup::dismiss_followup_reminder,
            commands::followup::list_followup_reminders,
            commands::messages::reclassify_inbox_messages,
            commands::messages::unsubscribe,
            commands::messages::unsubscribe_sender,
            commands::messages::list_unsubscribed_senders,
            commands::messages::record_unsubscribed_sender,
            commands::messages::remove_unsubscribed_sender,
            commands::image_trust::trust_image_sender,
            commands::image_trust::untrust_image_sender,
            commands::image_trust::is_image_sender_trusted,
            commands::image_trust::list_trusted_image_senders,
            commands::image_trust::get_message_image_policy,
            commands::images::save_image_to_path,
            commands::images::copy_image_to_clipboard,
            commands::templates::list_templates,
            commands::templates::create_template,
            commands::templates::update_template,
            commands::templates::delete_template,
            commands::rules::list_mail_rules,
            commands::rules::personal_rules,
            commands::rules::preview_personal_rule,
            commands::rules::activate_personal_rule,
            commands::rules::dismiss_personal_rule,
            commands::rules::undo_personal_rule,
            commands::rules::create_mail_rule,
            commands::rules::update_mail_rule,
            commands::rules::delete_mail_rule,
            commands::compose::read_file_as_base64,
            commands::calendar::get_calendar_events,
            commands::calendar::rsvp_event,
            commands::calendar::list_upcoming_events,
            commands::calendar::list_calendar_events_in_range,
            commands::calendar::dismiss_calendar_event,
            commands::availability::calendar_busy_intervals,
            commands::calendar::list_google_calendars,
            commands::calendar::create_google_calendar_event,
            commands::calendar::update_google_calendar_event,
            commands::calendar::delete_google_calendar_event,
            commands::calendar::send_google_calendar_invites,
            commands::calendar::sync_google_calendar_now,
            commands::calendar::resolve_google_calendar_conflict,
            commands::campaign_host::get_campaign_host,
            commands::campaign_host::get_campaign_change,
            commands::campaign_host::approve_campaign_change,
            commands::campaigns::list_campaigns,
            commands::campaigns::get_campaign_detail,
            commands::campaigns::campaign_reply_context,
            commands::campaigns::stage_campaign_experiment,
            commands::campaigns::campaign_plan_file,
            commands::campaigns::record_campaign_outcome,
            commands::campaigns::get_campaign_sidebar_summary,
            commands::campaigns::preview_campaign,
            commands::campaigns::create_campaign,
            commands::campaigns::update_campaign,
            commands::campaigns::add_campaign_recipients,
            commands::campaigns::remove_campaign_recipients,
            commands::campaigns::approve_campaign,
            commands::campaigns::allow_held_campaign_email,
            commands::campaigns::open_campaign_email,
            commands::campaigns::save_campaign_email,
            commands::campaigns::discard_campaign_edit,
            commands::campaigns::leave_out_campaign_recipient,
            commands::campaigns::resume_campaign,
            commands::campaigns::pause_campaign,
            commands::campaigns::stop_campaign,
            commands::campaigns::delete_campaign,
            commands::campaigns::set_campaign_start_date,
            commands::campaigns::set_campaign_show_postal_address,
            commands::campaigns::set_account_campaign_sender,
            commands::campaigns::get_campaign_protected_sender_domains,
            commands::campaigns::set_campaign_protected_sender_domains,
            commands::campaigns::get_campaign_postal_address,
            commands::campaigns::set_campaign_postal_address,
            commands::campaigns::list_suppressions,
            commands::campaigns::add_suppression,
            commands::campaigns::remove_suppression,
            commands::inbox_groups::list_inbox_groups,
            commands::inbox_groups::create_inbox_group,
            commands::inbox_groups::update_inbox_group,
            commands::inbox_groups::delete_inbox_group,
            commands::inbox_groups::fetch_inbox_group_messages,
            commands::settings::install_background_sync,
            commands::settings::uninstall_background_sync,
            commands::settings::is_background_sync_installed,
            commands::settings::get_show_in_menu_bar,
            commands::settings::set_show_in_menu_bar,
            commands::settings::get_herdr_host,
            commands::settings::set_herdr_host,
            commands::settings::get_notify_categories,
            commands::settings::set_notify_categories,
            commands::settings::get_session_harness,
            commands::settings::set_session_harness,
            commands::agent_mode::get_agent_mode_config,
            commands::agent_mode::set_agent_mode_config,
            commands::agent_mode::list_agent_mode_runs,
            commands::agent_mode::open_agent_session_url,
            commands::claude_handoff::open_email_in_session,
            commands::claude_handoff::get_claude_prompt,
            commands::claude_handoff::get_email_id,
            commands::claude_repos::list_claude_repos,
            commands::claude_repos::set_claude_repo,
            commands::claude_repos::clear_claude_repo,
            commands::chat::chat_start,
            commands::chat::chat_send,
            commands::chat::chat_answer_permission,
            commands::chat::chat_interrupt,
            commands::chat::chat_stop,
            commands::chat::chat_continue_in_terminal,
            commands::system::set_as_default_mail_client,
            commands::system::is_default_mail_client,
            commands::system::log_client_error,
            commands::system::set_native_appearance,
            commands::glass::set_window_glass,
            commands::glass::set_blur_radius,
            commands::glass::get_reduce_transparency,
            commands::vault_look::fetch_vault_look,
        ])
        .setup(|app| {
            quickask::start(app.handle().clone());
            // Log in release too, or prod bugs are invisible. `.targets()` replaces the defaults
            // to avoid double-writing.
            let targets: Vec<tauri_plugin_log::Target> = if cfg!(debug_assertions) {
                vec![
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: None,
                    }),
                ]
            } else {
                vec![tauri_plugin_log::Target::new(
                    tauri_plugin_log::TargetKind::LogDir { file_name: None },
                )]
            };
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(log::LevelFilter::Info)
                    .max_file_size(5_000_000) // 5 MB per file
                    .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(3))
                    .targets(targets)
                    .build(),
            )?;

            // Initialize database
            let app_dir = app
                .path()
                .app_data_dir()
                .expect("failed to get app data dir");
            fs::create_dir_all(&app_dir)?;

            let db_path = app_dir.join("cxmail.db");
            let conn = rusqlite::Connection::open(&db_path)?;
            // Retry for up to 5s if another process holds a write lock
            conn.busy_timeout(std::time::Duration::from_secs(5))?;
            db::schema::initialize(&conn)?;
            db::tracking::migrate_legacy_api_key(&conn)?;

            // One-time, idempotent credential migration to Keychain, signed bundle only. The file
            // store is kept for unsigned
            // tools like cxmail-mcp.
            if let Err(e) = crate::keychain::migrate_file_store_to_keychain() {
                log::warn!("credential store migration skipped: {e}");
            }

            // One-time Keychain ACL repair so helper and cxmail-mcp read without prompts; must run
            // in the signed app (gotcha #31).
            if let Err(e) = crate::keychain::repair_keychain_acls() {
                log::warn!("keychain ACL repair skipped: {e}");
            }

            log::info!("Database initialized at {:?}", db_path);

            // Pin native chrome to the UI; `.setup()` is the main thread, as AppKit requires. Dark
            // is only the boot default;
            // the frontend corrects it with `set_native_appearance`.
            appearance_macos::set_appearance(Some(true));
            #[cfg(target_os = "macos")]
            dock_menu_macos::install(app.handle());

            // Boot OPAQUE and let the frontend enable glass after paint (`startGlass`), or bare
            // wallpaper shows (gotcha #59).
            // Colour is dark `--bg-primary`; `glass.test.ts` pins it against `globals.css`.
            #[cfg(target_os = "macos")]
            glass_macos::with_main(&app.handle().clone(), |window| {
                glass_macos::set_launch_background(window, 28, 26, 23);
            });

            // A raw CGS blur ignores Reduce Transparency, so watch for it (block leaked, see
            // `glass_macos`).
            #[cfg(target_os = "macos")]
            glass_macos::install_accessibility_observer(&app.handle().clone());

            // Anchor the IMAP uptime clock and stamp a launch marker.
            //
            // Both exist for the sync-timeout investigation (gotcha #45): the
            // log had no unambiguous "the app started here" line, so failure
            // rate could not be plotted against uptime — which is the whole
            // test that separates a session leak (rate climbs with uptime,
            // resets on relaunch) from a bad network (rate is flat). Without
            // the explicit call the clock would start at the first IMAP
            // connection instead, hiding exactly the early-uptime interval the
            // comparison needs.
            crate::email::imap::note_process_start();
            log::info!(
                "CXMail launched: version={} pid={}",
                env!("CARGO_PKG_VERSION"),
                std::process::id()
            );

            // Initialize plugin manager
            let plugins_dir = dirs::config_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join("cxmail")
                .join("plugins");
            let mut plugin_manager = plugins::manager::PluginManager::new(plugins_dir);
            plugin_manager.discover();

            app.manage(commands::plugins::PluginState {
                manager: Mutex::new(plugin_manager),
            });

            // FTS5 integrity net for drift or corruption (triggers normally maintain it); it must
            // never panic and brick
            // launch.
            db::search::verify_or_rebuild(&conn);

            // Reclaim disk from the abandoned Tantivy index directories.
            for dir in ["search_index", "search_index_v2"] {
                let p = app_dir.join(dir);
                if p.exists() {
                    match fs::remove_dir_all(&p) {
                        Ok(()) => log::info!("Removed obsolete Tantivy index dir {:?}", p),
                        Err(e) => log::warn!("Failed to remove obsolete index dir {:?}: {e}", p),
                    }
                }
            }

            app.manage(AppState {
                db: std::sync::Arc::new(Mutex::new(conn)),
                db_path: db_path.clone(),
                sync_in_flight: AtomicBool::new(false),
                last_sync_finished: Mutex::new(None),
            });

            // Invite approvals don't expire, and a pending one blocks `request_invite_approval`
            // for its event, so clear those
            // older than a day.
            {
                let state = app.state::<AppState>();
                let conn = state.db.safe_lock();
                match db::gcal::sweep_stale_invite_approvals(&conn, 24) {
                    Ok(0) => {}
                    Ok(count) => {
                        log::info!("Cleared {count} stale calendar invite approval(s)")
                    }
                    Err(error) => log::warn!("Invite approval sweep failed: {error}"),
                }
            }

            // Heal messages stored before classification moved into the insert.
            //
            // `classify_headers` used to be called by hand after
            // `apply_header_batch`, and only the app's full-sync path did it —
            // `idle.rs` and `bin/helper.rs` insert through the same function and
            // did not. Since the helper is a KeepAlive LaunchAgent that runs
            // whether or not the app is open, most arriving mail was stored with
            // `category = NULL`, which `COALESCE(category, 'primary')` renders as
            // Primary: 11,943 inbox messages on the live mailbox, 58.6% of the
            // last 45 days. New mail can no longer land that way; this clears
            // what already did.
            //
            // Scoped to `category IS NULL`, so it is idempotent by construction
            // — after one pass it matches nothing — and it never revisits a
            // category a rule or the user decided. Spawned rather than awaited:
            // it is a one-time backfill over thousands of rows and must not hold
            // the window's startup, and it takes the DB lock in the same small
            // scopes the button does (gotcha #11).
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    match commands::messages::reclassify_impl(&state, true).await {
                        Ok(r) if r.total == 0 => {}
                        Ok(r) => log::info!(
                            "Category backfill: {} unclassified message(s), {} updated",
                            r.total,
                            r.changed
                        ),
                        Err(e) => log::warn!("Category backfill failed: {e}"),
                    }
                });
            }

            // Approval responses originate in McpApprovalModal and are written
            // to the shared DB so the standalone MCP process can observe the
            // decision without exposing a network listener.
            {
                let approval_handle = app.handle().clone();
                app.listen("mcp-approval-response", move |event| {
                    let Ok(payload) =
                        serde_json::from_str::<serde_json::Value>(event.payload())
                    else {
                        log::warn!("Ignoring malformed MCP approval response");
                        return;
                    };
                    let Some(id) = payload["id"].as_str() else {
                        return;
                    };
                    let approved = payload["decision"].as_str() == Some("approved");
                    let Some(state) = approval_handle.try_state::<AppState>() else {
                        return;
                    };
                    // Scope the guard: the delivery task spawned below locks the
                    // same mutex, and holding it across the spawn would park that
                    // task on a lock this closure still owns (gotcha #11).
                    let flipped = {
                        let conn = state.db.safe_lock();
                        match db::gcal::respond_to_invite_approval(&conn, id, approved) {
                            Ok(flipped) => flipped,
                            Err(error) => {
                                log::warn!("Failed to persist MCP approval response: {error}");
                                return;
                            }
                        }
                    };
                    // The decision is made; withdraw the banner so a live Approve
                    // button can't answer an approval that no longer exists.
                    #[cfg(not(debug_assertions))]
                    notify_macos::clear_approval_notification(id);

                    // `flipped == false` means no pending approval matched — a
                    // double-click, or a decision the staleness sweep already
                    // cleared. Nothing to deliver, and not worth alarming about.
                    if !approved || !flipped {
                        return;
                    }
                    // The MCP no longer waits for this decision, so approving is
                    // what actually notifies attendees. Do it here, off the event
                    // callback, so a Google round trip can't stall the UI.
                    let delivery_handle = approval_handle.clone();
                    let approval_id = id.to_string();
                    // Use the `state` already proven above; a second lookup would add an
                    // unreachable failure branch.
                    let ctx = cxmail_core::AppCtx::new(
                        std::sync::Arc::new(TauriEvents(delivery_handle.clone())),
                        state.db.clone(),
                    );
                    tauri::async_runtime::spawn(async move {
                        match email::gcal_invite::deliver_approved_invite(&ctx, &approval_id)
                            .await
                        {
                            Ok(email::gcal_invite::DeliveryOutcome::Sent(recipients)) => {
                                log::info!(
                                    "Calendar invites delivered to {} recipient(s)",
                                    recipients.len()
                                );
                            }
                            Ok(email::gcal_invite::DeliveryOutcome::NothingToDo) => {
                                log::info!(
                                    "Calendar approval {approval_id} had nothing to deliver"
                                );
                            }
                            Err(error) => {
                                // The user pressed Approve and is entitled to know
                                // it did not go out — silence here would recreate
                                // the failure mode this whole change removes.
                                log::warn!("Calendar invite delivery failed: {error}");
                                let _ = delivery_handle.emit(
                                    "calendar-invites-failed",
                                    serde_json::json!({ "error": error.to_string() }),
                                );
                            }
                        }
                    });
                });
            }

            // Skip notifications in debug builds: unsigned apps can get an uncatchable NSException
            // from
            // UNUserNotificationCenter that hard-crashes.
            #[cfg(not(debug_assertions))]
            match objc2::exception::catch(std::panic::AssertUnwindSafe(|| {
                notify_macos::init(app.handle());
            })) {
                Ok(()) => {}
                Err(e) => {
                    log::warn!(
                        "notify_macos::init threw ObjC exception — native notifications disabled: {:?}",
                        e
                    );
                }
            }

            // Enable native continuous spell checking (red squiggles) in the
            // WKWebView — the HTML `spellcheck` attribute alone doesn't turn it
            // on. Runs in debug + release; safe via respondsToSelector guard.
            spellcheck_macos::enable(app.handle());

            // Write lock file so the background daemon knows the main app is running
            let lock_path = app_dir.join("app.lock");
            fs::write(&lock_path, std::process::id().to_string())?;

            // Build system tray icon
            let tray_menu = MenuBuilder::new(app)
                .text("open", "Open CXMail")
                .text("check", "Check for New Mail")
                .text("set-default-mail", "Set as Default Email Client")
                .separator()
                .text("quit", "Quit CXMail")
                .build()?;

            let icon_bytes = include_bytes!("../icons/tray-icon.png");
            let tray = TrayIconBuilder::with_id("main-tray")
                .icon(Image::from_bytes(icon_bytes)?)
                .icon_as_template(true)
                .tooltip("CXMail")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    match event.id().as_ref() {
                        "open" => {
                            if let Some(window) = app.get_webview_window("main") {
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                        "check" => {
                            let _ = app.emit("check-mail", serde_json::json!({}));
                        }
                        "set-default-mail" => {
                            let ok = commands::system::set_default_native();
                            log::info!("Tray: set default mail client → {ok}");
                        }
                        "quit" => {
                            app.exit(0);
                        }
                        _ => {}
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;

            let show_in_menu_bar = commands::settings::read_show_in_menu_bar(&app_dir)
                .unwrap_or_else(|e| {
                    log::warn!("Could not load menu bar preference: {e}");
                    true
                });
            tray.set_visible(show_in_menu_bar)?;

            // Auto-install background sync LaunchAgent on first production launch
            if !cfg!(debug_assertions) && !launchd::is_installed() {
                if let Err(e) = launchd::install_launch_agent() {
                    log::warn!("Failed to auto-install background sync: {}", e);
                }
            }

            // Start IMAP IDLE watchers for real-time new mail notifications
            let idle_shutdown = idle::start_idle_watchers(app.handle().clone());

            // MCP to app live bridge: `cxmail-mcp` writes a JSON Envelope to a Unix socket per
            // mutation, re-emitted as
            // "mcp-activity". See `mcp/bridge.rs`.
            {
                let socket = mcp::bridge::socket_path();
                // Clear any stale socket from a previous (crashed) run before binding.
                let _ = fs::remove_file(&socket);
                let bridge_handle = app.handle().clone();
                // CRITICAL: `UnixListener::bind` registers the socket fd with the
                // Tokio reactor, so it MUST run inside the runtime. `.setup()`
                // executes on the main thread OUTSIDE any runtime — binding here
                // synchronously panics ("there is no reactor running"), and because
                // setup runs inside the ObjC `did_finish_launching` callback that
                // panic can't unwind and aborts the whole app. So do the bind (and
                // the accept loop) inside the spawned task, which runs on Tauri's
                // Tokio runtime.
                tauri::async_runtime::spawn(async move {
                    let listener = match tokio::net::UnixListener::bind(&socket) {
                        Ok(l) => {
                            log::info!("MCP live bridge listening at {:?}", socket);
                            l
                        }
                        Err(e) => {
                            // EADDRINUSE → another app instance owns the socket
                            // (gotcha #12). The app still runs fine, just without
                            // the live bridge — bind failure is non-fatal by design.
                            log::warn!(
                                "MCP live bridge bind {:?} failed (another instance?): {e}",
                                socket
                            );
                            return;
                        }
                    };
                    loop {
                        match listener.accept().await {
                            Ok((mut stream, _addr)) => {
                                let conn_handle = bridge_handle.clone();
                                tauri::async_runtime::spawn(async move {
                                    use tokio::io::AsyncReadExt;
                                    let mut buf = Vec::new();
                                    if let Err(e) = stream.read_to_end(&mut buf).await {
                                        log::debug!("MCP bridge: read failed: {e}");
                                        return;
                                    }
                                    // serde_json tolerates the trailing newline as whitespace.
                                    match serde_json::from_slice::<mcp::bridge::Envelope>(&buf) {
                                        // A question, not a hint: sync, then answer
                                        // on this same connection.
                                        Ok(env) if env.kind == mcp::bridge::FETCH_MISSING => {
                                            use tokio::io::AsyncWriteExt;
                                            let request = env.fetch.unwrap_or_default();
                                            let outcome =
                                                match fetch_missing::fetch(&conn_handle, &request).await {
                                                    Ok(outcome) => outcome,
                                                    Err(e) => {
                                                        log::warn!("MCP bridge: fetch refused: {e}");
                                                        Default::default()
                                                    }
                                                };
                                            let reply = serde_json::to_vec(&outcome).unwrap_or_default();
                                            if let Err(e) = stream.write_all(&reply).await {
                                                log::debug!("MCP bridge: fetch answer not read: {e}");
                                            }
                                        }
                                        Ok(env) => {
                                            log::info!(
                                                "MCP bridge: received {} (tool={:?}, account={}, folder={}, uid={}, old_uid={:?}) → emitting mcp-activity",
                                                env.kind, env.tool, env.account_id, env.folder, env.uid, env.old_uid
                                            );
                                            if let Err(e) = conn_handle.emit("mcp-activity", &env) {
                                                log::warn!("MCP bridge: emit failed: {e}");
                                            }
                                            // The local MCP's draft writes are this Mac's own:
                                            // the Drafts watcher must not announce them again
                                            // as an edit from another device (T666).
                                            if env.kind.starts_with("draft-") {
                                                draft_watch::note_own_revision(
                                                    &env.account_id,
                                                    &env.folder,
                                                    env.uid,
                                                );
                                            }
                                            if env.kind == "calendar-approval-request" {
                                                if let Some(approval_id) = env.approval_id.as_deref()
                                                {
                                                    let (event, zoom_join_url) = {
                                                        let Some(state) =
                                                            conn_handle.try_state::<AppState>()
                                                        else {
                                                            return;
                                                        };
                                                        let conn = state.db.safe_lock();
                                                        (
                                                            db::gcal::get_event(
                                                                &conn,
                                                                i64::from(env.uid),
                                                            )
                                                            .ok()
                                                            .flatten(),
                                                            db::zoom::get_by_local_event(
                                                                &conn,
                                                                i64::from(env.uid),
                                                            )
                                                            .ok()
                                                            .flatten()
                                                            .and_then(|link| link.join_url),
                                                        )
                                                    };
                                                    if let Some(event) = event {
                                                        let attendees = event
                                                            .attendees_json
                                                            .as_deref()
                                                            .and_then(|json| {
                                                                serde_json::from_str::<
                                                                    Vec<email::gcal::EventAttendee>,
                                                                >(json)
                                                                .ok()
                                                            })
                                                            .unwrap_or_default()
                                                            .into_iter()
                                                            .filter_map(|attendee| attendee.email)
                                                            .collect::<Vec<_>>()
                                                            .join(", ");
                                                        let request = serde_json::json!({
                                                            "id": approval_id,
                                                            "action": "send calendar invites",
                                                            "description": "Claude created or updated this event without notifying attendees. Review every recipient before approving delivery.",
                                                            "details": {
                                                                "Event": event.summary.unwrap_or_else(|| "Event".to_string()),
                                                                "Starts": email::gcal_invite::format_event_start(&event.dtstart),
                                                                "Attendees": attendees,
                                                                // Zoom first: `hangout_link` is NULL there, and the
                                                                // join link must be shown as part of what is
                                                                // approved.
                                                                "Conferencing": zoom_join_url
                                                                    .map(|url| format!("Zoom — {url}"))
                                                                    .or_else(|| event
                                                                        .hangout_link
                                                                        .map(|url| format!("Google Meet — {url}")))
                                                                    .unwrap_or_else(|| "None".to_string())
                                                            }
                                                        });
                                                        if let Err(error) = conn_handle
                                                            .emit("mcp-approval-request", &request)
                                                        {
                                                            log::warn!(
                                                                "Failed to show calendar approval: {error}"
                                                            );
                                                        }
                                                        // Bounce the dock icon: a backgrounded app shows the
                                                        // approval card to nobody, and this survives Focus
                                                        // modes.
                                                        if let Some(window) =
                                                            conn_handle.get_webview_window("main")
                                                        {
                                                            let _ = window.request_user_attention(
                                                                Some(tauri::UserAttentionType::Critical),
                                                            );
                                                        }
                                                        // …and a notification with Approve/Deny, so
                                                        // the decision can be made without leaving
                                                        // whatever the user is actually doing.
                                                        #[cfg(not(debug_assertions))]
                                                        {
                                                            let summary = request["details"]["Event"]
                                                                .as_str()
                                                                .unwrap_or("Calendar event");
                                                            let recipients = request["details"]
                                                                ["Attendees"]
                                                                .as_str()
                                                                .unwrap_or("attendees");
                                                            notify_macos::show_approval_notification(
                                                                approval_id,
                                                                "Send calendar invites?",
                                                                &format!("{summary} → {recipients}"),
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            log::debug!("MCP bridge: parse failed: {e}");
                                        }
                                    }
                                });
                            }
                            Err(e) => {
                                log::warn!("MCP bridge: accept error: {e}");
                                // Brief backoff to avoid a hot loop on a broken listener.
                                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                            }
                        }
                    }
                });
            }

            tauri::async_runtime::spawn(account_share::run(app.handle().clone()));

            // Spawn background scheduler for snooze wake-ups and scheduled sends
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
                let mut tick_count: u64 = 0;
                loop {
                    interval.tick().await;
                    tick_count += 1;

                    let Some(state) = app_handle.try_state::<AppState>() else {
                        continue;
                    };

                    if db::pending_flags::count(&state.db.safe_lock()).unwrap_or(0) > 0 {
                        commands::flags::kick(state.db.clone());
                    }
                    // 1. Process due snooze wake-ups
                    let due_snoozes = {
                        let conn = state.db.safe_lock();
                        db::snoozed::list_due(&conn).unwrap_or_default()
                    };
                    if !due_snoozes.is_empty() {
                        let count = due_snoozes.len();
                        {
                            let conn = state.db.safe_lock();
                            for snooze in &due_snoozes {
                                if let Err(e) = db::snoozed::delete(&conn, snooze.id) {
                                    log::error!("Failed to delete snoozed message {}: {e}", snooze.id);
                                }
                            }
                        }
                        log::info!("{} snoozed message(s) woke up", count);
                        if let Err(e) = app_handle.emit("snooze-wakeup", count) {
                            log::error!("Failed to emit snooze-wakeup event: {e}");
                        }
                    }

                    // AI triage pass: returns at once in `off` (default); `shadow` records only;
                    // `on` feeds Needs You.
                    // Every fourth tick to keep request rate a trickle. DB lock never held across
                    // HTTP (gotcha #11).
                    if tick_count % 4 == 0 {
                        commands::intelligence::spawn_background_pass(app_handle.clone());
                        if let Err(e) = commands::triage::run_pass(&state).await {
                            log::warn!("triage pass failed: {e}");
                        }
                    }

                    // 2. Process due scheduled sends
                    let due_sends = {
                        let conn = state.db.safe_lock();
                        match db::scheduled::list_due(&conn) {
                            Ok(rows) => {
                                // The phone can distinguish a reachable Remote
                                // service from an active desktop sender.
                                let _ = std::fs::write(state.db_path.with_extension("db.active"), []);
                                rows
                            }
                            Err(_) => {
                                log::warn!("Could not check scheduled mail");
                                Vec::new()
                            }
                        }
                    };
                    for scheduled in &due_sends {
                        if let Err(e) = delivery::deliver_scheduled(&state.db, scheduled, true).await {
                            log::error!("Scheduled email {} failed: {e}", scheduled.id);
                        }
                    }
                    if !due_sends.is_empty() {
                        if let Err(e) = app_handle.emit("scheduled-send-processed", due_sends.len()) {
                            log::error!("Failed to emit scheduled-send-processed event: {e}");
                        }
                    }

                    // 3. Process follow-up reminders
                    // First, proactively auto-cancel any pending reminders that already got replies
                    {
                        let conn = state.db.safe_lock();
                        let cancelled = db::followup::auto_cancel_replied(&conn).unwrap_or(0);
                        if cancelled > 0 {
                            log::info!("{} follow-up reminder(s) auto-cancelled (reply received)", cancelled);
                        }
                    }

                    // Then, fire any due reminders that still have no reply
                    let due_followups = {
                        let conn = state.db.safe_lock();
                        db::followup::list_due(&conn).unwrap_or_default()
                    };
                    let mut fired_subjects: Vec<serde_json::Value> = Vec::new();
                    for reminder in &due_followups {
                        match db::followup::fire_if_pending(&state.db.safe_lock(), reminder.id) {
                            Ok(true) => fired_subjects.push(serde_json::json!({
                                "id": reminder.id,
                                "to_email": reminder.to_email,
                                "subject": reminder.subject,
                                "promise": reminder.sent_message_id.starts_with("cxmail:promise:"),
                            })),
                            Ok(false) => (),
                            Err(e) => log::error!("Could not claim due reminder: {e}"),
                        }
                    }
                    if !fired_subjects.is_empty() {
                        log::info!("{} follow-up reminder(s) fired", fired_subjects.len());
                        if let Err(e) = app_handle.emit("followup-reminder-fired", &fired_subjects) {
                            log::error!("Failed to emit followup-reminder-fired event: {e}");
                        }
                    }

                    // 4. Campaign runner tick (fallback when desktop is open; safe concurrently
                    // with the always-on `cxmail-mcp --http` LaunchAgent via BEGIN IMMEDIATE).
                    let campaign_handle = app_handle.clone();
                    let campaign_db_path = state.db_path.clone();
                    tauri::async_runtime::spawn(async move {
                        match email::campaign_runner::run_tick_on_db_path(
                            &campaign_db_path,
                            &email::campaign_runner::LiveSmtpTransport,
                        )
                        .await
                        {
                            Ok(report) => {
                                let changed = report.reaped_stale > 0
                                    || report.replies_detected > 0
                                    || report.bounces_detected > 0
                                    || report.unsubscribes_detected > 0
                                    || report.sent_message_id.is_some()
                                    || !report.notifications.is_empty();
                                if changed {
                                    let _ = campaign_handle.emit("campaigns-changed", ());
                                }
                                for note in &report.notifications {
                                    crate::mcp_remote_campaigns::post_macos_notification(
                                        &note.title,
                                        &note.body,
                                    );
                                }
                            }
                            Err(e) => {
                                log::warn!("Campaign runner tick failed: {e}");
                            }
                        }
                    });

                    // Push Calendar changes every 30-second tick, pull every fourth tick; push
                    // first so Google's version is authoritative.
                    // Accounts without a Calendar grant are skipped without touching mail tokens.
                    let calendar_handle = app_handle.clone();
                    let should_pull_calendar = tick_count % 4 == 0;
                    tauri::async_runtime::spawn(async move {
                        let Some(state) = calendar_handle.try_state::<AppState>() else {
                            return;
                        };
                        let result = if should_pull_calendar {
                            email::gcal_sync::sync_all(&state.db).await
                        } else {
                            email::gcal_sync::push_all(&state.db).await
                        };
                        if let Err(error) = result {
                            log::warn!("Google Calendar background sync failed: {error}");
                        } else if should_pull_calendar {
                            if let Err(error) =
                                calendar_handle.emit("calendar-sync-complete", ())
                            {
                                log::debug!("Failed to emit calendar-sync-complete: {error}");
                            }
                        }

                        // Reap Zoom tombstones every tick — one indexed SELECT
                        // that is almost always empty, and it is what finishes a
                        // delete interrupted by a crash or a revoked credential.
                        if let Err(error) =
                            email::zoom_sync::flush_pending_deletes(&state.db).await
                        {
                            log::warn!("Zoom delete reaper failed: {error}");
                        }
                        // Reconcile AFTER `sync_all`, so reschedules made in Google's web UI are
                        // seen against a fresh mirror and reach
                        // Zoom.
                        if should_pull_calendar {
                            if let Err(error) = email::zoom_sync::reconcile_all(&state.db).await {
                                log::warn!("Zoom reconcile failed: {error}");
                            }
                        }
                    });

                    // Sample the IMAP session ledger every 10 minutes (gotcha #45): flat counters
                    // before a failure are what clear a
                    // session leak.
                    if tick_count % 20 == 0 {
                        let rows = crate::email::imap::ledger_snapshot();
                        if !rows.is_empty() {
                            let detail = rows
                                .iter()
                                .map(|(email, l)| {
                                    format!(
                                        "{}={}o/{}c/{}d/{}a/{}susp/{}unacct",
                                        email,
                                        l.opened,
                                        l.closed_clean,
                                        l.dropped,
                                        l.abandoned,
                                        l.slot_suspect(),
                                        l.unaccounted()
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            log::info!(
                                "imap ledger [uptime={}s] {}",
                                crate::email::imap::uptime_secs(),
                                detail
                            );
                        }
                    }

                    // 4. Periodic database maintenance
                    // Every 6 hours (720 ticks × 30s): purge cached bodies older than 90 days
                    if tick_count % 720 == 0 {
                        let conn = state.db.safe_lock();
                        match db::messages::purge_old_bodies(&conn, 90) {
                            Ok(0) => {}
                            Ok(n) => log::info!("Purged {} old cached message bodies", n),
                            Err(e) => log::warn!("Body purge failed: {}", e),
                        }
                    }
                    // Daily optimize; VACUUM only at 10% or more free pages, since a full one
                    // rewrote ~850 MB to reclaim 4 MB.
                    if tick_count % 2880 == 0 {
                        let conn = state.db.safe_lock();
                        let pages: i64 = conn
                            .query_row("PRAGMA page_count", [], |r| r.get(0))
                            .unwrap_or(0);
                        let free: i64 = conn
                            .query_row("PRAGMA freelist_count", [], |r| r.get(0))
                            .unwrap_or(0);
                        let vacuum = pages > 0 && free * 10 >= pages;
                        let sql = if vacuum {
                            // FILE for the VACUUM's own copy, then back to MEMORY.
                            "PRAGMA temp_store = FILE; VACUUM; PRAGMA temp_store = MEMORY; PRAGMA optimize;"
                        } else {
                            "PRAGMA optimize;"
                        };
                        if let Err(e) = conn.execute_batch(sql) {
                            let _ = conn.execute_batch("PRAGMA temp_store = MEMORY;");
                            log::warn!("Database maintenance failed: {}", e);
                        } else {
                            log::info!(
                                "Database maintenance complete ({} of {} pages free, vacuum={})",
                                free,
                                pages,
                                vacuum
                            );
                        }
                    }

                    //    Backend safety-net sync: every 5 minutes (10 ticks × 30s), start a full
                    // 5. sync if nothing else has.
                    // It runs on a separate task so IMAP I/O doesn't delay the rest of this 30s
                    // tick.
                    if tick_count % 10 == 0 {
                        let app_for_sync = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let Some(state) = app_for_sync.try_state::<AppState>() else {
                                return;
                            };
                            let recent = state
                                .last_sync_finished
                                .safe_lock()
                                .is_some_and(|t| t.elapsed() < SAFETY_NET_FRESH);
                            if recent {
                                log::debug!("Backend safety-net sync: skipped, a sync finished recently");
                                return;
                            }
                            log::info!("Backend safety-net sync: starting");
                            match commands::messages::sync_all_inboxes_inner(
                                state.inner(),
                                &app_for_sync,
                            )
                            .await
                            {
                                Ok(result) => {
                                    log::info!(
                                        "Backend safety-net sync: done ({} new, {} updated)",
                                        result.new_count,
                                        result.updated_count
                                    );
                                }
                                Err(e) => {
                                    log::warn!("Backend safety-net sync: failed: {}", e);
                                }
                            }
                        });
                    }
                }
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            match event {
                tauri::RunEvent::Reopen { .. } => {
                    // Re-show window when dock icon is clicked
                    if let Some(window) = app_handle.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                tauri::RunEvent::Exit => {
                    // Delete lock file so background daemon can take over
                    if let Ok(app_dir) = app_handle.path().app_data_dir() {
                        let _ = fs::remove_file(app_dir.join("app.lock"));
                    }
                    // Best-effort: remove the MCP bridge socket. Harmless either
                    // way — a stale socket is cleared at the next bind.
                    let _ = fs::remove_file(mcp::bridge::socket_path());
                }
                _ => {}
            }
        });
}

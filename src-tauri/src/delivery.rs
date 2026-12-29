//! One SMTP boundary for the main window and the signed background helper.
//! Both may see the same job, but only the conditional SQLite claim can send it.
use crate::{
    db,
    email::{smtp, tracking},
    error::AppError,
    LockExt,
};

/// A bookkeeping error after acceptance is never a reason to offer a retry.
/// The surviving 'sending' row is ineligible for every delivery worker.
pub(crate) fn record_delivery(
    conn: &rusqlite::Connection,
    id: i64,
    result: &Result<String, AppError>,
) {
    let saved = match result {
        Ok(sent) => {
            // Gmail's API renames what it sends. The reminder must name the copy in Sent.
            if let Err(e) = db::scheduled::set_sent_message_id(conn, id, sent) {
                log::warn!("Could not save the sent Message-ID for Outbox item {id}: {e}");
            }
            db::scheduled::finish(conn, id, None)
        }
        Err(AppError::DeliveryUnconfirmed) => db::scheduled::uncertain(conn, id),
        Err(_) => db::scheduled::finish(
            conn,
            id,
            Some("Could not start delivery. Check the account and connection."),
        ),
    };
    if saved.is_err() {
        log::error!("Unable to save delivery outcome for Outbox item {id}");
    }
}

/// False means an edit, cancellation or another worker won the race.
/// A crash after claiming leaves a non-retryable record for reconciliation.
pub async fn deliver_scheduled(
    db: &std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>,
    row: &db::scheduled::ScheduledRow,
    require_due: bool,
) -> Result<bool, AppError> {
    if !db::scheduled::claim(&db.safe_lock(), row, require_due)? {
        return Ok(false);
    }
    let result = async {
        let mut email: smtp::OutgoingEmail = serde_json::from_str(&row.email_json)
            .map_err(|_| AppError::General("Invalid scheduled email data".into()))?;
        let account = db::accounts::get_by_id(&db.safe_lock(), &row.account_id)?
            .ok_or_else(|| AppError::NotFound("Account not found".into()))?;
        // Manual Send now previously used compose's current alias check.
        // The timer uses the identity frozen when the schedule was approved.
        if !require_due {
            let from = db::identities::resolve_for_account(
                &db.safe_lock(),
                &account.id,
                &account.email,
                account.display_name.as_deref(),
                Some(&email.from_email),
            )?;
            email.from_email = from.email;
            if from.display_name.is_some() {
                email.from_name = from.display_name;
            }
        }
        maybe_inject_tracking_pixel(db, &account, &mut email).await;
        #[derive(serde::Deserialize)]
        struct Delivery {
            delivery_message_id: Option<String>,
        }
        let delivery: Delivery = serde_json::from_str(&row.email_json)
            .map_err(|_| AppError::General("Invalid delivery record".into()))?;
        smtp::send_email_with_message_id(&account, &email, delivery.delivery_message_id.as_deref())
            .await
    }
    .await;
    record_delivery(&db.safe_lock(), row.id, &result);
    result?;
    crate::delivery_cleanup::after_send(db, row.id);
    log::info!("Scheduled email {} sent successfully", row.id);
    Ok(true)
}

/// Inject an open-tracking pixel when the per-message flag AND the account's
/// track_opens_enabled flag are set AND a tracker service_url is configured.
/// Infallible by design: tracking failures are logged, never abort a send.
/// Shared by the interactive send path and the scheduled-send worker.
pub(crate) async fn maybe_inject_tracking_pixel(
    db: &std::sync::Mutex<rusqlite::Connection>,
    account: &db::accounts::Account,
    email: &mut smtp::OutgoingEmail,
) {
    if !email.track_opens.unwrap_or(false) || !account.track_opens_enabled {
        return;
    }

    let (config, tracking_api_key) = {
        let conn = db.safe_lock();
        match (
            db::tracking::get_config(&conn),
            db::tracking::get_api_key(&conn),
        ) {
            (Ok(config), Ok(api_key)) => (config, api_key),
            (Err(e), _) | (_, Err(e)) => {
                log::error!("Failed to load tracking config, sending without pixel: {e}");
                return;
            }
        }
    };
    let Some(service_url) = config.service_url.as_deref() else {
        return;
    };

    let pixel_code = tracking::generate_pixel_code();
    email.html_body = tracking::inject_tracking_pixel(&email.html_body, service_url, &pixel_code);

    // Register pixel with remote tracker service
    if let Some(api_key) = &tracking_api_key {
        let client = reqwest::Client::new();
        let register_url = format!("{}/api/pixels", service_url.trim_end_matches('/'));
        if let Err(e) = client
            .post(&register_url)
            .timeout(std::time::Duration::from_secs(8))
            .bearer_auth(api_key)
            .json(&serde_json::json!({ "pixel_code": pixel_code }))
            .send()
            .await
        {
            log::error!("Failed to register tracking pixel with remote service: {e}");
        }
    }

    // Store pixel locally
    let to_email = email
        .to
        .first()
        .map(|r| r.email.clone())
        .unwrap_or_default();
    let pixel = db::tracking::TrackingPixel {
        id: None,
        pixel_code,
        account_id: account.id.clone(),
        message_id: None,
        to_email,
        subject: Some(email.subject.clone()),
        open_count: 0,
        first_open_at: None,
        last_open_at: None,
        created_at: String::new(),
    };
    let conn = db.safe_lock();
    if let Err(e) = db::tracking::insert_pixel(&conn, &pixel) {
        log::error!("Failed to store tracking pixel locally: {e}");
    }
}

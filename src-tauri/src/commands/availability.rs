//! Live availability checks return intervals only. No event titles, guests,
//! descriptions or conferencing URLs cross the command boundary.
use super::calendar::account_and_client;
use crate::email::gcal::{GcalEvent, ListQuery};
use crate::{db, error::AppError, AppState, LockExt};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::Serialize;
use tauri::State;

#[derive(Serialize, Debug)]
pub struct BusyInterval {
    start: i64,
    end: i64,
}

fn interval(event: &GcalEvent, zone: Option<&str>) -> Result<Option<BusyInterval>, AppError> {
    if event.status.as_deref() == Some("cancelled")
        || event.transparency.as_deref() == Some("transparent")
        || event
            .attendees
            .iter()
            .flatten()
            .any(|a| a.self_attendee && a.response_status.as_deref() == Some("declined"))
    {
        return Ok(None);
    }
    let timestamp = |value: &crate::email::gcal::EventDateTime| -> Option<i64> {
        if let Some(dt) = &value.date_time {
            return DateTime::parse_from_rfc3339(dt)
                .ok()
                .map(|d| d.timestamp_millis());
        }
        let day = NaiveDate::parse_from_str(value.date.as_deref()?, "%Y-%m-%d").ok()?;
        let zone: chrono_tz::Tz = value.time_zone.as_deref().or(zone)?.parse().ok()?;
        Some(
            zone.from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
                .single()?
                .timestamp_millis(),
        )
    };
    match (
        timestamp(&event.start),
        event.end.as_ref().and_then(timestamp),
    ) {
        (Some(start), Some(end)) if start < end => Ok(Some(BusyInterval { start, end })),
        _ => Err(AppError::General(
            "A calendar event has an unknown time. Check your calendar.".into(),
        )),
    }
}

#[tauri::command]
pub async fn calendar_busy_intervals(
    state: State<'_, AppState>,
    account_id: String,
    calendars: Vec<String>,
    start: String,
    end: String,
) -> Result<Vec<BusyInterval>, AppError> {
    let invalid = || AppError::General("Choose a date and at least one calendar.".into());
    let from = DateTime::parse_from_rfc3339(&start).map_err(|_| invalid())?;
    let until = DateTime::parse_from_rfc3339(&end).map_err(|_| invalid())?;
    if from >= until
        || until - from > chrono::Duration::hours(26)
        || until < Utc::now()
        || calendars.is_empty()
        || calendars.len() > 20
    {
        return Err(invalid());
    }
    let known = db::gcal::list_calendars(&state.db.safe_lock(), &account_id)?;
    let (_, client) = account_and_client(&state, &account_id).await?;
    let mut result = Vec::new();
    for id in calendars {
        let calendar = known
            .iter()
            .find(|row| row.gcal_calendar_id == id)
            .ok_or_else(invalid)?;
        let mut token = None;
        for _ in 0..10 {
            let page = client
                .list_events(
                    &id,
                    ListQuery {
                        time_min: Some(start.clone()),
                        time_max: Some(end.clone()),
                        page_token: token.take(),
                        single_events: true,
                        max_results: Some(250),
                        ..Default::default()
                    },
                )
                .await?;
            for event in &page.items {
                if let Some(span) = interval(event, calendar.time_zone.as_deref())? {
                    result.push(span);
                }
            }
            token = page.next_page_token;
            if token.is_none() {
                break;
            }
        }
        if token.is_some() {
            return Err(AppError::General(
                "Calendar results were incomplete.".into(),
            ));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_day_uses_calendar_zone_and_exclusive_end() {
        let mut event: GcalEvent =
            serde_json::from_str(r#"{"start":{"date":"2026-03-08"},"end":{"date":"2026-03-09"}}"#)
                .unwrap();
        assert!(interval(&event, None).is_err());
        let busy = interval(&event, Some("America/New_York")).unwrap().unwrap();
        assert_eq!(busy.end - busy.start, 23 * 3600000);
        event.transparency = Some("transparent".into());
        assert!(interval(&event, None).unwrap().is_none());
    }
}

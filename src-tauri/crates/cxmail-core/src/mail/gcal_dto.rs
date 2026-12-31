//! Google Calendar wire types, serde shapes only; `GcalClient` and reqwest code stay in
//! `email::gcal`, which
//! re-exports these. They live here because `db::gcal` and `db::zoom` persist them, and a DB
//! dependency
//! on the email crate made `db` and `email` mutually dependent.

use serde::{Deserialize, Serialize};


#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GcalCalendar {
    pub id: String,
    pub summary: Option<String>,
    pub time_zone: Option<String>,
    pub access_role: Option<String>,
    pub background_color: Option<String>,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EventDateTime {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EventPerson {
    pub email: Option<String>,
    pub display_name: Option<String>,
    #[serde(default, rename = "self")]
    pub self_attendee: bool,
    #[serde(default)]
    pub organizer: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
/// Empty fields are skipped because this struct is used both ways: Google returns `displayName`,
/// `responseStatus`, `self` and `organizer` but rejects them on write, and an explicit `null` (such
/// as
/// `responseStatus: null`) makes `events.insert` fail with a bare `400 Bad Request`.
pub struct EventAttendee {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_status: Option<String>,
    #[serde(default, rename = "self", skip_serializing_if = "is_false")]
    pub self_attendee: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub organizer: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConferenceSolutionKey {
    #[serde(rename = "type")]
    pub solution_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConferenceCreateRequest {
    pub request_id: String,
    pub conference_solution_key: ConferenceSolutionKey,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConferenceEntryPoint {
    pub entry_point_type: Option<String>,
    pub uri: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConferenceData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub create_request: Option<ConferenceCreateRequest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entry_points: Vec<ConferenceEntryPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GcalEvent {
    pub id: Option<String>,
    /// Google's field is `iCalUID`, but `rename_all = "camelCase"` renders `iCalUid`. Without this
    /// the UID stays
    /// NULL and a mailed .ics invite shows up beside the same calendar event instead of collapsing
    /// into it.
    #[serde(rename = "iCalUID")]
    pub i_cal_uid: Option<String>,
    pub etag: Option<String>,
    pub status: Option<String>,
    pub html_link: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub summary: Option<String>,
    pub description: Option<String>,
    pub location: Option<String>,
    pub organizer: Option<EventPerson>,
    pub attendees: Option<Vec<EventAttendee>>,
    #[serde(default)]
    pub start: EventDateTime,
    pub end: Option<EventDateTime>,
    pub recurring_event_id: Option<String>,
    pub original_start_time: Option<EventDateTime>,
    pub transparency: Option<String>,
    pub sequence: Option<i64>,
    pub hangout_link: Option<String>,
    pub conference_data: Option<ConferenceData>,
}


#[cfg(test)]
mod tests {
    use super::*;

    /// The serde attributes are the whole contract with Google: an output-only field sent as `null`
    /// makes
    /// `events.insert` fail with `400 Bad Request`. Pin the wire shape so a lost attribute fails a
    /// test.
    #[test]
    fn attendee_omits_every_field_google_rejects_on_write() {
        let attendee = EventAttendee {
            email: Some("chris@cxventures.io".to_string()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&attendee).unwrap(),
            r#"{"email":"chris@cxventures.io"}"#,
            "responseStatus/self/organizer are output-only; emitting them fails the write"
        );
    }

    #[test]
    fn event_datetime_is_camel_case_and_skips_empties() {
        let timed = EventDateTime {
            date_time: Some("2026-08-19T14:00:00-04:00".to_string()),
            date: None,
            time_zone: Some("America/New_York".to_string()),
        };
        assert_eq!(
            serde_json::to_string(&timed).unwrap(),
            r#"{"dateTime":"2026-08-19T14:00:00-04:00","timeZone":"America/New_York"}"#
        );

        let all_day = EventDateTime {
            date: Some("2026-08-19".to_string()),
            date_time: None,
            time_zone: None,
        };
        assert_eq!(serde_json::to_string(&all_day).unwrap(), r#"{"date":"2026-08-19"}"#);
    }

    #[test]
    fn calendar_and_event_read_the_camel_case_google_sends() {
        let event: GcalEvent = serde_json::from_str(
            r#"{"id":"e1","iCalUID":"u1","summary":"Sync",
                "start":{"dateTime":"2026-08-19T14:00:00Z"},
                "organizer":{"email":"a@b.com","self":true},
                "hangoutLink":"https://meet.google.com/abc"}"#,
        )
        .expect("deserializes Google's camelCase");
        assert_eq!(event.hangout_link.as_deref(), Some("https://meet.google.com/abc"));
        assert!(event.organizer.expect("organizer").self_attendee);

        // Regression guard: without the explicit `iCalUID` rename, every remote row's ical_uid is
        // NULL and a mailed
        // .ics invite shows up alongside the same calendar event instead of collapsing into it.
        assert_eq!(event.i_cal_uid.as_deref(), Some("u1"));

        let cal: GcalCalendar =
            serde_json::from_str(r#"{"id":"c1","accessRole":"owner","primary":true}"#).unwrap();
        assert_eq!(cal.access_role.as_deref(), Some("owner"));
        assert!(cal.primary);
    }
}

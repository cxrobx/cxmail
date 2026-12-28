//! Campaigns live on one Mac: the one whose database holds them and whose
//! runner sends them. This lets CXMail on another Mac show and approve those
//! campaigns through CXMail Remote on the Mac that runs them.
//!
//! Set by `campaign-host.json` in the app data folder (written by
//! `scripts/configure-campaign-host.py`), because the answer differs per Mac
//! while the build doesn't. No file means campaigns are local, as they always
//! were. Remote does the checking: login, fingerprints and every approval rule.

use crate::error::AppError;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

const FILE: &str = "campaign-host.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostFile {
    base_url: String,
    /// True on the Mac that runs the campaigns. Its lists and approvals stay
    /// local; only prepared wording is read through Remote, which owns the
    /// checks that decide whether a plan is still current.
    this_mac: bool,
}

pub(crate) struct Host {
    base: url::Url,
    this_mac: bool,
}

/// What the campaign screens need to know. No address: the UI never calls it.
#[derive(Serialize, Default)]
pub struct CampaignHostInfo {
    /// Campaigns run on another Mac.
    remote: bool,
    /// Short name of that Mac, for messages.
    name: String,
}

pub(crate) fn read(app_dir: &Path) -> Result<Option<Host>, AppError> {
    // A damaged file must not read as "campaigns are local": this Mac would
    // show an empty list and nobody would know why.
    let bad = |why: String| AppError::Parse(format!("Invalid {FILE}: {why}"));
    let path = app_dir.join(FILE);
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let bytes = std::fs::read(path).map_err(|e| bad(e.to_string()))?;
    let file: HostFile = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
    let base = url::Url::parse(&file.base_url).map_err(|e| bad(e.to_string()))?;
    if base.scheme() != "https"
        || base.domain().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.path() != "/"
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(bad("use an https address with a host name and no path".into()));
    }
    Ok(Some(Host { base, this_mac: file.this_mac }))
}

/// Next to the database, wherever that is for this build.
fn app_dir(db_path: &Path) -> Result<&Path, AppError> {
    db_path.parent().ok_or_else(|| AppError::General("Cannot find the CXMail data folder".into()))
}

pub(crate) fn configured(state: &crate::AppState) -> Result<Option<Host>, AppError> {
    read(app_dir(&state.db_path)?)
}

/// The other Mac, when campaigns don't live on this one.
pub(crate) fn elsewhere(state: &crate::AppState) -> Result<Option<Host>, AppError> {
    Ok(configured(state)?.filter(|h| !h.this_mac))
}

/// For the few actions Remote has no route for. Doing them here would change
/// this Mac's own empty campaign tables and look as if it had worked.
pub(crate) fn require_local(state: &crate::AppState) -> Result<(), AppError> {
    match elsewhere(state)? {
        Some(h) => Err(AppError::General(format!(
            "Campaigns run on {}. Do this in CXMail there.",
            h.name()
        ))),
        None => Ok(()),
    }
}

impl Host {
    fn name(&self) -> String {
        self.base.domain().and_then(|d| d.split('.').next()).unwrap_or("the other Mac").into()
    }

    fn client(&self) -> Result<reqwest::Client, AppError> {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(40))
            .build()
            .map_err(|e| AppError::General(format!("Campaign connection failed: {e}")))
    }

    fn url(&self, path: &str, query: &[(&str, &str)]) -> url::Url {
        let mut url = self.base.clone();
        url.set_path(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, AppError> {
        let sent = self.client()?.get(self.url(path, query)).send().await;
        let (status, body) = self.read(sent, false).await?;
        self.accept(status, body)
    }

    pub(crate) async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Value,
    ) -> Result<T, AppError> {
        // Never retried. Remote requires this header so no web page can post here.
        let sent = self
            .client()?
            .post(self.url(path, &[]))
            .header("X-CXMail-Remote", "1")
            .json(&body)
            .send()
            .await;
        let (status, body) = self.read(sent, true).await?;
        self.accept(status, body)
    }

    /// A write, then a refresh of the open screens. A refusal refreshes nothing,
    /// so it can't clear its own message off the screen.
    pub(crate) async fn change<T: DeserializeOwned>(
        &self,
        app: &tauri::AppHandle,
        path: &str,
        body: Value,
    ) -> Result<T, AppError> {
        let done = self.post(path, body).await?;
        let _ = tauri::Emitter::emit(app, "campaigns-changed", ());
        Ok(done)
    }

    async fn read(
        &self,
        sent: Result<reqwest::Response, reqwest::Error>,
        writing: bool,
    ) -> Result<(u16, Value), AppError> {
        let name = self.name();
        // Once a write has left this Mac, silence doesn't mean it failed.
        let lost = |e: reqwest::Error| {
            AppError::General(if writing && !e.is_connect() {
                format!("No answer from {name}. The change may have gone through, so refresh before trying again.")
            } else {
                format!("Can’t reach {name}, which runs the campaigns. Check that it’s on and that Tailscale is connected on this Mac.")
            })
        };
        let response = sent.map_err(lost)?;
        let status = response.status().as_u16();
        let text = response.text().await.map_err(lost)?;
        Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
    }

    fn accept<T: DeserializeOwned>(&self, status: u16, body: Value) -> Result<T, AppError> {
        if status == 200 {
            // Null is what an answer that wasn't JSON becomes, never a success.
            return Some(body)
                .filter(|b| !b.is_null())
                .and_then(|b| serde_json::from_value(b).ok())
                .ok_or_else(|| {
                    AppError::General(format!(
                        "{} sent campaign data this version can’t read. Refresh to see where things stand, and update CXMail on both Macs.",
                        self.name()
                    ))
                });
        }
        let message = body.get("error").and_then(Value::as_str).filter(|m| !m.is_empty());
        Err(AppError::General(match message {
            Some(m) => m.chars().take(600).collect(),
            None => format!("{} answered with an error ({status}). Try again.", self.name()),
        }))
    }

    /// The prepared wording waiting for this campaign, with rendered samples.
    /// None when there is nothing to review: no usable plan, or already applied.
    async fn waiting_change(&self, id: &str) -> Result<Option<Value>, AppError> {
        let sent = self.client()?.get(self.url("/api/campaign-change", &[("id", id)])).send().await;
        let (status, body) = self.read(sent, false).await?;
        if status == 404 && body.get("error").and_then(Value::as_str) == Some(NO_PLAN) {
            return Ok(None);
        }
        let body: Value = self.accept(status, body)?;
        if body["campaign_id"] != id {
            return Err(AppError::General("The reply was for another campaign. Try again.".into()));
        }
        Ok((body["progress"] != json!(true)).then_some(body))
    }
}

/// `remote/campaign_plan.py`. Any other 404 is a wrong address, not "no plan".
const NO_PLAN: &str = "No prepared plan is available for this campaign.";

#[tauri::command]
pub async fn get_campaign_host(
    state: tauri::State<'_, crate::AppState>,
) -> Result<CampaignHostInfo, AppError> {
    Ok(elsewhere(&state)?.map_or_else(CampaignHostInfo::default, |h| CampaignHostInfo {
        remote: true,
        name: h.name(),
    }))
}

#[tauri::command]
pub async fn get_campaign_change(
    state: tauri::State<'_, crate::AppState>,
    campaign_id: String,
) -> Result<Option<Value>, AppError> {
    let id = super::campaigns::validate_non_empty_id("campaign_id", &campaign_id)?;
    match configured(&state)? {
        // Plans exist only for ids in this form; Remote answers others with 400.
        Some(host) if crate::mcp_remote_campaigns::valid_id(&id) => host.waiting_change(&id).await,
        _ => Ok(None),
    }
}

/// All that Remote answers here. Expecting more would call a finished approval a failure.
#[derive(serde::Deserialize)]
struct ApprovedChange {
    campaign_id: String,
}

/// Apply and approve prepared wording in one step. The mini re-reads the file
/// and the campaign under one lock and refuses if either differs from the review.
#[tauri::command]
pub async fn approve_campaign_change(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    campaign_id: String,
    review_sha256: String,
    steps_sha256: String,
    list_sha256: String,
    terms_sha256: String,
) -> Result<(), AppError> {
    use super::campaigns::{validate_non_empty_id, validate_sha256};
    let body = json!({
        "campaign_id": validate_non_empty_id("campaign_id", &campaign_id)?,
        "review_sha256": validate_sha256("review_sha256", &review_sha256)?,
        "steps_sha256": validate_sha256("steps_sha256", &steps_sha256)?,
        "list_sha256": validate_sha256("list_sha256", &list_sha256)?,
        "terms_sha256": validate_sha256("terms_sha256", &terms_sha256)?,
    });
    let host = configured(&state)?
        .ok_or_else(|| AppError::General("No Mac is set up to run campaigns.".into()))?;
    let done: ApprovedChange =
        host.change(&app, "/api/campaigns/approve-changes", body).await?;
    log::info!("approved prepared wording for {}", done.campaign_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::Request,
        http::StatusCode,
        response::{IntoResponse, Response},
        Router,
    };
    use std::sync::{Arc, Mutex};

    const ID: &str = "cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn write(dir: &Path, text: &str) {
        std::fs::write(dir.join(FILE), text).unwrap();
    }

    #[test]
    fn config_is_absent_valid_or_an_error_never_a_silent_fallback() {
        let dir = std::env::temp_dir().join(format!("cxmail-host-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        assert!(read(&dir).unwrap().is_none());
        write(&dir, r#"{"base_url":"https://studio.example:18706","this_mac":false}"#);
        let host = read(&dir).unwrap().unwrap();
        assert!(!host.this_mac);
        assert_eq!(host.name(), "studio");
        assert_eq!(
            host.url("/api/campaign", &[("id", "a&b=c")]).as_str(),
            "https://studio.example:18706/api/campaign?id=a%26b%3Dc"
        );
        for bad in [
            "",
            "{}",
            r#"{"base_url":"https://studio.example"}"#,
            r#"{"base_url":"http://studio.example","this_mac":false}"#,
            r#"{"base_url":"https://me:pw@studio.example","this_mac":false}"#,
            r#"{"base_url":"https://studio.example/x","this_mac":false}"#,
            r#"{"base_url":"https://studio.example/?a=1","this_mac":false}"#,
            r#"{"base_url":"https://127.0.0.1","this_mac":false}"#,
            r#"{"base_url":"https://studio.example","this_mac":false,"extra":1}"#,
        ] {
            write(&dir, bad);
            assert!(read(&dir).is_err(), "{bad}");
        }
        std::fs::remove_file(dir.join(FILE)).unwrap();
        std::os::unix::fs::symlink(dir.join("gone"), dir.join(FILE)).unwrap();
        assert!(read(&dir).is_err(), "a dangling link is a broken setting, not an absent one");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    type Seen = Arc<Mutex<Vec<(String, String, bool)>>>;

    /// A stand-in for Remote on loopback. Production config is https only.
    async fn serve(status: u16, body: &'static str) -> (Host, Seen) {
        let seen: Seen = Default::default();
        let log = seen.clone();
        let app = Router::new().fallback(move |request: Request| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push((
                    request.method().to_string(),
                    request.uri().to_string(),
                    request.headers().get("X-CXMail-Remote").is_some(),
                ));
                let mut response: Response = (StatusCode::from_u16(status).unwrap(), body).into_response();
                if status == 302 {
                    response.headers_mut().insert("location", "/elsewhere".parse().unwrap());
                }
                response
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (Host { base: base.parse().unwrap(), this_mac: false }, seen)
    }

    #[tokio::test]
    async fn requests_carry_the_right_path_and_only_writes_carry_the_header() {
        let (host, seen) = serve(200, r#"{"ok":true}"#).await;
        host.get::<Value>("/api/campaign", &[("id", ID)]).await.unwrap();
        host.post::<Value>("/api/campaigns/stop", json!({"campaign_id": ID})).await.unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            [
                ("GET".into(), format!("/api/campaign?id={ID}"), false),
                ("POST".into(), "/api/campaigns/stop".into(), true),
            ]
        );
    }

    #[tokio::test]
    async fn refusals_keep_their_reason_and_nothing_follows_a_redirect() {
        let (host, _) = serve(400, r#"{"error":"Cannot approve yet."}"#).await;
        let e = host.post::<Value>("/api/campaigns/approve", json!({})).await.unwrap_err();
        assert_eq!(e.to_string(), "Cannot approve yet.");
        // Exactly what server.py sends once the prepared wording is approved.
        let (host, _) = serve(200, r#"{"campaign_id":"c","steps_sha256":"s","list_sha256":"l"}"#).await;
        let done: ApprovedChange = host.post("/api/campaigns/approve-changes", json!({})).await.unwrap();
        assert_eq!(done.campaign_id, "c");
        let (host, seen) = serve(302, "").await;
        assert!(host.get::<Value>("/api/campaigns", &[]).await.is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
        let (host, _) = serve(200, "<html>").await;
        let e = host.get::<Vec<i64>>("/api/campaigns", &[]).await.unwrap_err();
        assert!(e.to_string().contains("update CXMail"), "{e}");
        assert!(host.post::<Value>("/api/campaigns/approve-changes", json!({})).await.is_err());
    }

    #[tokio::test]
    async fn only_an_explicit_missing_plan_means_there_is_none() {
        let (host, _) = serve(404, r#"{"error":"No prepared plan is available for this campaign."}"#).await;
        assert!(host.waiting_change(ID).await.unwrap().is_none());
        for (status, body) in [
            (404, r#"{"error":"not found"}"#),
            (409, r#"{"error":"Delivery is in progress or unresolved. Try again after it finishes."}"#),
            (422, r#"{"error":"Couldn’t read this proposal."}"#),
            (503, r#"{"error":"Campaign data unavailable."}"#),
            (200, r#"{"campaign_id":"cmp_other","plan":{},"preview":{}}"#),
        ] {
            let (host, _) = serve(status, body).await;
            assert!(host.waiting_change(ID).await.is_err(), "{status} {body}");
        }
        let (host, _) = serve(200, r#"{"campaign_id":"cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","progress":true}"#).await;
        assert!(host.waiting_change(ID).await.unwrap().is_none());
        let (host, _) = serve(200, r#"{"campaign_id":"cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","plan":{},"preview":{}}"#).await;
        assert!(host.waiting_change(ID).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn an_unreachable_mac_is_named_and_a_lost_write_is_not_called_a_failure() {
        let gone = Host { base: "http://127.0.0.1:9/".parse().unwrap(), this_mac: false };
        let e = gone.post::<Value>("/api/campaigns/approve", json!({})).await.unwrap_err();
        assert!(e.to_string().starts_with("Can’t reach"), "{e}");
        // Accepts the request, then hangs up without answering.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0u8; 4096]).await;
            }
        });
        let host = Host { base: base.parse().unwrap(), this_mac: false };
        let e = host.post::<Value>("/api/campaigns/approve", json!({"a":1})).await.unwrap_err();
        assert!(e.to_string().contains("may have gone through"), "{e}");
        let e = host.get::<Value>("/api/campaigns", &[]).await.unwrap_err();
        assert!(e.to_string().starts_with("Can’t reach"), "{e}");
    }
}

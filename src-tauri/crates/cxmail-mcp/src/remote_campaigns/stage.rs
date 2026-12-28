//! Only the Remote subcommand can stage. Neither a path nor plan contents
//! come from the phone. The file is opened again under the SQLite writer lock.
use super::open_db;
use crate::{
    db::campaigns::{
        edits::{self, Editor, Save},
        email_check::{self, Email},
        studio, CampaignDetail,
    },
    error::AppError,
};
use cxmail_core::campaigns::sha256_hex;
use rusqlite::TransactionBehavior;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io::Read,
    os::unix::{
        fs::OpenOptionsExt,
        io::{AsRawFd, FromRawFd},
    },
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stage {
    campaign_id: String,
    review_sha256: String,
}

fn conflict() -> AppError {
    AppError::General("stage_conflict".into())
}

fn read_plan(dir: &Path, id: &str) -> Result<(Vec<u8>, u128), AppError> {
    const LIMIT: u64 = 8_000_000;
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let name = CString::new(format!("{id}.json")).map_err(|_| conflict())?;
    // SAFETY: both directory and nul-terminated name outlive openat. Only
    // a successful, newly owned descriptor is converted into a File.
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(conflict());
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(conflict());
    }
    let mut bytes = Vec::new();
    (&mut file).take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() || file.metadata()?.modified()? != meta.modified()? {
        return Err(conflict());
    }
    let modified = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| conflict())?
        .as_nanos();
    Ok((bytes, modified))
}

fn directory() -> Result<std::path::PathBuf, AppError> {
    Ok(dirs::data_dir()
        .ok_or_else(conflict)?
        .join("CXMail Outreach"))
}

/// Shown as a blocker and returned as the refusal, so every screen says the same.
pub const WAITING_WORDING: &str = "Newer wording is waiting for this draft, and approving here \
would send the old text. Open the campaign in CXMail on your Mac or iPhone to review the new \
wording. If it doesn’t appear there, the prepared plan is out of date and needs a refresh first.";

/// A draft with a prepared plan nobody has applied yet. Its stored templates are
/// the text the plan replaces, so ordinary approval would send the wrong emails.
/// A plan that is stale or unreadable still counts: that means nobody has
/// reviewed current wording, not that the old wording is right. Once a person has
/// approved a campaign its own text is what they chose. Status alone doesn't say
/// that: an agent can pause a draft, and approval accepts a paused campaign.
pub fn wording_waiting(conn: &rusqlite::Connection, id: &str) -> Result<bool, AppError> {
    waiting_in(conn, &directory()?, id)
}

fn waiting_in(conn: &rusqlite::Connection, dir: &Path, id: &str) -> Result<bool, AppError> {
    if !valid_id(id) {
        return Ok(false);
    }
    let unapplied: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM campaigns c WHERE c.id=?1
         AND (c.status='draft' OR (c.status NOT IN ('stopped','completed')
              AND NOT EXISTS(SELECT 1 FROM campaign_approvals a WHERE a.campaign_id=c.id)))
         AND NOT EXISTS(SELECT 1 FROM campaign_experiments e WHERE e.campaign_id=c.id))",
        [id],
        |r| r.get(0),
    )?;
    if !unapplied {
        return Ok(false);
    }
    match dir.join(format!("{id}.json")).symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.strip_prefix("cmp_").is_some_and(|hex| {
            hex.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

/// Every email this campaign still has to send, for the owner's check to read.
/// Also each suggested edit, so a person sees the verdict before deciding.
/// Two versions while prepared wording waits: a campaign that is already running
/// keeps sending the first until a person applies the second. A draft can only
/// ever send the second, because approval refuses the text it replaces.
pub fn emails_to_check(db_path: &str, id: &str) -> Result<Vec<Email>, AppError> {
    emails_from(db_path, &directory()?, id)
}

fn emails_from(db_path: &str, dir: &Path, id: &str) -> Result<Vec<Email>, AppError> {
    let mut conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let tx = conn.transaction()?;
    let mut out = if waiting_in(&tx, dir, id)? {
        Vec::new()
    } else {
        email_check::export(&tx, id, None)?
    };
    for email in prepared_from(&tx, dir, id).into_iter().chain(edits::export(&tx, id)?) {
        if !out.iter().any(|e| e.content_sha256 == email.content_sha256) {
            out.push(email);
        }
    }
    Ok(out)
}

/// The emails prepared wording would send. Empty when it is unreadable, out of
/// date or already applied: nobody can approve it, so there is nothing to check.
fn prepared_from(conn: &rusqlite::Connection, dir: &Path, id: &str) -> Vec<Email> {
    let read = || {
        let (bytes, modified) = valid_id(id).then(|| read_plan(dir, id).ok())??;
        let plan: studio::Plan = serde_json::from_slice(&bytes).ok()?;
        let plan = (plan.campaign_id == id)
            .then(|| studio::pending_plan(conn, plan, (modified / 1_000_000_000) as i64))?
            .ok()?;
        email_check::export(conn, id, Some(plan)).ok()
    };
    read().unwrap_or_default()
}

/// One person's email, ready to edit. Read-only.
pub fn open_email(conn: &rusqlite::Connection, id: &str, rid: i64) -> Result<Editor, AppError> {
    let dir = directory()?;
    edits::open(conn, id, rid, &|c| waiting_in(c, &dir, id))
}

/// The same by address, for the agent tool.
pub fn find_email(conn: &rusqlite::Connection, id: &str, address: &str) -> Result<Editor, AppError> {
    open_email(conn, id, edits::recipient(conn, id, address)?)
}

/// Save one person's email, from the Mac app or the phone. HUMAN-ONLY.
pub fn save_email(
    conn: &mut rusqlite::Connection,
    input: &Save,
    surface: &str,
) -> Result<Editor, AppError> {
    let dir = directory()?;
    edits::save(conn, input, surface, &|c| waiting_in(c, &dir, &input.campaign_id))
}

/// Keep the email as it is and drop the suggested edit. HUMAN-ONLY.
pub fn discard_edit(
    conn: &mut rusqlite::Connection,
    id: &str,
    rid: i64,
    revision: &str,
    surface: &str,
) -> Result<Editor, AppError> {
    let dir = directory()?;
    edits::discard(conn, id, rid, revision, surface, &|c| waiting_in(c, &dir, id))
}

/// They get nothing from this campaign. HUMAN-ONLY.
pub fn leave_out(
    conn: &mut rusqlite::Connection,
    id: &str,
    rid: i64,
    revision: &str,
    surface: &str,
) -> Result<Editor, AppError> {
    let dir = directory()?;
    edits::leave_out(conn, id, rid, revision, surface, &|c| waiting_in(c, &dir, id))
}

/// An agent's edit: made at once in a draft, a suggestion once a person approved.
pub fn suggest_edit(
    conn: &mut rusqlite::Connection,
    id: &str,
    address: &str,
    changes: &std::collections::BTreeMap<String, String>,
    reason: Option<&str>,
) -> Result<Editor, AppError> {
    let dir = directory()?;
    edits::suggest(conn, id, address, changes, reason, "mcp", &|c| waiting_in(c, &dir, id))
}

/// Send one held email anyway, from the Mac app or the phone. HUMAN-ONLY.
pub fn allow_held(
    conn: &mut rusqlite::Connection,
    id: &str,
    recipient_id: i64,
    content_sha256: &str,
    surface: &str,
) -> Result<CampaignDetail, AppError> {
    allow_from(conn, &directory()?, id, recipient_id, content_sha256, surface)
}

fn allow_from(
    conn: &mut rusqlite::Connection,
    dir: &Path,
    id: &str,
    recipient_id: i64,
    content_sha256: &str,
    surface: &str,
) -> Result<CampaignDetail, AppError> {
    email_check::allow(conn, id, recipient_id, content_sha256, surface, |tx| {
        prepared_from(tx, dir, id)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    campaign_id: String,
    review_sha256: String,
    steps_sha256: String,
    list_sha256: String,
    terms_sha256: String,
}

fn checked_plan(
    tx: &rusqlite::Transaction<'_>,
    dir: &Path,
    request: &Stage,
) -> Result<(studio::Plan, Vec<u8>, u128), AppError> {
    let id = &request.campaign_id;
    if !valid_id(id) {
        return Err(conflict());
    }
    let version = studio::review_version(tx, id)?;
    let (bytes, modified) = read_plan(dir, id)?;
    let digest = format!("proposal-v1:{version}:{modified}:{}", sha256_hex(&bytes));
    if sha256_hex(digest.as_bytes()) != request.review_sha256 {
        return Err(conflict());
    }
    let plan: studio::Plan = serde_json::from_slice(&bytes).map_err(|_| conflict())?;
    if plan.campaign_id != *id {
        return Err(conflict());
    }
    Ok((plan, bytes, modified))
}

pub fn preview_proposal(db_path: &str, input: impl Read) -> Result<Value, AppError> {
    preview_from(db_path, &directory()?, input)
}

fn preview_from(db_path: &str, dir: &Path, input: impl Read) -> Result<Value, AppError> {
    let request: Stage = serde_json::from_reader(input.take(1024)).map_err(|_| conflict())?;
    let mut conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = conn.transaction()?;
    let (plan, _, modified) = checked_plan(&tx, dir, &request)?;
    let mut preview = studio::preview_proposal(&tx, plan, (modified / 1_000_000_000) as i64)?;
    preview.review_sha256 = Some(request.review_sha256);
    Ok(json!(preview))
}

pub fn stage_proposal(db_path: &str, input: impl Read) -> Result<Value, AppError> {
    stage_from(db_path, &directory()?, input)
}

fn stage_from(db_path: &str, dir: &Path, input: impl Read) -> Result<Value, AppError> {
    let request: Stage = serde_json::from_reader(input.take(1024)).map_err(|_| conflict())?;
    apply(db_path, dir, request, None)
}

pub fn approve_proposal(db_path: &str, input: impl Read) -> Result<Value, AppError> {
    approve_from(db_path, &directory()?, input)
}

fn approve_from(db_path: &str, dir: &Path, input: impl Read) -> Result<Value, AppError> {
    let a: Approval = serde_json::from_reader(input.take(1024)).map_err(|_| conflict())?;
    let request = Stage {
        campaign_id: a.campaign_id.clone(),
        review_sha256: a.review_sha256.clone(),
    };
    apply(db_path, dir, request, Some(a))
}

// The pending roster and the proposal are checked again under the same writer
// lock as the two mutations. Dropping this transaction rolls back both events.
fn apply(
    db_path: &str,
    dir: &Path,
    request: Stage,
    approval: Option<Approval>,
) -> Result<Value, AppError> {
    let id = &request.campaign_id;
    let mut conn = open_db(db_path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (plan, bytes, modified) = checked_plan(&tx, dir, &request)?;
    if let Some(a) = &approval {
        crate::db::campaigns::require_terms(&tx, id, &a.terms_sha256)?;
    }
    let staged = studio::stage_reviewed(&tx, plan, (modified / 1_000_000_000) as i64)?;
    let result = if let Some(a) = &approval {
        json!(studio::approve_staged(&tx, id, &a.steps_sha256, &a.list_sha256, &staged)?)
    } else {
        json!({"campaign_id": id, "staged": true, "review_sha256": staged})
    };
    if read_plan(dir, id)? != (bytes, modified) {
        return Err(conflict());
    }
    tx.commit()?;
    if approval.is_some() {
        #[cfg(not(test))]
        super::notify_approval(&conn, id);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::campaigns;
    use std::process::Command;

    // Exercise both serializers against the actual schema. Only the digest
    // crosses the subprocess boundary. No account, SMTP or system DB access.
    fn reviewed(dir: &Path, db: &str, id: &str) -> String {
        let output = Command::new("python3")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../remote"))
            .args([
                "-c",
                r#"
import campaign_plan, sqlite3, sys
campaign_plan.DIRECTORY, db, cid = sys.argv[1:]
with sqlite3.connect(db) as c:
    c.row_factory = sqlite3.Row
    c.execute("PRAGMA query_only=ON")
    status, review = campaign_plan.review(c, "id=" + cid)
    assert status == 200, status
    print(review["review_sha256"])
"#,
            ])
            .arg(dir)
            .arg(db)
            .arg(id)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn proposal_preview_and_approval_are_bound_and_atomic() {
        let (dir, path) = super::super::tests::temp_db();
        let conn = open_db(&path).unwrap();
        let id = "cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        conn.execute_batch("UPDATE accounts SET campaign_sender=1;
            INSERT INTO campaigns(id,name,account_id,status,updated_at)
              VALUES('cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','Studio – test','acct-1','sending','2020-01-01');
            INSERT INTO campaign_steps(campaign_id,step_order,subject_template,body_template,delay_days)
              SELECT id,1,'Sample','Opening',0 FROM campaigns UNION ALL SELECT id,2,NULL,'Follow',3 FROM campaigns;
            INSERT INTO campaign_recipients(campaign_id,id,email,updated_at)
              SELECT id,7,'alex@studio.example','2020-01-01' FROM campaigns UNION ALL
              SELECT id,8,'sam@studio.example','2020-01-01' FROM campaigns UNION ALL
              SELECT id,9,'pat@studio.example','2020-01-01' FROM campaigns;").unwrap();
        campaigns::set_postal_address(&conn, "1 Studio Lane").unwrap();
        let file = dir.0.join(format!("{id}.json"));
        let arm = |v| {
            json!({"variant":v,"timezone":"America/Denver","subject":"Open day",
                            "opener":"A visit?","followup":"Or Saturday?"})
        };
        let plan = json!({"campaign_id":id,"sender_name":"Morgan","assignments":{"7":arm("A"),"8":arm("B"),"9":arm("A")}});
        let write = |p: &Value| std::fs::write(&file, p.to_string()).unwrap();
        write(&plan);
        let request =
            || json!({"campaign_id":id,"review_sha256":reviewed(&dir.0,&path,id)}).to_string();
        let preview = || preview_from(&path, &dir.0, request().as_bytes()).unwrap();
        // Nobody ever approved it, so only the prepared text can send.
        assert_eq!(emails_from(&path, &dir.0, id).unwrap().len(), 3);
        // Approved and running: the text it sends now and the text it would send next.
        conn.execute_batch("INSERT INTO campaign_approvals(campaign_id,steps_sha256,list_sha256,account_id,
              daily_cap,min_gap_seconds,max_gap_seconds,window_days,window_start_hour,window_end_hour,expires_at,approver_surface)
            SELECT id,'x','x',account_id,1,1,1,'1',8,18,'2020-01-01','remote' FROM campaigns").unwrap();
        let mail = emails_from(&path, &dir.0, id).unwrap();
        assert_eq!(mail.len(), 6);
        assert_eq!(mail[0].steps[0].body, "Opening");
        assert_eq!(mail[3].steps[1].body, "Or Saturday?");
        let verdict = |e: &Email, reasons: &[&str]| {
            json!({"recipient_id":e.recipient_id,"content_sha256":e.content_sha256,
                   "passed":reasons.is_empty(),"reasons":reasons})
        };
        let record = |v: Vec<Value>| {
            let body = json!({"campaign_id":id,"verdicts":v}).to_string();
            super::super::record_checks(&path, body.as_bytes()).unwrap()
        };
        assert!(preview()["email_check"].is_null());
        assert_eq!(record(vec![verdict(&mail[0], &[]), verdict(&mail[3], &["too long"])]), 2);
        let check = preview()["email_check"].clone();
        // The verdict on the running text says nothing about the new text.
        assert_eq!((&check["passed"], &check["held"], &check["unchecked"]), (&json!(0), &json!(1), &json!(2)));
        assert_eq!(check["emails"][0]["can_allow"], true);
        assert_eq!(check["emails"][1]["can_allow"], false, "nobody has checked these words");
        let held = &mail[3];
        let allow = |dir: &Path| {
            let mut c = rusqlite::Connection::open(&path).unwrap();
            allow_from(&mut c, dir, id, held.recipient_id, &held.content_sha256, "remote")
        };
        // Its verdict is still on record, but this wording is no longer waiting.
        let e = allow(Path::new("/nonexistent")).unwrap_err().to_string();
        assert!(e.contains("fingerprint_mismatch"), "{e}");
        allow(&dir.0).unwrap();
        let mail = emails_from(&path, &dir.0, id).unwrap();
        assert_eq!((mail[0].proposed, mail[0].cleared, mail[0].allowed), (false, true, false));
        assert_eq!((mail[3].proposed, mail[3].cleared, mail[3].allowed), (true, true, true));
        assert!(!mail[4].cleared);
        assert_eq!(preview()["email_check"]["allowed"], 1);
        conn.execute_batch("UPDATE campaigns SET updated_at='2020-01-01';
            DELETE FROM campaign_approvals; DELETE FROM campaign_events; DELETE FROM campaign_settings WHERE key='require_email_check'").unwrap();
        let proposal = preview();
        let body = json!({
            "campaign_id":id, "review_sha256":proposal["review_sha256"],
            "steps_sha256":proposal["steps_sha256"], "list_sha256":proposal["list_sha256"], "terms_sha256":proposal["terms_sha256"]
        });
        assert_eq!(proposal["samples"][0]["steps"][0]["subject"], "Open day");
        assert_eq!(proposal["samples"].as_array().unwrap().len(), 2);
        assert_eq!(proposal["forecast"]["remaining"], 6);
        let submit = |v: &Value| approve_from(&path, &dir.0, v.to_string().as_bytes());
        let untouched = || {
            let status: String = conn
                .query_row("SELECT status FROM campaigns", [], |r| r.get(0))
                .unwrap();
            assert_eq!(status, "sending");
            for table in [
                "campaign_approvals",
                "campaign_experiments",
                "campaign_events",
                "campaign_sends",
            ] {
                assert_eq!(
                    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                        .unwrap(),
                    0
                );
            }
        };
        untouched();
        for key in ["steps_sha256", "list_sha256", "terms_sha256", "review_sha256"] {
            let mut wrong = body.clone();
            wrong[key] = json!("0".repeat(64));
            assert!(submit(&wrong).is_err());
            untouched();
        }
        conn.execute_batch("UPDATE campaigns SET daily_cap=daily_cap+1")
            .unwrap();
        assert!(submit(&body).is_err());
        untouched();
        let mut changed = plan.clone();
        changed["assignments"]["7"]["opener"] = json!("Changed");
        let mut current = body.clone();
        current["review_sha256"] = preview()["review_sha256"].clone();
        write(&changed);
        assert!(submit(&current).is_err());
        untouched();
        let reviewed = preview();
        current["review_sha256"] = reviewed["review_sha256"].clone();
        assert!(submit(&current).is_err()); // old rendered step digest
        untouched();
        current["steps_sha256"] = reviewed["steps_sha256"].clone();
        assert!(submit(&current).is_err()); // the daily limit on the old screen
        untouched();
        current["terms_sha256"] = reviewed["terms_sha256"].clone();
        let results = std::thread::scope(|s| {
            let first = s.spawn(|| submit(&current));
            let second = submit(&current);
            [first.join().unwrap(), second]
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let saved = super::super::preview(&path, id, 3).unwrap();
        assert_eq!(saved.steps_sha256, reviewed["steps_sha256"]);
        assert_eq!(
            saved.samples.len(),
            reviewed["samples"].as_array().unwrap().len()
        );
        for (index, sample) in saved.samples.iter().enumerate() {
            assert_eq!(sample.email, reviewed["samples"][index]["email"]);
            assert_eq!(json!(sample.steps), reviewed["samples"][index]["steps"]);
            assert!(!sample.is_delta_new);
        }
        assert!(!saved.needs_reapproval);
        assert_eq!(
            conn.query_row("SELECT count(*) FROM campaign_approvals", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM campaign_sends", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn a_draft_with_unapplied_wording_is_held_back_until_the_plan_is_applied() {
        let (dir, path) = super::super::tests::temp_db();
        let conn = open_db(&path).unwrap();
        let id = "cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        conn.execute("INSERT INTO campaigns(id,name,account_id,status) VALUES(?1,'Studio','acct-1','draft')", [id])
            .unwrap();
        let waiting = || waiting_in(&conn, &dir.0, id).unwrap();
        let file = dir.0.join(format!("{id}.json"));
        assert!(!waiting(), "no plan file, nothing waiting");
        assert!(!waiting_in(&conn, &dir.0.join("missing"), id).unwrap());
        // Damaged or stale is not permission to send the old wording.
        std::fs::write(&file, "{not json").unwrap();
        assert!(waiting());
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(dir.0.join("gone"), &file).unwrap();
        assert!(waiting(), "a dangling link is still a plan someone put there");
        campaigns::pause_campaign(&conn, id, "agent", "mcp").unwrap();
        assert!(waiting(), "pausing a draft is not an approval");
        conn.execute("INSERT INTO campaign_approvals(campaign_id,steps_sha256,list_sha256,account_id,
            daily_cap,min_gap_seconds,max_gap_seconds,window_days,window_start_hour,window_end_hour,
            expires_at,approver_surface,approval_kind,recipient_count)
            VALUES(?1,'s','l','acct-1',10,1,2,'1',9,17,'2027-01-01','desktop','full',1)", [id]).unwrap();
        for status in ["approved", "sending", "paused", "completed", "stopped"] {
            conn.execute("UPDATE campaigns SET status=?1", [status]).unwrap();
            assert!(!waiting(), "{status} campaigns keep the text already approved");
        }
        conn.execute("UPDATE campaigns SET status='draft'", []).unwrap();
        assert!(waiting());
        conn.execute("INSERT INTO campaign_experiments VALUES(?1,'{}')", [id]).unwrap();
        assert!(!waiting(), "an applied plan is what the preview renders");
        for other in ["cmp_test", "../cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", ""] {
            assert!(!waiting_in(&conn, &dir.0, other).unwrap());
        }
    }

    #[test]
    fn one_email_can_be_edited_unless_newer_wording_waits() {
        let (dir, path) = super::super::tests::temp_db();
        let mut conn = open_db(&path).unwrap();
        let id = "cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        conn.execute_batch(r#"INSERT INTO campaigns(id,name,account_id,status,slots_json)
              VALUES('cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','Studio','acct-1','draft','["line"]');
            INSERT INTO campaign_steps(campaign_id,step_order,subject_template,body_template,delay_days)
              SELECT id,1,'Open day','{{line}}',0 FROM campaigns;
            INSERT INTO campaign_recipients(campaign_id,id,email,slots_json)
              SELECT id,7,'alex@studio.example','{"line":"A visit?"}' FROM campaigns;"#).unwrap();
        let file = dir.0.join(format!("{id}.json"));
        let newer = |c: &rusqlite::Connection| waiting_in(c, &dir.0, id);
        let change = |to: &str| std::collections::BTreeMap::from([("line".to_string(), to.to_string())]);
        let subjects = || {
            let mail = emails_from(&path, &dir.0, id).unwrap();
            mail.into_iter().map(|e| (e.proposed, e.steps[0].body.clone())).collect::<Vec<_>>()
        };

        // A file nobody can read still means somebody prepared other words.
        std::fs::write(&file, "{not json").unwrap();
        let editor = edits::open(&conn, id, 7, &newer).unwrap();
        assert!(editor.blocked.unwrap().starts_with("Newer wording is waiting"));
        let err = edits::suggest(&mut conn, id, "alex@studio.example", &change("Tea?"), None, "mcp", &newer);
        assert!(err.unwrap_err().to_string().contains("Newer wording is waiting"));
        std::fs::remove_file(&file).unwrap();
        edits::suggest(&mut conn, id, "alex@studio.example", &change("Tea?"), None, "mcp", &newer).unwrap();
        assert_eq!(subjects(), [(false, "Tea?".to_string())], "a draft is edited at once");

        // Approved: the check reads the suggestion too, before a person decides.
        conn.execute("UPDATE campaign_recipients SET approved_at=datetime('now')", []).unwrap();
        edits::suggest(&mut conn, id, "alex@studio.example", &change("Coffee?"), None, "mcp", &newer).unwrap();
        assert_eq!(subjects(), [(false, "Tea?".to_string()), (true, "Coffee?".to_string())]);
        let mail = emails_from(&path, &dir.0, id).unwrap();
        assert_eq!(mail[1].slots.as_ref().unwrap()["line"], "Coffee?");
        assert!(mail[0].slots.is_none());
    }

    /// The command-line half: a flag of `campaign-approve`, JSON on stdin, strict.
    #[test]
    fn the_edit_commands_take_exactly_what_a_person_saw() {
        let (_dir, path) = super::super::tests::temp_db();
        for bad in ["", "[]", "{}", r#"{"campaign_id":"cmp_x","recipient_id":7}"#,
                    r#"{"campaign_id":"cmp_x","recipient_id":7,"revision":"a","parts":{},"surface":"desktop"}"#] {
            let err = super::super::edit_email(&path, bad.as_bytes()).unwrap_err().to_string();
            assert!(err.contains("Invalid campaign email"), "{bad}: {err}");
            let err = super::super::discard_email_edit(&path, bad.as_bytes()).unwrap_err().to_string();
            assert!(err.contains("Invalid campaign email"), "{bad}: {err}");
        }
    }

    #[test]
    fn proposal_review_and_atomic_stage() {
        let (dir, path) = super::super::tests::temp_db();
        let mut conn = open_db(&path).unwrap();
        let id = "cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        conn.execute_batch("UPDATE accounts SET campaign_sender=1;
            INSERT INTO campaigns(id,name,account_id,status,updated_at)
              VALUES('cmp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','Studio – test','acct-1','sending','2020-01-01');
            INSERT INTO campaign_steps(campaign_id,step_order,subject_template,body_template,delay_days)
              SELECT id,1,'Sample','Opening',0 FROM campaigns UNION ALL SELECT id,2,NULL,'Follow',3 FROM campaigns;
            INSERT INTO campaign_recipients(campaign_id,id,email,updated_at)
              SELECT id,7,'alex@studio.example','2020-01-01' FROM campaigns UNION ALL
              SELECT id,8,'sam@studio.example','2020-01-01' FROM campaigns UNION ALL
              SELECT id,9,'pat@studio.example','2020-01-01' FROM campaigns;").unwrap();
        campaigns::set_postal_address(&conn, "1 Studio Lane").unwrap();
        let file = dir.0.join(format!("{id}.json"));
        let arm = |v| {
            json!({"variant":v,"timezone":"America/Denver","subject":"Open day",
                            "opener":"A visit?","followup":"Or Saturday?"})
        };
        let plan = json!({"campaign_id":id,"sender_name":"Morgan","assignments":{"7":arm("A"),"8":arm("B"),"9":arm("A")}});
        let write = |p: &Value| std::fs::write(&file, p.to_string()).unwrap();
        write(&plan);
        let request =
            || json!({"campaign_id":id,"review_sha256":reviewed(&dir.0,&path,id)}).to_string();
        let stage = |body: &str| stage_from(&path, &dir.0, body.as_bytes());
        let old = request();
        let mut changed = plan.clone();
        changed["assignments"]["7"]["opener"] = json!("Changed");
        write(&changed);
        assert!(stage(&old).is_err());
        write(&plan);
        let old = request();
        conn.execute_batch("UPDATE campaigns SET daily_cap=20")
            .unwrap();
        assert!(stage(&old).is_err());
        let old = request();
        conn.execute_batch("UPDATE accounts SET email='changed@studio.example'")
            .unwrap();
        assert!(stage(&old).is_err());
        let old = request();
        conn.execute_batch("UPDATE campaign_recipients SET status='active' WHERE id=9;
            INSERT INTO campaign_sends(campaign_id,recipient_id,step_order,account_id,status,sent_at)
            SELECT id,9,1,account_id,'sending',datetime('now','+1 minute') FROM campaigns;").unwrap();
        assert!(stage(&old).is_err());
        conn.execute_batch("UPDATE campaign_sends SET status='sent'")
            .unwrap();
        assert!(stage(&old).is_err());
        let current = request();
        let results = std::thread::scope(|s| {
            let first = s.spawn(|| stage(&current));
            let second = stage(&current);
            [first.join().unwrap(), second]
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let receipt = results.into_iter().find_map(Result::ok).unwrap();
        std::fs::remove_file(file).unwrap();
        assert_eq!(receipt["review_sha256"], reviewed(&dir.0, &path, id));
        let saved: String = conn
            .query_row("SELECT plan FROM campaign_experiments", [], |r| r.get(0))
            .unwrap();
        let saved: studio::Plan = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            saved.assignments.keys().copied().collect::<Vec<_>>(),
            [7, 8]
        );
        assert_eq!(saved.assignments[&7].opener, "A visit?");
        let preview = super::super::preview(&path, id, 3).unwrap();
        assert_eq!(preview.status, "paused");
        assert!(preview.needs_reapproval);
        assert_eq!(
            preview.review_sha256.as_deref(),
            receipt["review_sha256"].as_str()
        );
        assert_eq!(
            conn.query_row("SELECT count(*) FROM campaign_approvals", [], |r| r
                .get::<_, i32>(0))
                .unwrap(),
            0
        );
        let approve_on = |c: &mut rusqlite::Connection, surface: &str, p: &campaigns::CampaignPreview, v: Option<&str>| {
            let seen = campaigns::Reviewed {
                steps_sha256: &p.steps_sha256,
                list_sha256: &p.list_sha256,
                terms_sha256: &p.terms_sha256,
                review_sha256: v,
            };
            campaigns::approve_reviewed_campaign(c, id, seen, surface)
        };
        assert!(approve_on(&mut conn, "remote", &preview, None).is_err());
        conn.execute_batch("UPDATE campaigns SET window_start_hour=10")
            .unwrap();
        assert!(approve_on(&mut conn, "remote", &preview, preview.review_sha256.as_deref()).is_err());
        assert!(approve_on(&mut conn, "desktop", &preview, preview.review_sha256.as_deref()).is_err());
        let fresh = super::super::preview(&path, id, 3).unwrap();
        approve_on(&mut conn, "remote", &fresh, fresh.review_sha256.as_deref()).unwrap();
        assert!(approve_on(&mut conn, "remote", &fresh, fresh.review_sha256.as_deref()).is_err());
    }
}

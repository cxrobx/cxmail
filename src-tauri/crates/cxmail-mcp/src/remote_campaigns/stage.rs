//! Only the Remote subcommand can stage. Neither a path nor plan contents
//! come from the phone. The file is opened again under the SQLite writer lock.
use super::open_db;
use crate::{db::campaigns::studio, error::AppError};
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    campaign_id: String,
    review_sha256: String,
    steps_sha256: String,
    list_sha256: String,
}

fn checked_plan(
    tx: &rusqlite::Transaction<'_>,
    dir: &Path,
    request: &Stage,
) -> Result<(studio::Plan, Vec<u8>, u128), AppError> {
    let id = &request.campaign_id;
    if !id.starts_with("cmp_")
        || id.len() != 36
        || !id[4..]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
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
        campaign_id: a.campaign_id,
        review_sha256: a.review_sha256,
    };
    apply(db_path, dir, request, Some((a.steps_sha256, a.list_sha256)))
}

// The pending roster and the proposal are checked again under the same writer
// lock as the two mutations. Dropping this transaction rolls back both events.
fn apply(
    db_path: &str,
    dir: &Path,
    request: Stage,
    approval: Option<(String, String)>,
) -> Result<Value, AppError> {
    let id = &request.campaign_id;
    let mut conn = open_db(db_path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (plan, bytes, modified) = checked_plan(&tx, dir, &request)?;
    let staged = studio::stage_reviewed(&tx, plan, (modified / 1_000_000_000) as i64)?;
    let result = if let Some((steps, list)) = &approval {
        json!(studio::approve_staged(&tx, id, steps, list, &staged)?)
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
        let proposal = preview();
        let body = json!({
            "campaign_id":id, "review_sha256":proposal["review_sha256"],
            "steps_sha256":proposal["steps_sha256"], "list_sha256":proposal["list_sha256"]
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
        for key in ["steps_sha256", "list_sha256", "review_sha256"] {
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
        let approve = |c: &mut rusqlite::Connection, v: Option<&str>| {
            campaigns::approve_reviewed_campaign(
                c,
                id,
                &preview.steps_sha256,
                &preview.list_sha256,
                "remote",
                v,
            )
        };
        assert!(approve(&mut conn, None).is_err());
        conn.execute_batch("UPDATE campaigns SET window_start_hour=10")
            .unwrap();
        assert!(approve(&mut conn, preview.review_sha256.as_deref()).is_err());
        let fresh = super::super::preview(&path, id, 3).unwrap();
        approve(&mut conn, fresh.review_sha256.as_deref()).unwrap();
        assert!(approve(&mut conn, fresh.review_sha256.as_deref()).is_err());
    }
}

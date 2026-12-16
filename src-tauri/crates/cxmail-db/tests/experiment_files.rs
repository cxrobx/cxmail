//! Validate prepared plans with a fresh, offline database. The fixture has no
//! SMTP credentials, no actual addresses and no process capable of dispatch.
use cxmail_db::db::{campaigns::*, schema};
use rusqlite::{params, Connection};

#[test]
fn rehearse_local_plans_when_supplied() {
    let Some(dir) = std::env::var_os("CXMAIL_PLAN_TEST_DIR") else {
        return;
    };
    let mut total = 0;
    for file in std::fs::read_dir(dir).unwrap().flatten() {
        if !file.file_name().to_string_lossy().starts_with("cmp_") {
            continue;
        }
        let bytes = std::fs::read(file.path()).unwrap();
        let plan: studio::Plan = serde_json::from_slice(&bytes).unwrap();
        let mut conn = Connection::open_in_memory().unwrap();
        schema::initialize(&conn).unwrap();
        let id = plan.campaign_id.clone();
        conn.execute_batch(
            "INSERT INTO accounts(id,email,provider,imap_host,smtp_host,campaign_sender)
          VALUES('test','test@example.org','gmail','localhost','localhost',1);",
        )
        .unwrap();
        set_postal_address(&conn, "1 Test Lane").unwrap();
        conn.execute("INSERT INTO campaigns(id,name,account_id,daily_cap,created_by) VALUES(?1,'Test','test',10,'desktop')",[&id]).unwrap();
        conn.execute("INSERT INTO campaign_steps(campaign_id,step_order,subject_template,body_template,delay_days)
            VALUES (?1,1,'Sample','Sample',0),(?1,2,NULL,'Follow',4)",[&id]).unwrap();
        for rid in plan.assignments.keys() {
            conn.execute(
                "INSERT INTO campaign_recipients(id,campaign_id,email) VALUES(?1,?2,?3)",
                params![rid, id, format!("test@unit{rid}.example")],
            )
            .unwrap();
        }
        let digest = compute_campaign_fingerprints(&conn, &id).unwrap();
        let len = plan.assignments.len();
        studio::stage(&mut conn, plan, &digest.steps_sha256, &digest.list_sha256).unwrap();
        let p = preview_campaign(&conn, &id, 3, None).unwrap();
        assert!(p.blockers.is_empty());
        assert!(p.needs_reapproval);
        assert!(p.forecast.finish.is_some());
        assert_eq!(p.forecast.remaining, 2 * len);
        assert_eq!(p.forecast.scheduled, len);
        assert!(p.samples.len() >= 2);
        println!(
            "{} scheduled, {} variants, {} before expiry",
            len,
            p.samples.len(),
            p.forecast.before_expiry
        );
        total += len;
    }
    assert!(total > 0);
    println!("{total} validated");
}

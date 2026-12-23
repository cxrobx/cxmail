use super::*;

const SENT: &str = "[Gmail]/Sent Mail";

fn db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::db::schema::initialize(&conn).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    for (id, email) in [("a", "me@kestrel.example"), ("b", "other@kestrel.example")] {
        conn.execute(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES (?1, ?2, 'gmail', 'imap.example', 'smtp.example')",
            [id, email],
        )
        .unwrap();
        for (name, kind) in [("INBOX", "inbox"), (SENT, "sent"), ("[Gmail]/Drafts", "drafts")] {
            conn.execute(
                "INSERT INTO folders (account_id, name, folder_type, unread_count, uidvalidity, uidnext)
                 VALUES (?1, ?2, ?3, 4, 1, 900)",
                [id, name, kind],
            )
            .unwrap();
        }
    }
    conn
}

fn msg(conn: &Connection, account: &str, folder: &str, uid: u32, mid: Option<&str>) {
    crate::db::messages::insert_batch(
        conn,
        account,
        folder,
        &[(
            uid, Some("Quarterly plan"), Some("Dana"), Some("dana@heron.example"), "2026-07-09T10:00:00Z", None, "",
            mid, None, None, false, false, false, 0, None, None, "[]", "[]",
        )],
    )
    .unwrap();
}

fn aside(conn: &Connection, folder: &str) -> Option<String> {
    let state = crate::db::sync_state::seed_if_missing_from_local_max(conn, "a", folder).unwrap();
    set_aside(conn, "a", folder, state.generation).unwrap()
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn text(conn: &Connection, sql: &str) -> Option<String> {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn everything_about_a_message_moves_with_it_and_the_folder_starts_empty() {
    let mut conn = db();
    msg(&conn, "a", "INBOX", 7, Some("<seven@heron.example>"));
    msg(&conn, "a", "INBOX", 8, None);
    msg(&conn, "a", SENT, 3, Some("<three@kestrel.example>"));
    msg(&conn, "b", "INBOX", 7, Some("<b7@heron.example>"));
    crate::db::messages::insert_body(&conn, "a", "INBOX", 7, Some("the heron plan"), None, None, true).unwrap();
    crate::db::sync_state::upsert_success(&conn, "a", "INBOX", 8, 1).unwrap();
    crate::db::sync_state::upsert_success(&conn, "a", SENT, 3, 1).unwrap();
    crate::db::sync_state::upsert_success(&conn, "b", "INBOX", 7, 1).unwrap();
    crate::db::pending_flags::enqueue(&mut conn, "a", "INBOX", &[7], crate::db::pending_flags::Flag::Star, true).unwrap();
    crate::db::reply_read::create_tables(&conn).unwrap();
    conn.execute_batch(&format!(
        "UPDATE messages SET thread_root_id = 'uid:INBOX:8' WHERE account_id = 'a' AND uid = 8;
         INSERT INTO attachments (account_id, folder_name, message_uid, filename) VALUES ('a', 'INBOX', 7, 'plan.pdf');
         INSERT INTO message_headers (account_id, folder_name, uid, raw_headers) VALUES ('a', 'INBOX', 7, 'X: y');
         INSERT INTO snoozed_messages (account_id, folder_name, uid, wake_at) VALUES ('a', 'INBOX', 7, '2027-01-01T00:00:00Z');
         INSERT INTO reply_read_watermarks (account_id, sent_folder, uidvalidity, last_sent_uid) VALUES ('a', '{SENT}', 1, 3);
         INSERT INTO campaigns (id, name, account_id, status) VALUES ('c', 'C', 'a', 'draft');
         INSERT INTO campaign_recipients (campaign_id, email, reply_account_id, reply_folder_name, reply_message_uid, reply_thread_root_id)
             VALUES ('c', 'dana@heron.example', 'a', 'INBOX', 8, 'uid:INBOX:8');
         INSERT INTO message_risk (account_id, message_key, folder_name, uid, rules_version, signals_json)
             VALUES ('a', 'uid:INBOX:8', 'INBOX', 8, 1, '[]');
         INSERT INTO nudge_dismissals (account_id, thread_key, kind) VALUES ('a', 'uid:INBOX:8', 'reply');
         INSERT INTO draft_reply_cutoffs (account_id, thread_root_id, accepted_at) VALUES ('a', 'uid:INBOX:8', 1);"
    ))
    .unwrap();
    let rows = "SELECT count(*) FROM messages";
    let before = count(&conn, rows);

    assert_eq!(aside(&conn, "INBOX").as_deref(), Some("Old Inbox"));

    assert_eq!(count(&conn, rows), before, "no message is lost");
    assert_eq!(count(&conn, "SELECT count(*) FROM messages WHERE account_id = 'a' AND folder_name = 'INBOX'"), 0);
    // The other folders are asked about in their own time.
    assert_eq!(count(&conn, "SELECT count(*) FROM messages WHERE account_id = 'a' AND folder_name = '[Gmail]/Sent Mail'"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM reply_read_watermarks"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM sync_state WHERE account_id = 'a' AND uidvalidity IS NULL AND last_uid = 3"), 1);
    assert_eq!(aside(&conn, SENT).as_deref(), Some("Old Sent Mail"));
    let old = "CXMail old mail 1";
    let body = crate::db::messages::get_body(&conn, "a", old, 7).unwrap().expect("the saved text moved");
    assert_eq!(body.plain_text.as_deref(), Some("the heron plan"));
    for table in ["attachments", "message_headers", "snoozed_messages"] {
        assert_eq!(text(&conn, &format!("SELECT folder_name FROM {table}")).as_deref(), Some(old), "{table}");
    }
    assert_eq!(
        text(&conn, "SELECT reply_folder_name || ' ' || reply_thread_root_id FROM campaign_recipients").as_deref(),
        Some("CXMail old mail 1 uid:CXMail old mail 1:8"),
    );
    assert_eq!(text(&conn, "SELECT thread_root_id FROM messages WHERE uid = 8").as_deref(), Some("uid:CXMail old mail 1:8"));
    assert_eq!(count(&conn, "SELECT is_flagged FROM messages WHERE account_id = 'a' AND uid = 7"), 1, "a star you gave stays");
    for table in ["pending_flags", "sync_state", "reply_read_watermarks"] {
        assert_eq!(count(&conn, &format!("SELECT count(*) FROM {table} WHERE account_id = 'a'")), 0, "{table}");
    }
    let labels: Vec<String> = conn
        .prepare("SELECT display_name FROM folders WHERE folder_type = 'old' ORDER BY name").unwrap()
        .query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(labels, ["Old Inbox", "Old Sent Mail"]);
    assert_eq!(count(&conn, "SELECT sum(coalesce(uidnext, 0) + unread_count) FROM folders WHERE account_id = 'a' AND name <> '[Gmail]/Drafts'"), 0);
    // The new mailbox is about to have an INBOX 8 of its own. Nothing kept from
    // the old one may answer to that name, in any table: a risk rating would be
    // taken for the new message's.
    let columns: Vec<(String, String)> = conn
        .prepare("SELECT m.name, p.name FROM sqlite_master m JOIN pragma_table_info(m.name) p
                   WHERE m.type = 'table' AND m.name NOT LIKE 'messages_fts%'").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    for (table, column) in columns {
        let left = count(&conn, &format!("SELECT count(*) FROM \"{table}\" WHERE \"{column}\" LIKE '%uid:INBOX:%'"));
        assert_eq!(left, 0, "{table}.{column}");
    }
    assert_eq!(count(&conn, "SELECT count(*) FROM message_risk WHERE message_key = 'uid:CXMail old mail 1:8'"), 1);
    // Still found by search, and the index still belongs to the right rows.
    assert_eq!(count(&conn, "SELECT count(*) FROM messages_fts f JOIN messages m ON m.id = f.rowid WHERE messages_fts MATCH 'heron' AND m.folder_name = 'CXMail old mail 1' AND m.uid = 7"), 1);
    // The other account is untouched.
    assert_eq!(count(&conn, "SELECT count(*) FROM messages WHERE account_id = 'b' AND folder_name = 'INBOX'"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM sync_state WHERE account_id = 'b'"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM pragma_foreign_key_check"), 0);
}

#[test]
fn the_new_mailbox_can_use_the_same_numbers() {
    let conn = db();
    msg(&conn, "a", "INBOX", 7, Some("<seven@heron.example>"));
    msg(&conn, "a", "INBOX", 8, None);
    conn.execute_batch("UPDATE messages SET thread_root_id = 'uid:INBOX:8' WHERE uid = 8").unwrap();
    aside(&conn, "INBOX").unwrap();
    msg(&conn, "a", "INBOX", 7, Some("<new@wren.example>"));
    msg(&conn, "a", "INBOX", 8, None);
    conn.execute_batch("UPDATE messages SET thread_root_id = 'uid:INBOX:8' WHERE uid = 8 AND folder_name = 'INBOX'").unwrap();
    assert_eq!(count(&conn, "SELECT count(*) FROM messages"), 4);
    assert_eq!(count(&conn, "SELECT count(DISTINCT thread_root_id) FROM messages WHERE uid = 8"), 2, "two conversations, not one");
}

#[test]
fn a_second_sync_that_judged_the_same_rows_moves_nothing() {
    let conn = db();
    msg(&conn, "a", "INBOX", 7, Some("<seven@heron.example>"));
    let judged = crate::db::sync_state::seed_if_missing_from_local_max(&conn, "a", "INBOX").unwrap().generation;
    assert!(set_aside(&conn, "a", "INBOX", judged).unwrap().is_some());
    // The first one has already loaded the new mailbox.
    msg(&conn, "a", "INBOX", 7, Some("<new@wren.example>"));
    assert_eq!(set_aside(&conn, "a", "INBOX", judged).unwrap(), None);
    assert_eq!(count(&conn, "SELECT count(*) FROM messages WHERE folder_name = 'INBOX'"), 1);
}

#[test]
fn it_can_happen_twice() {
    let conn = db();
    msg(&conn, "a", "INBOX", 7, Some("<seven@heron.example>"));
    aside(&conn, "INBOX").unwrap();
    msg(&conn, "a", "INBOX", 7, Some("<new@wren.example>"));
    assert_eq!(aside(&conn, "INBOX").as_deref(), Some("Old Inbox 2"));
    assert_eq!(count(&conn, "SELECT count(*) FROM messages"), 2);
    assert_eq!(text(&conn, "SELECT display_name FROM folders WHERE name = 'CXMail old mail 2'").as_deref(), Some("Old Inbox 2"));
}

/// A server's folder list can't take one of ours over, or add a second kind.
#[test]
fn the_folder_list_from_the_server_leaves_them_alone() {
    let conn = db();
    msg(&conn, "a", "INBOX", 7, Some("<seven@heron.example>"));
    aside(&conn, "INBOX").unwrap();
    for name in ["CXMail old mail 1", "CXMail old mail 2"] {
        crate::db::folders::upsert(&conn, "a", name, Some("Theirs"), "other", Some("/"), false).unwrap();
    }
    assert_eq!(count(&conn, "SELECT count(*) FROM folders WHERE name LIKE 'CXMail old mail%'"), 1);
    assert_eq!(text(&conn, "SELECT display_name || ' ' || folder_type FROM folders WHERE name = 'CXMail old mail 1'").as_deref(), Some("Old Inbox old"));
}

#[test]
fn flags_on_old_mail_stay_on_this_mac() {
    let mut conn = db();
    msg(&conn, "a", "INBOX", 7, Some("<seven@heron.example>"));
    aside(&conn, "INBOX").unwrap();
    crate::db::pending_flags::enqueue(&mut conn, "a", "CXMail old mail 1", &[7], crate::db::pending_flags::Flag::Seen, true).unwrap();
    assert_eq!(count(&conn, "SELECT is_read FROM messages"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM pending_flags"), 0, "nothing is queued for a server");
}

#[test]
fn only_our_own_folders_count_as_old() {
    for name in ["CXMail old mail 1", "CXMail old mail 12"] {
        assert!(is_old(name) && check_on_server(name).is_err(), "{name}");
    }
    for name in ["INBOX", "CXMail old mail", "CXMail old mail ", "CXMail old mail x", "Old mail 1", "cxmail old mail 1"] {
        assert!(!is_old(name) && check_on_server(name).is_ok(), "{name}");
    }
}

/// A new column that names a folder is either moved, cleared, or listed here
/// with the reason it needs neither.
#[test]
fn every_column_that_names_a_folder_is_accounted_for() {
    let conn = db();
    crate::db::reply_read::create_tables(&conn).unwrap();
    let harmless = [
        "folders.folder_type",         // a kind, not a name
        "departed_emails.folder",      // where a mail that is gone used to be
        "send_proposal_items.folder",  // approved against the draft's own digest
    ];
    let columns: Vec<(String, String)> = conn
        .prepare(
            "SELECT m.name, p.name FROM sqlite_master m JOIN pragma_table_info(m.name) p
              WHERE m.type = 'table' AND p.name LIKE '%folder%' ORDER BY 1, 2",
        ).unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let moved = keyed_by_folder(&conn).unwrap();
    for (table, column) in columns {
        let known = (column == "folder_name" && moved.contains(&table))
            || POINTERS.iter().any(|(t, _, c)| *t == table && *c == column)
            || ABOUT_THE_SERVER.iter().any(|(t, c)| *t == table && *c == column)
            || harmless.contains(&format!("{table}.{column}").as_str());
        assert!(known, "{table}.{column} names a folder: decide in old_mail.rs what set_aside does with it");
    }
}

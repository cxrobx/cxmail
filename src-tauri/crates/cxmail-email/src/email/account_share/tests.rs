//! Two made-up Macs, a made-up Google and iCloud, and a courier that copies
//! files. One section per rule in `mod.rs`.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use super::seal::{open, seal, MAX_AGE};
use super::*;
use crate::db;

const KEY: &str = "8f0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d";
const OTHER_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const NOW: i64 = 1_800_000_000;
const DANA: &str = "dana@kestrel.example";
const CALENDAR: &str = "https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/calendar.calendarlist.readonly";

#[derive(Clone, Copy, PartialEq)]
enum State {
    Good,
    Revoked,
    Down,
}

/// Google and iCloud: which secret belongs to whom, and how each answers now.
#[derive(Default, Clone)]
struct World(Arc<Mutex<HashMap<String, (String, State)>>>);

impl World {
    fn set(&self, secret: &str, email: &str, state: State) {
        self.0.safe_lock().insert(secret.into(), (email.into(), state));
    }
    fn answer(&self, secret: &Secret, scopes: &str, tokens: bool) -> Tried {
        match self.0.safe_lock().get(secret.reveal()) {
            Some((email, State::Good)) => Tried::Works(Proof {
                email: email.clone(),
                tokens: tokens.then(|| Tokens {
                    access: Secret::new(format!("new-{}", secret.reveal())),
                    expires_at: NOW + 3600,
                    scopes: scopes.into(),
                }),
            }),
            Some((_, State::Down)) => Tried::Unclear("server is down".into()),
            _ => Tried::Refused,
        }
    }
}

impl Probe for World {
    async fn mail(&self, account: &Account, secret: &Secret) -> Tried {
        self.answer(secret, "https://mail.google.com/", account.provider == "gmail")
    }
    async fn calendar(&self, secret: &Secret) -> Tried {
        self.answer(secret, CALENDAR, true)
    }
}

#[derive(Default)]
struct Drawer {
    items: Mutex<HashMap<String, String>>,
    /// Writing this key fails, as a locked Keychain would.
    broken: Mutex<Option<String>>,
    /// Writing this key goes through and still fails, once: the file took it when
    /// the Keychain wouldn't.
    slips: Mutex<Option<String>>,
    /// CXMail is killed after this many more writes: nothing it does later
    /// happens, putting things back included.
    killed_after: Mutex<Option<usize>>,
    forgotten: Mutex<Vec<String>>,
}

impl Vault for Drawer {
    fn get(&self, key: &str) -> Result<Option<Secret>, AppError> {
        Ok(self.items.safe_lock().get(key).map(Secret::new))
    }
    fn put(&self, key: &str, value: &str) -> Result<(), AppError> {
        if self.broken.safe_lock().as_deref() == Some(key) {
            return Err(AppError::Keychain("locked".into()));
        }
        match self.killed_after.safe_lock().as_mut() {
            Some(0) => return Err(AppError::Keychain("not running".into())),
            Some(left) => *left -= 1,
            None => {}
        }
        self.items.safe_lock().insert(key.into(), value.into());
        if self.slips.safe_lock().take_if(|k| k == key).is_some() {
            return Err(AppError::Keychain("kept the old one".into()));
        }
        Ok(())
    }
    fn remove(&self, key: &str) -> Result<(), AppError> {
        if *self.killed_after.safe_lock() == Some(0) {
            return Err(AppError::Keychain("not running".into()));
        }
        self.items.safe_lock().remove(key);
        Ok(())
    }
    fn forget_copies(&self, keys: &[String]) {
        self.forgotten.safe_lock().extend_from_slice(keys);
    }
}

/// An empty mailbox. Eighty migrations take a while, so they run once.
static MAILBOX: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let conn = Connection::open_in_memory().unwrap();
    db::schema::initialize(&conn).unwrap();
    let file = std::env::temp_dir().join(format!("cxmail-share-{}.db", uuid::Uuid::new_v4()));
    conn.execute("VACUUM INTO ?1", [file.to_str().unwrap()]).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    bytes
});

struct TestMac {
    dir: PathBuf,
    db: Mutex<Connection>,
    vault: Drawer,
    world: World,
    pairing: Pairing,
    folders: Folders,
    now: i64,
    retries: Mutex<Retries>,
}

impl Drop for TestMac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl TestMac {
    fn new(world: &World, key: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cxmail-share-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // On disk, so the secrets test can read what was really written.
        std::fs::write(dir.join("cxmail.db"), &*MAILBOX).unwrap();
        let conn = Connection::open(dir.join("cxmail.db")).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        let folders = Folders::new(&dir);
        folders.create().unwrap();
        Self {
            dir,
            db: Mutex::new(conn),
            vault: Drawer::default(),
            world: world.clone(),
            pairing: Pairing::from_key(key).unwrap(),
            folders,
            now: NOW,
            retries: Default::default(),
        }
    }

    fn mac(&self) -> Mac<'_, Drawer, World> {
        self.mac_with(&self.world)
    }

    fn mac_with<'a, P: Probe>(&'a self, probe: &'a P) -> Mac<'a, Drawer, P> {
        Mac {
            db: &self.db,
            vault: &self.vault,
            probe,
            pairing: &self.pairing,
            folders: &self.folders,
            now: self.now,
            news: AtomicBool::new(false),
        }
    }

    /// Someone signs in here. What came of it, and whether that settles it.
    fn signed_in(&self, email: &str, new: bool) -> (Option<Outcome>, bool) {
        store::want(&self.db.safe_lock(), email, new).unwrap();
        self.offer()
    }

    /// The background pass over what is still to be offered.
    fn offer(&self) -> (Option<Outcome>, bool) {
        let (changes, fine) = self.mac().send_wanted().unwrap();
        assert!(fine);
        assert!(changes.len() < 2);
        let waiting = store::wanted(&self.db.safe_lock()).unwrap();
        (changes.first().map(|c| c.outcome), waiting.is_empty())
    }

    async fn asks(&self, email: &str) -> Asked {
        self.mac().ask(email).await.unwrap()
    }

    /// An account, signed in with `secret`.
    fn has(&self, email: &str, provider: &str, secret: &str) {
        let conn = self.db.safe_lock();
        conn.execute(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host, display_name)
             VALUES (?1, ?2, ?3, 'imap.kestrel.example', 'smtp.kestrel.example', 'Dana K')",
            [&uuid::Uuid::new_v4().to_string(), email, provider],
        )
        .unwrap();
        drop(conn);
        self.vault.put(&self.key(email, provider), secret).unwrap();
    }

    fn key(&self, email: &str, provider: &str) -> String {
        match provider {
            "gmail" => format!("gmail:{email}:refresh"),
            _ => format!("{provider}:{email}:password"),
        }
    }

    fn with_calendar(&self, email: &str, secret: &str) {
        self.vault.put(&format!("gmail:{email}:calendar:refresh"), secret).unwrap();
        self.vault.put(&format!("gmail:{email}:calendar:scopes"), CALENDAR).unwrap();
    }

    fn hide(&self, email: &str) {
        self.sql("UPDATE accounts SET hidden_from_aggregates = 1 WHERE email = ?1", email);
    }

    fn remove(&self, email: &str) {
        self.sql("DELETE FROM accounts WHERE email = ?1", email);
        self.vault.items.safe_lock().retain(|k, _| !k.contains(email));
        // The trigger uses the real clock. The tests keep their own.
        self.db
            .safe_lock()
            .execute("UPDATE account_share_removed SET at = ?1", [self.now])
            .unwrap();
    }

    fn sql(&self, sql: &str, email: &str) {
        self.db.safe_lock().execute(sql, [email]).unwrap();
    }

    fn secret(&self, email: &str) -> Option<String> {
        self.vault.items.safe_lock().get(&format!("gmail:{email}:refresh")).cloned()
    }

    fn emails(&self) -> Vec<String> {
        accounts::list(&self.db.safe_lock()).unwrap().into_iter().map(|a| a.email).collect()
    }

    fn event(&self, email: &str) -> Option<String> {
        store::log_entries(&self.db.safe_lock())
            .unwrap()
            .into_iter()
            .find(|e| e.email == email)
            .map(|e| e.event)
    }

    /// Everything a refused message must leave alone.
    fn snapshot(&self) -> (Vec<String>, Vec<(String, String)>) {
        let mut items: Vec<_> = self.vault.items.safe_lock().clone().into_iter().collect();
        items.sort();
        (self.emails(), items)
    }

    async fn take_in(&self) -> Vec<Outcome> {
        let mut retries = std::mem::take(&mut *self.retries.safe_lock());
        let changes = self.mac().take_in(&mut retries).await;
        *self.retries.safe_lock() = retries;
        changes.into_iter().map(|c| c.outcome).collect()
    }

    fn outgoing(&self) -> Vec<Vec<u8>> {
        let mut files: Vec<_> = std::fs::read_dir(self.folders.outbox())
            .unwrap()
            .map(|e| std::fs::read(e.unwrap().path()).unwrap())
            .collect();
        files.sort();
        files
    }

    fn receive_file(&self, data: &[u8]) {
        let name = format!("{}.cxshare", uuid::Uuid::new_v4());
        std::fs::write(self.folders.inbox().join(name), data).unwrap();
    }

    fn waiting(&self) -> usize {
        self.folders.arrived().len()
    }
}

fn carry(from: &TestMac, to: &TestMac) -> usize {
    let mut n = 0;
    for entry in std::fs::read_dir(from.folders.outbox()).unwrap() {
        let path = entry.unwrap().path();
        std::fs::rename(&path, to.folders.inbox().join(path.file_name().unwrap())).unwrap();
        n += 1;
    }
    n
}

fn pair() -> (World, TestMac, TestMac) {
    let world = World::default();
    let (a, b) = (TestMac::new(&world, KEY), TestMac::new(&world, KEY));
    (world, a, b)
}

fn blank() -> SharedAccount {
    SharedAccount {
        provider: String::new(),
        display_name: None,
        imap_host: String::new(),
        imap_port: 0,
        imap_security: String::new(),
        imap_username: None,
        smtp_host: String::new(),
        smtp_port: 0,
        smtp_security: String::new(),
        smtp_username: None,
        private: false,
        mail: Secret::new("x"),
        calendar: None,
    }
}

/// Carry both ways until nothing is moving.
async fn settle(a: &TestMac, b: &TestMac) -> (Vec<Outcome>, Vec<Outcome>) {
    let (mut on_a, mut on_b) = (Vec::new(), Vec::new());
    for _ in 0..6 {
        if carry(a, b) + carry(b, a) == 0 {
            return (on_a, on_b);
        }
        on_b.extend(b.take_in().await);
        on_a.extend(a.take_in().await);
    }
    panic!("the two Macs never stopped talking");
}

// ── The ordinary case ───────────────────────────────────────────────────────

#[tokio::test]
async fn signing_in_on_one_mac_adds_the_account_to_the_other() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "token-1");
    laptop.with_calendar(DANA, "cal-1");
    world.set("token-1", "Dana@kestrel.example", State::Good);
    world.set("cal-1", DANA, State::Good);

    assert_eq!(laptop.signed_in(DANA, true), (None, true));
    assert_eq!(laptop.event(DANA).as_deref(), Some("sent"));
    let (_, on_mini) = settle(&laptop, &mini).await;

    assert_eq!(on_mini, [Outcome::Added]);
    // As Google spells it, which is what an ordinary sign-in would store.
    let email = "Dana@kestrel.example";
    assert_eq!(mini.emails(), [email]);
    let account = store::find_account(&mini.db.safe_lock(), DANA).unwrap().unwrap();
    assert_eq!(account.display_name.as_deref(), Some("Dana K"));
    // Gmail's own servers, not what the message said.
    assert_eq!(account.imap_host, "imap.gmail.com");
    assert_eq!(account.smtp_host, "smtp.gmail.com");
    let items = mini.vault.items.safe_lock().clone();
    assert_eq!(items[&format!("gmail:{email}:refresh")], "token-1");
    // Its own access token, minted by the test.
    assert_eq!(items[&format!("gmail:{email}:access")], "new-token-1");
    assert_eq!(items[&format!("gmail:{email}:calendar:refresh")], "cal-1");
    assert_eq!(items[&format!("gmail:{email}:calendar:scopes")], CALENDAR);
    // And the laptop hears how it went.
    assert_eq!(laptop.event(DANA).as_deref(), Some("other:added"));
}

#[tokio::test]
async fn a_dead_sign_in_asks_and_is_repaired() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "dead");
    mini.has(DANA, "gmail", "alive");
    world.set("dead", DANA, State::Revoked);
    world.set("alive", DANA, State::Good);
    let id = store::find_account(&laptop.db.safe_lock(), DANA).unwrap().unwrap().id;

    assert!(matches!(laptop.asks(DANA).await, Asked::Sent(_)));
    let (on_laptop, on_mini) = settle(&laptop, &mini).await;

    assert_eq!((on_laptop, on_mini), (vec![Outcome::Repaired], vec![]));
    assert_eq!(laptop.secret(DANA).as_deref(), Some("alive"));
    // The same account, so its mail stays attached.
    assert_eq!(store::find_account(&laptop.db.safe_lock(), DANA).unwrap().unwrap().id, id);
    assert_eq!(mini.event(DANA).as_deref(), Some("other:repaired"));
    // Local tools read the old file first, so its copies go.
    assert!(laptop.vault.forgotten.safe_lock().contains(&format!("gmail:{DANA}:refresh")));
}

#[tokio::test]
async fn icloud_passwords_travel_too() {
    let (world, laptop, mini) = pair();
    laptop.has("dana@icloud.example", "icloud", "abcd-efgh");
    world.set("abcd-efgh", "dana@icloud.example", State::Good);
    laptop.mac().send("dana@icloud.example").unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::Added]);
    let items = mini.vault.items.safe_lock().clone();
    assert_eq!(items.len(), 1);
    assert_eq!(items["icloud:dana@icloud.example:password"], "abcd-efgh");
}

#[tokio::test]
async fn a_calendar_alone_can_be_connected_or_repaired() {
    let (world, laptop, mini) = pair();
    for (mac, secret) in [(&laptop, "token-1"), (&mini, "token-2")] {
        mac.has(DANA, "gmail", secret);
        world.set(secret, DANA, State::Good);
    }
    laptop.mac().send(DANA).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::AlreadyWorks]);
    // Connected on the laptop later, and the mini gets it without being asked.
    laptop.with_calendar(DANA, "cal-1");
    world.set("cal-1", DANA, State::Good);
    assert_eq!(laptop.signed_in(DANA, false), (None, true));
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::CalendarConnected]);
    assert_eq!(mini.secret(DANA).as_deref(), Some("token-2"));

    // Later the mini's calendar grant dies. It asks, though its mail works.
    mini.with_calendar(DANA, "cal-dead");
    assert!(matches!(mini.asks(DANA).await, Asked::Sent(_)));
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::CalendarConnected]);
    assert_eq!(
        mini.vault.items.safe_lock()[&format!("gmail:{DANA}:calendar:refresh")],
        "cal-1"
    );
}

#[tokio::test]
async fn a_calendar_that_cant_be_checked_yet_is_finished_later() {
    let (world, laptop, mut mini) = pair();
    laptop.has(DANA, "gmail", "token-1");
    laptop.with_calendar(DANA, "cal-1");
    world.set("token-1", DANA, State::Good);
    world.set("cal-1", DANA, State::Down);
    laptop.mac().send(DANA).unwrap();
    carry(&laptop, &mini);
    assert_eq!(mini.take_in().await, [Outcome::Added]);
    assert_eq!(mini.waiting(), 1);
    world.set("cal-1", DANA, State::Good);
    mini.now += 61;
    assert_eq!(mini.take_in().await, [Outcome::CalendarConnected]);
    assert_eq!(mini.waiting(), 0);
}

/// Sign in, then connect the calendar before the courier has been round.
#[tokio::test]
async fn a_calendar_connected_while_the_account_is_on_its_way_follows_it() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "token-1");
    world.set("token-1", DANA, State::Good);
    world.set("cal-1", DANA, State::Good);
    assert_eq!(laptop.signed_in(DANA, true), (None, true));
    laptop.with_calendar(DANA, "cal-1");
    // It waits until the other Mac says it has the account.
    assert_eq!(laptop.signed_in(DANA, false), (None, false));
    assert_eq!(laptop.outgoing().len(), 1);
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::Added]);
    assert_eq!(laptop.offer(), (None, true), "nobody has to ask again");
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::CalendarConnected]);
}

/// A laptop left in a drawer. Nothing may wait for its answer for ever, and
/// Settings must not go on saying "Sent".
#[tokio::test]
async fn what_the_other_mac_never_picked_up_is_given_up() {
    let (world, mut laptop, mini) = pair();
    laptop.has(DANA, "gmail", "token-1");
    world.set("token-1", DANA, State::Good);
    laptop.signed_in(DANA, true);
    laptop.with_calendar(DANA, "cal-1");
    laptop.now += MAX_AGE;
    laptop.mac().sweep().unwrap();
    assert_eq!(laptop.signed_in(DANA, false), (None, false), "it may still get there");
    laptop.now += 1;
    let mac = laptop.mac();
    mac.sweep().unwrap();
    assert!(mac.news.load(Ordering::Relaxed));
    assert_eq!(laptop.event(DANA).as_deref(), Some("expired"));
    assert_eq!(laptop.offer(), (None, true), "nothing left to wait for");
    let mac = laptop.mac();
    mac.sweep().unwrap();
    assert!(!mac.news.load(Ordering::Relaxed), "said once");
    // Sending it again brings the calendar along.
    std::fs::remove_dir_all(laptop.folders.outbox()).unwrap();
    laptop.folders.create().unwrap();
    laptop.now = NOW;
    world.set("cal-1", DANA, State::Good);
    laptop.mac().send(DANA).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::Added]);
    assert!(mini.vault.items.safe_lock().contains_key(&format!("gmail:{DANA}:calendar:refresh")));
}

/// Settings shows the last event, so every one of them has to reach it.
#[tokio::test]
async fn an_answer_from_the_other_mac_is_news() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "token");
    world.set("token", DANA, State::Good);
    laptop.mac().send(DANA).unwrap();
    carry(&laptop, &mini);
    mini.take_in().await;
    let mac = laptop.mac();
    assert_eq!(mac.take_in(&mut Retries::default()).await, []);
    assert!(!mac.news.load(Ordering::Relaxed), "nothing came");
    carry(&mini, &laptop);
    assert_eq!(mac.take_in(&mut Retries::default()).await, []);
    assert!(mac.news.load(Ordering::Relaxed));
}

/// Turning sharing on ends every ticked box, in the other tests too.
static ROUNDS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// The box on the sign-in screen, all the way to the background pass.
#[test]
fn a_sign_in_is_offered_only_with_the_box_ticked() {
    let _round = ROUNDS.read().unwrap();
    let mac = TestMac::new(&World::default(), KEY);
    let save = |email: &str, share: bool| {
        let shared = SharedAccount { provider: "gmail".into(), ..blank() };
        let account = new_account(email, &shared).unwrap().unwrap();
        let items = [(format!("gmail:{email}:refresh"), Secret::new("token"))];
        save_in(&mac.vault, &mac.db, &account, &items, Share::ticked(share)).unwrap()
    };
    let wanted = || store::wanted(&mac.db.safe_lock()).unwrap();
    let first = save("box@kestrel.example", true);
    save("unticked@kestrel.example", false);
    assert_eq!(wanted(), [("box@kestrel.example".to_string(), true)]);
    // The box unticked the second time takes the first answer back.
    assert_eq!(save("box@kestrel.example", false), first);
    assert_eq!(wanted(), []);
    // No longer new. An existing account can only be repaired there.
    save("box@kestrel.example", true);
    assert_eq!(wanted(), [("box@kestrel.example".to_string(), false)]);
}

/// The box was ticked for one Mac, and Google's page stayed open until sharing
/// was on with another.
#[test]
fn rule_5_a_ticked_box_is_not_for_the_next_mac() {
    let _round = ROUNDS.write().unwrap();
    let mac = TestMac::new(&World::default(), KEY);
    let shared = SharedAccount { provider: "gmail".into(), ..blank() };
    let account = new_account(DANA, &shared).unwrap().unwrap();
    let items = [(format!("gmail:{DANA}:refresh"), Secret::new("token"))];
    let ticked = Share::ticked(true);
    start_over(&mac.db.safe_lock()).unwrap();
    save_in(&mac.vault, &mac.db, &account, &items, ticked).unwrap();
    assert_eq!(mac.emails(), [DANA]);
    assert_eq!(store::wanted(&mac.db.safe_lock()).unwrap(), []);
    save_in(&mac.vault, &mac.db, &account, &items, Share::ticked(true)).unwrap();
    assert_eq!(store::wanted(&mac.db.safe_lock()).unwrap().len(), 1);
}

/// The password a person typed was checked against the servers they typed. It
/// must never be left beside other servers, or the other way round.
#[test]
fn a_sign_in_and_its_servers_are_saved_together_or_not_at_all() {
    let _round = ROUNDS.read().unwrap();
    let mac = TestMac::new(&World::default(), KEY);
    let account = |host: &str| {
        let shared = SharedAccount {
            provider: "imap".into(),
            imap_host: host.into(),
            smtp_host: host.into(),
            imap_port: 993,
            smtp_port: 465,
            imap_security: "implicit".into(),
            smtp_security: "implicit".into(),
            ..blank()
        };
        new_account(DANA, &shared).unwrap().unwrap()
    };
    let key = format!("imap:{DANA}:password");
    let save = |host: &str, password: &str| {
        let items = [(key.clone(), Secret::new(password))];
        save_in(&mac.vault, &mac.db, &account(host), &items, Share::ticked(true))
    };
    let now = || {
        let saved = store::find_account(&mac.db.safe_lock(), DANA).unwrap();
        (saved.map(|a| a.imap_host), mac.vault.items.safe_lock().get(&key).cloned())
    };
    *mac.vault.broken.safe_lock() = Some(key.clone());
    assert!(save("one.example", "first").is_err());
    assert_eq!(now(), (None, None));
    *mac.vault.broken.safe_lock() = None;
    save("one.example", "first").unwrap();
    store::unwant(&mac.db.safe_lock(), DANA).unwrap();
    let before = now();
    // The Keychain won't take the new one.
    *mac.vault.broken.safe_lock() = Some(key.clone());
    assert!(save("two.example", "second").is_err());
    assert_eq!(now(), before);
    *mac.vault.broken.safe_lock() = None;
    // Only the file does.
    *mac.vault.slips.safe_lock() = Some(key.clone());
    assert!(save("two.example", "second").is_err());
    assert_eq!(now(), before);
    // The Keychain does and the database doesn't.
    mac.db
        .safe_lock()
        .execute_batch(
            "CREATE TEMP TRIGGER full BEFORE UPDATE ON accounts
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
    assert!(save("two.example", "second").is_err());
    assert_eq!(now(), before);
    assert_eq!(store::wanted(&mac.db.safe_lock()).unwrap(), [], "and nothing is offered");
}

/// The other Mac waits for the answer, so it comes even when the first try fails.
#[tokio::test]
async fn an_answer_that_could_not_be_left_is_left_later() {
    let (world, laptop, mut mini) = pair();
    laptop.has(DANA, "gmail", "token");
    world.set("token", DANA, State::Good);
    laptop.mac().send(DANA).unwrap();
    carry(&laptop, &mini);
    std::fs::remove_dir(mini.folders.outbox()).unwrap();
    assert_eq!(mini.take_in().await, [Outcome::Added], "the window hears about it");
    assert_eq!(mini.waiting(), 1);
    mini.folders.create().unwrap();
    mini.now += 61;
    mini.take_in().await;
    assert_eq!(mini.waiting(), 0);
    assert_eq!(mini.secret(DANA).as_deref(), Some("token"));
    settle(&laptop, &mini).await;
    assert!(store::is_there(&laptop.db.safe_lock(), DANA).unwrap());
    assert_eq!(laptop.event(DANA).as_deref(), Some("other:already_works"));
}

// ── 1. A sign-in that works is never replaced ───────────────────────────────

#[tokio::test]
async fn rule_1_a_working_sign_in_is_never_replaced() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "theirs");
    mini.has(DANA, "gmail", "mine");
    laptop.with_calendar(DANA, "cal-theirs");
    mini.with_calendar(DANA, "cal-mine");
    for secret in ["theirs", "mine", "cal-theirs", "cal-mine"] {
        world.set(secret, DANA, State::Good);
    }
    let before = mini.snapshot();
    for way in ["signed in", "by name", "again"] {
        match way {
            "by name" => laptop.mac().send(DANA).unwrap(),
            _ => assert_eq!(laptop.signed_in(DANA, way == "signed in"), (None, true)),
        }
        assert_eq!(settle(&laptop, &mini).await.1, [Outcome::AlreadyWorks], "{way}");
        assert_eq!(mini.snapshot(), before, "{way}");
    }
    // One that works doesn't ask for another either.
    assert_eq!(mini.asks(DANA).await, Asked::NoNeed);
}

/// Connecting a calendar was cut short, so CXMail has no record of what the
/// sign-in allows and shows it as not connected. Google still knows it.
#[tokio::test]
async fn rule_1_a_calendar_without_its_record_still_counts_if_it_works() {
    let (world, laptop, mini) = pair();
    for (mac, mail, cal) in [(&laptop, "theirs", "cal-theirs"), (&mini, "mine", "cal-mine")] {
        mac.has(DANA, "gmail", mail);
        mac.with_calendar(DANA, cal);
        world.set(mail, DANA, State::Good);
        world.set(cal, DANA, State::Good);
    }
    mini.vault.remove(&format!("gmail:{DANA}:calendar:scopes")).unwrap();
    let before = mini.snapshot();
    laptop.mac().send(DANA).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::AlreadyWorks]);
    assert_eq!(mini.snapshot(), before);
    // Nothing syncs that calendar, so the launch has to look for it.
    assert_eq!(mini.mac().dead_calendars().unwrap(), [DANA]);
    assert_eq!(mini.asks(DANA).await, Asked::NoNeed);
    world.set("cal-mine", DANA, State::Revoked);
    assert!(matches!(mini.asks(DANA).await, Asked::Sent(_)));
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::CalendarConnected]);
    assert!(mini.mac().dead_calendars().unwrap().is_empty());
}

/// Stands in for a person signing in while the servers are being asked.
struct SignsInMeanwhile<'a> {
    mac: &'a TestMac,
}

impl Probe for SignsInMeanwhile<'_> {
    async fn mail(&self, account: &Account, secret: &Secret) -> Tried {
        let answer = self.mac.world.mail(account, secret).await;
        if secret.reveal() == "theirs" {
            if self.mac.emails().is_empty() {
                self.mac.has(DANA, "gmail", "fresh");
            }
            self.mac.vault.put(&format!("gmail:{DANA}:refresh"), "fresh").unwrap();
        }
        answer
    }
    async fn calendar(&self, secret: &Secret) -> Tried {
        self.mac.world.calendar(secret).await
    }
}

#[tokio::test]
async fn rule_1_signing_in_by_hand_wins_over_one_being_checked() {
    for already_here in [true, false] {
        let (world, laptop, mini) = pair();
        laptop.has(DANA, "gmail", "theirs");
        if already_here {
            mini.has(DANA, "gmail", "dead");
        }
        world.set("theirs", DANA, State::Good);
        world.set("fresh", DANA, State::Good);
        laptop.mac().send(DANA).unwrap();
        carry(&laptop, &mini);
        let probe = SignsInMeanwhile { mac: &mini };
        let mac = mini.mac_with(&probe);
        assert_eq!(mac.take_in(&mut Retries::default()).await, []);
        assert_eq!(mini.secret(DANA).as_deref(), Some("fresh"));
        // Looked at again, the fresh one works, and that settles it.
        assert_eq!(mini.take_in().await, [Outcome::AlreadyWorks]);
        assert_eq!(mini.secret(DANA).as_deref(), Some("fresh"));
    }
}

// ── 2. Saved only after it was tried, and for the right address ─────────────

#[tokio::test]
async fn rule_2_only_a_tried_sign_in_for_that_address_is_saved() {
    for (state, belongs_to, expected) in [
        (State::Revoked, DANA, Outcome::DoesntWork),
        (State::Good, "lee@kestrel.example", Outcome::WrongAddress),
    ] {
        for already_here in [true, false] {
            let (world, laptop, mini) = pair();
            laptop.has(DANA, "gmail", "theirs");
            laptop.with_calendar(DANA, "cal-1");
            world.set("cal-1", DANA, State::Good);
            if already_here {
                mini.has(DANA, "gmail", "dead");
            }
            world.set("theirs", belongs_to, state);
            let before = mini.snapshot();
            laptop.mac().send(DANA).unwrap();
            assert_eq!(settle(&laptop, &mini).await.1, [expected]);
            assert_eq!(mini.snapshot(), before);
            assert_eq!(laptop.event(DANA), Some(format!("other:{}", expected.name())));
        }
    }
}

#[tokio::test]
async fn rule_2_a_calendar_must_be_for_that_address_too() {
    let (world, laptop, mini) = pair();
    for mac in [&laptop, &mini] {
        mac.has(DANA, "gmail", "token");
    }
    laptop.with_calendar(DANA, "cal-1");
    world.set("token", DANA, State::Good);
    world.set("cal-1", "lee@kestrel.example", State::Good);
    let before = mini.snapshot();
    laptop.mac().send(DANA).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::WrongAddress]);
    assert_eq!(mini.snapshot(), before);
}

#[tokio::test]
async fn rule_2_a_password_only_goes_to_the_server_it_was_used_with() {
    let (world, laptop, mini) = pair();
    for (mac, secret) in [(&laptop, "theirs"), (&mini, "dead")] {
        mac.has(DANA, "imap", secret);
    }
    world.set("theirs", DANA, State::Good);
    let before = mini.snapshot();
    // The outgoing server gets the same password.
    for (column, value) in [
        ("imap_host", "'imap.elsewhere.example'"),
        ("smtp_host", "'smtp.elsewhere.example'"),
        ("imap_port", "1993"),
        ("smtp_port", "465"),
        ("smtp_security", "'implicit'"),
        ("imap_username", "'someone'"),
        ("smtp_username", "'someone'"),
    ] {
        let was: rusqlite::types::Value = mini
            .db
            .safe_lock()
            .query_row(&format!("SELECT {column} FROM accounts"), [], |r| r.get(0))
            .unwrap();
        mini.sql(&format!("UPDATE accounts SET {column} = {value} WHERE email = ?1"), DANA);
        laptop.mac().send(DANA).unwrap();
        assert_eq!(settle(&laptop, &mini).await.1, [Outcome::SetUpDifferently], "{column}");
        assert_eq!(mini.snapshot(), before, "{column}");
        let sql = format!("UPDATE accounts SET {column} = ?1");
        mini.db.safe_lock().execute(&sql, [was]).unwrap();
    }
    laptop.mac().send(DANA).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::Repaired], "the same on both again");
}

/// Someone signs in to another server while the old one is being asked, with the
/// password they have always used. Everything about the password still matches.
#[tokio::test]
async fn rule_2_a_repair_is_for_the_account_that_was_looked_at() {
    struct MovesMeanwhile<'a>(&'a TestMac, &'static str);
    impl Probe for MovesMeanwhile<'_> {
        async fn mail(&self, account: &Account, secret: &Secret) -> Tried {
            let answer = self.0.world.mail(account, secret).await;
            if secret.reveal() == "theirs" {
                self.0.sql(self.1, DANA);
            }
            answer
        }
        async fn calendar(&self, secret: &Secret) -> Tried {
            let answer = self.0.world.calendar(secret).await;
            if secret.reveal() == "cal-theirs" {
                self.0.sql(self.1, DANA);
            }
            answer
        }
    }
    let moved = "UPDATE accounts SET smtp_host = 'smtp.elsewhere.example' WHERE email = ?1";
    let another = "UPDATE accounts SET id = 'another' WHERE email = ?1";
    for (provider, mine, change) in
        [("imap", "dead", moved), ("imap", "dead", another), ("gmail", "works", another)]
    {
        let (world, laptop, mini) = pair();
        laptop.has(DANA, provider, "theirs");
        mini.has(DANA, provider, mine);
        world.set("theirs", DANA, State::Good);
        world.set("works", DANA, State::Good);
        if provider == "gmail" {
            laptop.with_calendar(DANA, "cal-theirs");
            world.set("cal-theirs", DANA, State::Good);
        }
        let before = mini.snapshot();
        laptop.mac().send(DANA).unwrap();
        carry(&laptop, &mini);
        let probe = MovesMeanwhile(&mini, change);
        assert_eq!(mini.mac_with(&probe).take_in(&mut Retries::default()).await, []);
        assert_eq!(mini.snapshot(), before, "{provider} {change}");
        assert_eq!(mini.waiting(), 1, "looked at again later");
    }
}

/// A sign-in is several items. Killed between any two of them, CXMail has to
/// find the message still unfinished, not a sign-in that only looks whole.
#[tokio::test]
async fn rule_2_a_save_cut_short_is_finished_next_time() {
    for already_here in [true, false] {
        for writes in 0..7 {
            let (world, laptop, mut mini) = pair();
            laptop.has(DANA, "gmail", "theirs");
            laptop.with_calendar(DANA, "cal-1");
            world.set("theirs", DANA, State::Good);
            world.set("cal-1", DANA, State::Good);
            if already_here {
                mini.has(DANA, "gmail", "dead");
                // An old calendar that looks whole, so only the order saves us.
                mini.with_calendar(DANA, "cal-dead");
                let scopes = format!("{CALENDAR} openid");
                mini.vault.put(&format!("gmail:{DANA}:calendar:scopes"), &scopes).unwrap();
            }
            laptop.mac().send(DANA).unwrap();
            carry(&laptop, &mini);
            *mini.vault.killed_after.safe_lock() = Some(writes);
            mini.take_in().await;
            // What local tools would read first is gone before anything is saved,
            // because nothing comes back for it.
            assert!(mini.vault.forgotten.safe_lock().contains(&format!("gmail:{DANA}:refresh")));
            // It runs again.
            *mini.vault.killed_after.safe_lock() = None;
            *mini.retries.safe_lock() = Retries::default();
            mini.now += 61;
            mini.take_in().await;
            let case = format!("{writes} writes, already here: {already_here}");
            let items = mini.vault.items.safe_lock().clone();
            let prefix = format!("gmail:{DANA}");
            for (name, value) in [
                ("refresh", "theirs"),
                ("access", "new-theirs"),
                ("calendar:refresh", "cal-1"),
                ("calendar:access", "new-cal-1"),
                ("calendar:scopes", CALENDAR),
            ] {
                let got = items.get(&format!("{prefix}:{name}")).map(String::as_str);
                assert_eq!(got, Some(value), "{name} after {case}");
            }
            assert_eq!(items.len(), 7, "{case}");
            assert_eq!(mini.emails(), [DANA], "{case}");
            assert_eq!(mini.waiting(), 0, "{case}");
        }
    }
}

/// Someone signs in again, to another server, while the old password is being
/// tried for an answer. The new password must not go out with the old server.
#[tokio::test]
async fn rule_2_an_answer_never_mixes_two_sign_ins() {
    struct MovesMeanwhile<'a>(&'a TestMac);
    impl Probe for MovesMeanwhile<'_> {
        async fn mail(&self, account: &Account, secret: &Secret) -> Tried {
            self.0.sql("UPDATE accounts SET imap_host = 'new.example' WHERE email = ?1", DANA);
            self.0.vault.put(&format!("imap:{DANA}:password"), "new").unwrap();
            self.0.world.mail(account, secret).await
        }
        async fn calendar(&self, secret: &Secret) -> Tried {
            self.0.world.calendar(secret).await
        }
    }
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "imap", "dead");
    mini.has(DANA, "imap", "old");
    world.set("old", DANA, State::Good);
    laptop.mac().ask(DANA).await.unwrap();
    carry(&laptop, &mini);
    let probe = MovesMeanwhile(&mini);
    mini.mac_with(&probe).take_in(&mut Retries::default()).await;
    let sent = open(&laptop.pairing, &mini.outgoing()[0], NOW).unwrap();
    let Body::Repair { account } = sent.body else { panic!("not a repair") };
    assert_eq!(
        (account.imap_host.as_str(), account.mail.reveal()),
        ("imap.kestrel.example", "old")
    );
}

#[tokio::test]
async fn rule_2_a_save_that_fails_halfway_is_undone() {
    for already_here in [true, false] {
        let (world, laptop, mut mini) = pair();
        laptop.has(DANA, "gmail", "theirs");
        world.set("theirs", DANA, State::Good);
        if already_here {
            mini.has(DANA, "gmail", "dead");
        }
        let before = mini.snapshot();
        *mini.vault.broken.safe_lock() = Some(format!("gmail:{DANA}:expires"));
        laptop.mac().send(DANA).unwrap();
        carry(&laptop, &mini);
        assert_eq!(mini.take_in().await, []);
        assert_eq!(mini.snapshot(), before);
        // The Keychain opens again, and the same message goes through.
        *mini.vault.broken.safe_lock() = None;
        mini.now += 61;
        let expected = if already_here { Outcome::Repaired } else { Outcome::Added };
        assert_eq!(mini.take_in().await, [expected]);
    }
}

// ── 3. Nothing unsealed anywhere ────────────────────────────────────────────

static LOGGED: LazyLock<Mutex<String>> = LazyLock::new(Default::default);

struct Capture;
impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LOGGED.safe_lock().push_str(&format!("{}\n", record.args()));
    }
    fn flush(&self) {}
}

#[tokio::test]
async fn rule_3_no_sign_in_is_ever_written_unsealed() {
    log::set_logger(&Capture).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    const MARK: &str = "SECRETMARK";
    let (world, laptop, mini) = pair();
    let ours = |n: &str| format!("{MARK}-{n}");
    laptop.has(DANA, "gmail", &ours("mail"));
    laptop.with_calendar(DANA, &ours("calendar"));
    laptop.has("lee@icloud.example", "icloud", &ours("password"));
    laptop.has("sam@kestrel.example", "gmail", &ours("dead"));
    mini.has("sam@kestrel.example", "gmail", &ours("alive"));
    world.set(&ours("mail"), DANA, State::Good);
    world.set(&ours("calendar"), DANA, State::Good);
    world.set(&ours("password"), "lee@icloud.example", State::Down);
    world.set(&ours("alive"), "sam@kestrel.example", State::Good);

    laptop.signed_in(DANA, true);
    laptop.mac().send("lee@icloud.example").unwrap();
    laptop.mac().ask("sam@kestrel.example").await.unwrap();
    // Every state a file can be in: posted, waiting to be retried, refused.
    let mut disk = Vec::new();
    let mut sweep = |mac: &TestMac| {
        for dir in [mac.dir.clone(), mac.folders.inbox(), mac.folders.outbox()] {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                if entry.path().is_file() {
                    disk.extend(std::fs::read(entry.path()).unwrap());
                }
            }
        }
    };
    for file in laptop.outgoing() {
        let mut altered = file.clone();
        *altered.last_mut().unwrap() ^= 1;
        mini.receive_file(&altered);
    }
    let mut said = String::new();
    for _ in 0..4 {
        sweep(&laptop);
        carry(&laptop, &mini);
        said += &format!("{:?}", mini.take_in().await);
        sweep(&mini);
        carry(&mini, &laptop);
        said += &format!("{:?}", laptop.take_in().await);
    }
    *mini.vault.broken.safe_lock() = Some(format!("gmail:{DANA}:refresh"));
    let e = mini.vault.put(&format!("gmail:{DANA}:refresh"), MARK).unwrap_err();
    // The things a panic or a log line could print.
    let packed =
        laptop.mac().pack(&store::find_account(&laptop.db.safe_lock(), DANA).unwrap().unwrap());
    let message = seal::new_message(
        &laptop.pairing,
        DANA,
        Body::Repair { account: packed.unwrap() },
        NOW,
    );
    said += &format!("{e} {message:?} {:?}", laptop.pairing);
    for mac in [&laptop, &mini] {
        said += &serde_json::to_string(&store::log_entries(&mac.db.safe_lock()).unwrap()).unwrap();
    }

    assert_eq!(laptop.secret("sam@kestrel.example"), Some(ours("alive")), "the run did its job");
    assert!(!String::from_utf8_lossy(&disk).contains(MARK), "on disk");
    let logged = LOGGED.safe_lock().clone();
    assert!(logged.contains("account sharing"), "the log was captured");
    assert!(!logged.contains(MARK), "in the log");
    assert!(!said.contains(MARK), "in output");
    assert!(!said.contains(KEY) && !logged.contains(KEY), "the pairing key");
}

#[test]
fn rule_3_the_folders_are_private_to_this_user() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::default();
    let mac = TestMac::new(&world, KEY);
    mac.has(DANA, "gmail", "token");
    mac.mac().send(DANA).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&mac.folders.outbox()), 0o700);
    assert_eq!(mode(&mac.folders.inbox()), 0o700);
    let file = std::fs::read_dir(mac.folders.outbox()).unwrap().next().unwrap().unwrap();
    assert_eq!(mode(&file.path()), 0o600);
    mac.folders.remove().unwrap();
    assert!(!mac.dir.join("AccountShare").exists());
    mac.folders.remove().unwrap();
    // Turned off: a send that was already on its way leaves nothing behind.
    assert!(mac.mac().send(DANA).is_err());
    assert!(!mac.dir.join("AccountShare").exists());
}

// ── 4. Altered, foreign and replayed files ──────────────────────────────────

#[tokio::test]
async fn rule_4_a_file_that_isnt_exactly_ours_is_refused() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "token");
    world.set("token", DANA, State::Good);
    laptop.mac().send(DANA).unwrap();
    let good = laptop.outgoing().remove(0);
    let before = mini.snapshot();

    // Every single byte matters.
    for i in 0..good.len() {
        let mut altered = good.clone();
        altered[i] ^= 0x20;
        assert!(open(&mini.pairing, &altered, NOW).is_err(), "byte {i}");
    }
    let stranger = TestMac::new(&world, OTHER_KEY);
    stranger.has(DANA, "gmail", "token");
    stranger.mac().send(DANA).unwrap();
    let bad = [
        good[..good.len() - 1].to_vec(),
        good[..20].to_vec(),
        Vec::new(),
        b"CXSHARE1".to_vec(),
        vec![b'x'; 70_000],
        stranger.outgoing().remove(0),
    ];
    for data in &bad {
        mini.receive_file(data);
    }
    // A link to something else, and a folder with the right ending.
    std::os::unix::fs::symlink("/etc/hosts", mini.folders.inbox().join("link.cxshare")).unwrap();
    assert_eq!(mini.take_in().await, []);
    assert_eq!(mini.waiting(), 0, "all thrown away");
    assert_eq!(mini.snapshot(), before);
    assert_eq!(mini.outgoing().len(), 0, "and nobody is told anything");
    assert_eq!(mini.event("").as_deref(), Some("unopened"));

    mini.receive_file(&good);
    assert_eq!(mini.take_in().await, [Outcome::Added], "the untouched one is fine");
}

#[tokio::test]
async fn rule_4_a_used_file_does_nothing_the_second_time() {
    let (world, laptop, mut mini) = pair();
    laptop.has(DANA, "gmail", "token");
    world.set("token", DANA, State::Good);
    laptop.mac().send(DANA).unwrap();
    let copy = laptop.outgoing().remove(0);
    settle(&laptop, &mini).await;
    // Even once nothing else would stop it from being used.
    mini.remove(DANA);
    mini.sql("DELETE FROM account_share_removed WHERE email = ?1", DANA);
    let before = mini.snapshot();
    mini.receive_file(&copy);
    assert_eq!(mini.take_in().await, []);
    assert_eq!(mini.snapshot(), before);
    // Until it is too old to be accepted at all, and after that too.
    for days in [13, 15, 40] {
        mini.now = NOW + days * 86_400;
        // Taking in something else is when old ids are forgotten.
        let other = seal::new_message(&laptop.pairing, "lee@kestrel.example", Body::Ask, mini.now);
        mini.receive_file(&seal(&laptop.pairing, &other).unwrap());
        assert_eq!(mini.take_in().await, [Outcome::NotHere]);
        assert_eq!(store::last_heard(&mini.db.safe_lock()).unwrap(), Some(mini.now));
        mini.receive_file(&copy);
        assert_eq!(mini.take_in().await, [], "after {days} days");
        assert_eq!(mini.snapshot(), before);
    }
}

#[tokio::test]
async fn rule_4_a_file_sent_back_to_its_sender_is_refused() {
    let (world, laptop, _) = pair();
    laptop.has(DANA, "gmail", "token");
    world.set("token", DANA, State::Good);
    laptop.mac().send(DANA).unwrap();
    let own = laptop.outgoing().remove(0);
    assert_eq!(open(&laptop.pairing, &own, NOW), Err(Rejected::Ours));
    // It stays that way after a restart.
    let again = Pairing::from_item(&laptop.pairing.to_item()).unwrap();
    assert_eq!(open(&again, &own, NOW), Err(Rejected::Ours));
}

#[test]
fn rule_4_old_messages_expire() {
    let (a, b) = (Pairing::from_key(KEY).unwrap(), Pairing::from_key(KEY).unwrap());
    let at = |now| seal(&a, &seal::new_message(&a, DANA, Body::Ask, now)).unwrap();
    assert!(open(&b, &at(NOW - MAX_AGE), NOW).is_ok());
    assert_eq!(open(&b, &at(NOW - MAX_AGE - 1), NOW), Err(Rejected::Expired));
    assert!(open(&b, &at(NOW + 120), NOW).is_ok(), "clocks differ a little");
    assert_eq!(open(&b, &at(NOW + 600), NOW), Err(Rejected::FromTheFuture));
}

#[test]
fn only_our_own_old_files_are_swept_away() {
    let mac = TestMac::new(&World::default(), KEY);
    let names = ["old.cxshare", "old.cxshare.part", "new.cxshare", "taxes.pdf"];
    for name in names {
        let path = mac.folders.inbox().join(name);
        let file = std::fs::File::create(&path).unwrap();
        if name != "new.cxshare" {
            let day = std::time::Duration::from_secs(86_400);
            file.set_modified(std::time::SystemTime::now() - 20 * day).unwrap();
        }
    }
    mac.folders.sweep(chrono::Utc::now().timestamp());
    let left = names.map(|n| mac.folders.inbox().join(n).exists());
    assert_eq!(left, [false, false, true, true]);
    // A link in place of a folder leads somewhere that isn't ours to tidy.
    mac.folders.remove().unwrap();
    std::fs::create_dir_all(mac.folders.outbox()).unwrap();
    std::os::unix::fs::symlink(&mac.dir, mac.folders.inbox()).unwrap();
    assert!(!mac.folders.ready());
    assert!(mac.folders.create().unwrap_err().to_string().contains("is a link"));
}

#[test]
fn only_a_full_strength_key_pairs_two_macs() {
    for bad in ["", "abc", &KEY[1..], &format!("{KEY}00"), &KEY.replace('8', "z")] {
        assert!(Pairing::from_key(bad).is_err(), "{bad:?}");
    }
    let (a, b) = (Pairing::from_key(KEY).unwrap(), Pairing::from_key(&KEY.to_uppercase()).unwrap());
    assert_eq!(a.check_code(), b.check_code(), "the same on both Macs");
    assert_eq!(a.check_code().len(), 6);
    assert_ne!(a.check_code(), Pairing::from_key(OTHER_KEY).unwrap().check_code());
    assert!(!KEY.contains(&a.check_code()));
    assert!(Pairing::from_item(KEY).is_err(), "a pairing names its Mac");
}

// ── 5. Hidden and outreach accounts ─────────────────────────────────────────

#[tokio::test]
async fn rule_5_a_hidden_or_outreach_account_is_never_added() {
    for column in ["hidden_from_aggregates", "campaign_sender"] {
        let (world, laptop, mini) = pair();
        laptop.has(DANA, "gmail", "token");
        world.set("token", DANA, State::Good);
        laptop.sql(&format!("UPDATE accounts SET {column} = 1 WHERE email = ?1"), DANA);
        // This Mac won't send it, whoever asks.
        assert!(laptop.mac().send(DANA).is_err());
        store::set_there(&laptop.db.safe_lock(), DANA, true, NOW).unwrap();
        for new in [true, false] {
            assert_eq!(laptop.signed_in(DANA, new), (None, true));
        }
        assert_eq!(laptop.outgoing().len(), 0);
        // Sent as a repair it can't be added, and the other Mac doesn't write
        // down that it exists.
        let account = store::find_account(&laptop.db.safe_lock(), DANA).unwrap().unwrap();
        let account = laptop.mac().pack(&account).unwrap();
        laptop.mac().post(DANA, Body::Repair { account: account.clone() }).unwrap();
        assert_eq!(settle(&laptop, &mini).await.1, [Outcome::NotHere]);
        assert_eq!(mini.event(DANA), None);
        // An `Add` that says it is private is refused on arrival, not only here.
        laptop.mac().post(DANA, Body::Add { account, by_name: true }).unwrap();
        assert_eq!(settle(&laptop, &mini).await.1, [Outcome::Private]);
        assert_eq!(mini.snapshot(), (vec![], vec![]));
    }
}

#[tokio::test]
async fn rule_5_a_new_outreach_account_is_caught_by_its_neighbours() {
    let (_, laptop, _) = pair();
    laptop.has("c.r@getkestrel.example", "gmail", "one");
    laptop.hide("c.r@getkestrel.example");
    laptop.has("dana@getkestrel.example", "gmail", "two");
    let new = "dana@getkestrel.example";
    assert_eq!(laptop.signed_in(new, true), (Some(Outcome::KeptHere), true));
    assert_eq!(laptop.event(new).as_deref(), Some("kept_here"));
    assert_eq!(laptop.outgoing().len(), 0);
    // A visible neighbour makes it an ordinary domain, and so does having none.
    laptop.has("lee@getkestrel.example", "gmail", "three");
    assert_eq!(laptop.signed_in(new, true), (None, true));
    laptop.has(DANA, "gmail", "four");
    assert_eq!(laptop.signed_in(DANA, true), (None, true));
    assert_eq!(laptop.outgoing().len(), 2);
    // And one that can't be shared at all says so.
    laptop.has("dana@outlook.example", "outlook", "five");
    let outlook = laptop.signed_in("dana@outlook.example", true);
    assert_eq!(outlook, (Some(Outcome::Unsupported), true));
    assert_eq!(laptop.outgoing().len(), 2);
}

/// Signing in again, or connecting a calendar, is no reason to send a sign-in to
/// a Mac that doesn't have the account: the box may have been unticked.
#[tokio::test]
async fn rule_5_a_fresh_sign_in_goes_only_to_a_mac_that_has_the_account() {
    let (world, laptop, mut mini) = pair();
    laptop.has(DANA, "gmail", "token");
    world.set("token", DANA, State::Good);
    assert_eq!(laptop.signed_in(DANA, false), (None, true));
    assert_eq!(laptop.outgoing().len(), 0);
    // The mini has it, as an ask from there shows.
    mini.has(DANA, "gmail", "dead");
    mini.mac().ask(DANA).await.unwrap();
    assert_eq!(settle(&mini, &laptop).await.0, [Outcome::Repaired]);
    assert_eq!(laptop.signed_in(DANA, false), (None, true));
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::AlreadyWorks]);
    // Removed there. The laptop learns it from the answer, and stops.
    mini.now += 60;
    mini.remove(DANA);
    assert_eq!(laptop.signed_in(DANA, false), (None, true));
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::NotHere]);
    assert_eq!(laptop.signed_in(DANA, false), (None, true));
    assert_eq!(laptop.outgoing().len(), 0);
    // An older answer that comes late doesn't change that.
    let late = Body::Receipt { outcome: Outcome::Added };
    let late = seal::new_message(&mini.pairing, DANA, late, mini.now - 30);
    laptop.receive_file(&seal(&mini.pairing, &late).unwrap());
    laptop.take_in().await;
    assert_eq!(laptop.signed_in(DANA, false), (None, true));
    assert_eq!(laptop.outgoing().len(), 0);
}

/// Another Mac may be on the other end after pairing again.
#[tokio::test]
async fn rule_5_what_the_last_mac_had_says_nothing_about_the_next() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "token");
    world.set("token", DANA, State::Good);
    laptop.mac().send(DANA).unwrap();
    settle(&laptop, &mini).await;
    assert!(store::is_there(&laptop.db.safe_lock(), DANA).unwrap());
    store::want(&laptop.db.safe_lock(), DANA, true).unwrap();
    store::start_over(&laptop.db.safe_lock()).unwrap();
    assert_eq!(laptop.offer(), (None, true));
    assert_eq!(laptop.signed_in(DANA, false), (None, true));
    assert_eq!(laptop.outgoing().len(), 0);
}

#[tokio::test]
async fn rule_5_a_hidden_account_on_both_macs_can_still_be_repaired() {
    let (world, laptop, mini) = pair();
    laptop.has(DANA, "gmail", "dead");
    mini.has(DANA, "gmail", "alive");
    mini.with_calendar(DANA, "cal-1");
    world.set("alive", DANA, State::Good);
    world.set("cal-1", DANA, State::Good);
    laptop.hide(DANA);
    mini.hide(DANA);
    laptop.mac().ask(DANA).await.unwrap();
    assert_eq!(settle(&laptop, &mini).await.0, [Outcome::Repaired]);
    assert_eq!(laptop.secret(DANA).as_deref(), Some("alive"));
    let account = store::find_account(&laptop.db.safe_lock(), DANA).unwrap().unwrap();
    assert!(account.hidden_from_aggregates, "and it stays hidden");
    // Its calendar isn't shared, so a dead one isn't asked about either.
    assert!(!laptop.vault.items.safe_lock().keys().any(|k| k.contains("calendar")));
    laptop.with_calendar(DANA, "cal-dead");
    assert_eq!(laptop.asks(DANA).await, Asked::NoNeed);
}

// ── 6. Removing an account ──────────────────────────────────────────────────

#[tokio::test]
async fn rule_6_a_removed_account_stays_removed() {
    let (world, laptop, mut mini) = pair();
    for mac in [&laptop, &mini] {
        mac.has(DANA, "gmail", "token");
    }
    world.set("token", DANA, State::Good);
    // Sealed before the removal, delivered after it.
    laptop.mac().send(DANA).unwrap();
    mini.now += 60;
    mini.remove(DANA);
    assert_eq!(mini.outgoing().len(), 0, "the other Mac isn't told to do anything");
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::RemovedHere]);
    assert_eq!(laptop.emails(), [DANA]);
    assert_eq!(laptop.secret(DANA).as_deref(), Some("token"));

    // A later sign-in with the box ticked, or a repair, doesn't bring it back.
    let mut laptop = laptop;
    laptop.now += 3_600;
    mini.now += 3_600;
    assert_eq!(laptop.signed_in(DANA, true), (None, true));
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::RemovedHere]);
    let account = store::find_account(&laptop.db.safe_lock(), DANA).unwrap().unwrap();
    let account = laptop.mac().pack(&account).unwrap();
    laptop.mac().post(DANA, Body::Repair { account }).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::NotHere]);
    assert_eq!(mini.snapshot(), (vec![], vec![]));
    // It can't ask for one either, having no such account.
    assert_eq!(mini.asks(DANA).await, Asked::NoNeed);

    // Someone picking it by name does, unless the two clocks could be fooling us:
    // sent before the removal, by a Mac whose clock is ahead.
    let removed = mini.now;
    mini.sql(&format!("UPDATE account_share_removed SET at = {removed} WHERE email = ?1"), DANA);
    laptop.now = removed + seal::MAX_AHEAD;
    laptop.mac().send(DANA).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::RemovedHere]);
    laptop.now += 1;
    mini.now += 1;
    laptop.mac().send(DANA).unwrap();
    assert_eq!(settle(&laptop, &mini).await.1, [Outcome::Added]);
}

#[tokio::test]
async fn rule_6_an_account_removed_during_the_check_is_not_saved() {
    struct RemovesMeanwhile<'a>(&'a TestMac);
    impl Probe for RemovesMeanwhile<'_> {
        async fn mail(&self, account: &Account, secret: &Secret) -> Tried {
            let answer = self.0.world.mail(account, secret).await;
            if secret.reveal() == "theirs" {
                // Someone who wasn't signed in here signs in first.
                if self.0.emails().is_empty() {
                    self.0.has(DANA, "gmail", "mine");
                }
                self.0.remove(DANA);
            }
            answer
        }
        async fn calendar(&self, secret: &Secret) -> Tried {
            self.0.world.calendar(secret).await
        }
    }
    for already_here in [true, false] {
        let (world, laptop, mini) = pair();
        laptop.has(DANA, "gmail", "theirs");
        if already_here {
            mini.has(DANA, "gmail", "dead");
        }
        world.set("theirs", DANA, State::Good);
        laptop.mac().send(DANA).unwrap();
        carry(&laptop, &mini);
        let probe = RemovesMeanwhile(&mini);
        assert_eq!(mini.mac_with(&probe).take_in(&mut Retries::default()).await, []);
        assert_eq!(mini.snapshot(), (vec![], vec![]));
        assert_eq!(mini.take_in().await, [Outcome::RemovedHere]);
        assert_eq!(mini.snapshot(), (vec![], vec![]));
    }
}

// ── 7. A network failure is not a dead sign-in ──────────────────────────────

#[tokio::test]
async fn rule_7_not_knowing_changes_nothing_and_asks_nothing() {
    let (world, laptop, mut mini) = pair();
    laptop.has(DANA, "gmail", "theirs");
    mini.has(DANA, "gmail", "mine");
    world.set("theirs", DANA, State::Good);
    world.set("mine", DANA, State::Down);
    let before = mini.snapshot();

    assert_eq!(mini.asks(DANA).await, Asked::CantTell);
    laptop.mac().send(DANA).unwrap();
    carry(&laptop, &mini);
    assert_eq!(mini.take_in().await, []);
    assert_eq!(mini.snapshot(), before);
    assert_eq!(mini.event(DANA).as_deref(), Some("waiting"));
    // Not hammered: the next look is a minute away.
    world.set("mine", DANA, State::Good);
    assert_eq!(mini.take_in().await, []);
    assert_eq!(mini.waiting(), 1);
    mini.now += 61;
    assert_eq!(mini.take_in().await, [Outcome::AlreadyWorks]);
    assert_eq!(mini.snapshot(), before);
}

#[tokio::test]
async fn rule_7_a_mac_answers_only_with_a_sign_in_it_knows_works() {
    for (state, expected) in
        [(State::Revoked, Some("other:no_working_copy")), (State::Down, Some("asked"))]
    {
        let (world, laptop, mini) = pair();
        laptop.has(DANA, "gmail", "dead");
        mini.has(DANA, "gmail", "unsure");
        world.set("unsure", DANA, state);
        laptop.mac().ask(DANA).await.unwrap();
        settle(&laptop, &mini).await;
        assert_eq!(laptop.secret(DANA).as_deref(), Some("dead"));
        assert_eq!(laptop.event(DANA).as_deref(), expected);
    }
}

#[test]
fn retries_slow_down_to_hourly() {
    let mut retries = Retries::default();
    let path = PathBuf::from("a.cxshare");
    let mut waits = Vec::new();
    for _ in 0..9 {
        assert!(retries.due(&path, NOW));
        retries.later(path.clone(), NOW);
        let wait = (0..).find(|s| retries.due(&path, NOW + s)).unwrap();
        waits.push(wait);
        retries.0.get_mut(&path).unwrap().1 = 0;
    }
    assert_eq!(waits, [60, 120, 240, 480, 960, 1920, 3600, 3600, 3600]);
}

/// A sign-in nobody can fix yet is asked about hourly, not once and never again.
#[test]
fn a_dead_sign_in_is_asked_about_hourly_until_it_works() {
    let mut asking = Asking::default();
    let dir = std::env::temp_dir().join(format!("cxmail-asking-{}", uuid::Uuid::new_v4()));
    std::fs::write(&dir, "sealed").unwrap();
    let next = |asking: &Asking| (0..=3_600).find(|s| !asking.due(NOW + s).is_empty());
    asking.note(DANA.into());
    assert_eq!(asking.due(NOW), [DANA]);
    asking.settle(DANA, Ok(Asked::Sent(dir.clone())), NOW);
    asking.note(DANA.into());
    assert_eq!(next(&asking), None, "still waiting for the courier");
    std::fs::remove_file(&dir).unwrap();
    assert_eq!(next(&asking), Some(3_600));
    for unclear in [Ok(Asked::CantTell), Err(AppError::General("locked".into()))] {
        asking.settle(DANA, unclear, NOW);
        assert_eq!(next(&asking), Some(300));
    }
    asking.settle(DANA, Ok(Asked::NoNeed), NOW);
    assert_eq!(next(&asking), None);
    // It works, and something else keeps failing. Or its calendar died just now,
    // which nobody will mention again.
    asking.note(DANA.into());
    asking.note(DANA.into());
    assert_eq!(next(&asking), Some(300));
}

/// One test, because there is one list.
#[tokio::test]
async fn refusals_are_noted_once_and_taken_once() {
    use tokio_util::compat::TokioAsyncReadCompatExt;
    note_refused("Noted@kestrel.example");
    note_refused("noted@kestrel.example ");
    // A sign-in that should be here and isn't.
    let gone = || AppError::General("gone".into());
    assert_eq!(needed("kept@kestrel.example", Some("x".into()), gone()).unwrap(), "x");
    assert!(needed("lost@kestrel.example", None, gone()).is_err());
    // Google renews it, and the mail server turns it down.
    for (user, reply) in [("nomail", "NO [ALERT] Invalid credentials"), ("busy", "BAD what")] {
        let (here, there) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
            let (read, mut write) = tokio::io::split(there);
            let line = BufReader::new(read).lines().next_line().await.unwrap().unwrap();
            let tag = line.split(' ').next().unwrap();
            write.write_all(format!("{tag} {reply}\r\n").as_bytes()).await.unwrap();
        });
        let client = async_imap::Client::new(here.compat());
        let email = format!("{user}@kestrel.example");
        assert!(imap::xoauth2_login(client, "imap.kestrel.example", &email, "t").await.is_err());
    }
    let mut noted = take_refused();
    noted.retain(|email| email.ends_with("@kestrel.example"));
    let expected = ["lost@kestrel.example", "nomail@kestrel.example", "noted@kestrel.example"];
    assert_eq!(noted.into_iter().collect::<Vec<_>>(), expected);
    assert!(!take_refused().contains("noted@kestrel.example"));
}

/// Not run by default: asks the real Google about the Gmail accounts on this Mac.
/// Saves nothing and names nobody. Build it with the Google client (gotcha #70)
/// and sign a copy the way `scripts/dev-signed.sh` does, or the Keychain prompts
/// for every account.
#[tokio::test]
#[ignore = "talks to Google with this Mac's own sign-ins"]
async fn real_google_answers_the_way_we_read_it() {
    let path = dirs::data_dir().unwrap().join("com.cxmail.app/cxmail.db");
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let accounts = accounts::list(&Connection::open_with_flags(path, flags).unwrap()).unwrap();
    let live = live::Live::default();
    let mut worked = 0;
    for account in accounts.iter().filter(|a| a.provider == "gmail") {
        let key = format!("gmail:{}:refresh", account.email);
        let Some(secret) = live::Keychain.get(&key).unwrap() else {
            println!("no sign-in");
            continue;
        };
        match live.mail(account, &secret).await {
            Tried::Works(p) => {
                let same = store::key(&p.email) == store::key(&account.email);
                println!("works, right address: {same}");
                assert!(same);
                worked += 1;
            }
            Tried::Refused => println!("refused"),
            Tried::Unclear(why) => println!("unclear: {why}"),
        }
    }
    assert!(worked > 0);
    let refused = Secret::new("1//not-a-real-token");
    assert!(matches!(live.mail(&accounts[0], &refused).await, Tried::Refused));
}

// ── The real servers' answers, from stand-ins ───────────────────────────────

mod google {
    use super::super::live::Live;
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Serves one fixed answer per path.
    async fn server(answers: Vec<(&'static str, u16, String)>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = vec![0; 8192];
                let n = socket.read(&mut buffer).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..n]).to_string();
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                let (status, body) = answers
                    .iter()
                    .find(|(p, ..)| *p == path)
                    .map(|(_, s, b)| (*s, b.clone()))
                    .unwrap_or((404, "{}".into()));
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        base
    }

    fn live(base: &str) -> Live {
        Live {
            token: format!("{base}/token"),
            userinfo: format!("{base}/me"),
            primary_calendar: format!("{base}/primary"),
        }
    }

    fn account() -> Account {
        let shared = SharedAccount { provider: "gmail".into(), ..blank() };
        new_account(DANA, &shared).unwrap().unwrap()
    }

    fn token(scope: &str) -> String {
        serde_json::json!({"access_token": "access", "expires_in": 3599, "scope": scope}).to_string()
    }

    async fn mail(status: u16, body: String, me: (u16, &str)) -> Tried {
        let base =
            server(vec![("/token", status, body), ("/me", me.0, me.1.to_string())]).await;
        live(&base).mail(&account(), &Secret::new("refresh")).await
    }

    #[tokio::test]
    async fn rule_7_only_invalid_grant_is_a_refusal() {
        let me = (200, r#"{"email":"dana@kestrel.example"}"#);
        let error = |e: &str| format!(r#"{{"error":"{e}","error_description":"x"}}"#);
        assert!(matches!(mail(400, error("invalid_grant"), me).await, Tried::Refused));
        for (status, body) in [
            // This build's own Google client is wrong. Nothing to do with Dana.
            (401, error("invalid_client")),
            (400, error("unauthorized_client")),
            (429, error("rate_limited")),
            (429, error("invalid_grant")),
            (503, error("invalid_grant")),
            (500, "<html>oops</html>".into()),
            (200, "{}".into()),
        ] {
            let tried = mail(status, body.clone(), me).await;
            assert!(matches!(tried, Tried::Unclear(_)), "{status} {body}: {tried:?}");
        }
        // The reason is logged. Google's own words are not.
        for (said, shown) in [("invalid_client", "(invalid_client)"), ("1//0gToken", "(no reason given)")] {
            let Tried::Unclear(why) = mail(400, error(said), me).await else { panic!("{said}") };
            assert!(why.contains(shown), "{why}");
        }
        let nobody = live("http://127.0.0.1:9");
        assert!(matches!(nobody.mail(&account(), &Secret::new("r")).await, Tried::Unclear(_)));
    }

    #[tokio::test]
    async fn rule_2_google_says_whose_it_is_and_what_it_may_do() {
        let good = "openid https://mail.google.com/ https://www.googleapis.com/auth/userinfo.email";
        let lee = (200, r#"{"email":"lee@kestrel.example"}"#);
        let Tried::Works(proof) = mail(200, token(good), lee).await else { panic!() };
        assert_eq!(proof.email, "lee@kestrel.example");
        assert_eq!(proof.tokens.unwrap().access.reveal(), "access");
        // A calendar grant isn't a mail sign-in.
        assert!(matches!(mail(200, token(CALENDAR), lee).await, Tried::Refused));
        assert!(matches!(mail(200, token(""), lee).await, Tried::Unclear(_)));
        // Not knowing whose it is isn't good enough.
        assert!(matches!(mail(200, token(good), (500, "{}")).await, Tried::Unclear(_)));
        assert!(matches!(mail(200, token(good), (200, "{}")).await, Tried::Unclear(_)));
    }

    #[tokio::test]
    async fn a_calendar_needs_every_permission_and_names_its_owner() {
        let primary = r#"{"id":"dana@kestrel.example"}"#.to_string();
        let base =
            server(vec![("/token", 200, token(CALENDAR)), ("/primary", 200, primary.clone())]).await;
        let Tried::Works(proof) = live(&base).calendar(&Secret::new("r")).await else { panic!() };
        assert_eq!(proof.email, DANA);
        let one = CALENDAR.split(' ').next().unwrap();
        let base = server(vec![("/token", 200, token(one)), ("/primary", 200, primary)]).await;
        assert!(matches!(live(&base).calendar(&Secret::new("r")).await, Tried::Refused));
    }
}

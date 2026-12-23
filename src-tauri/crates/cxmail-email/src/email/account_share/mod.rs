//! Sharing mail sign-ins between two Macs (gotcha #74, `docs/account-sharing.md`).
//!
//! Sign in on one Mac and the account appears on the other. When one Mac's
//! sign-in dies, it asks the other for a copy that works. Off until a person
//! pairs the Macs and turns it on in Settings.
//!
//! [`seal`] is the sealed message and its folders, [`live`] talks to Google and
//! IMAP servers and to the Keychain, and this file decides. What it must keep
//! true, each pinned by a test in `tests.rs`:
//!
//! 1. A sign-in that works is never replaced. One from the other Mac is used
//!    only when the account is missing here or its own sign-in was refused.
//! 2. It is saved only after it was tried and proved to be for that address.
//!    Google says whose a sign-in is. A mail server only says that the login
//!    name and password are right, so those have to be the account's own.
//! 3. No sign-in is written unsealed to a file, a log, the mail database, or
//!    anything an agent or a command prints.
//! 4. A file that was altered, sealed with another key or used before is
//!    refused, and changes nothing.
//! 5. A hidden or outreach account is never added to the other Mac, and neither
//!    is one signed in with the box unticked. A sign-in goes only to a Mac that
//!    is known to have the account, and a hidden one's only when asked for.
//! 6. Removing an account here doesn't remove it there, and the other Mac never
//!    brings it back by itself.
//! 7. Only a clear refusal means a sign-in is dead, or Google saying it lacks a
//!    permission CXMail needs. A network failure, a server error or a badly
//!    built CXMail does not.
//! 8. No agent tool can start a share, read a sealed file or change the pairing.
//!    One that makes CXMail sync can get a dead sign-in noticed sooner, which is
//!    what the next sync would do anyway.
//!
//! A message that was cut short is read again, so everything here has to be safe
//! to do twice. That is why the secret that proves a sign-in is saved last.

pub mod live;
pub mod seal;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db::account_share as store;
use crate::db::accounts::{self, Account};
use crate::email::{imap, oauth2, providers};
use crate::error::AppError;
use crate::LockExt;
use seal::{Body, Folders, Message, Pairing, Rejected, Secret, SharedAccount};

/// What came of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Added,
    Repaired,
    CalendarConnected,
    /// The sign-in here works, so the other one wasn't used.
    AlreadyWorks,
    /// The one that arrived was refused.
    DoesntWork,
    /// Asked for a sign-in, and the one here is dead too.
    NoWorkingCopy,
    /// It works, but for another address.
    WrongAddress,
    /// Hidden, or an outreach sender: never added.
    Private,
    /// Removed from this Mac, so it isn't brought back.
    RemovedHere,
    /// Not on this Mac, and the message could only repair.
    NotHere,
    /// Set up differently here (another provider or server).
    SetUpDifferently,
    /// Outlook, or something newer.
    Unsupported,
    /// Every other account at its domain is hidden, so this one looks like an
    /// outreach account and wasn't sent. Never crosses between the Macs.
    KeptHere,
}

impl Outcome {
    pub fn name(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    /// Said about a message we sent: is the account on the other Mac? `None` when
    /// the answer doesn't tell.
    fn is_there(self) -> Option<bool> {
        match self {
            Self::Added
            | Self::Repaired
            | Self::CalendarConnected
            | Self::AlreadyWorks
            | Self::NoWorkingCopy
            | Self::SetUpDifferently => Some(true),
            Self::NotHere | Self::RemovedHere | Self::Private => Some(false),
            _ => None,
        }
    }

    /// Did anything on this Mac change?
    pub fn changed_something(self) -> bool {
        matches!(self, Self::Added | Self::Repaired | Self::CalendarConnected)
    }
}

/// Something to tell the window about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub email: String,
    pub outcome: Outcome,
}

// ── Trying a sign-in ────────────────────────────────────────────────────────

/// What a server said to a sign-in.
#[derive(Debug)]
pub enum Tried {
    Works(Proof),
    /// The server clearly refused it.
    Refused,
    /// We couldn't find out: network, server error, bad build. Never a reason to
    /// replace anything.
    Unclear(String),
}

/// Whose sign-in it is, according to the server, and the tokens the test minted.
#[derive(Debug)]
pub struct Proof {
    pub email: String,
    pub tokens: Option<Tokens>,
}

#[derive(Debug)]
pub struct Tokens {
    pub access: Secret,
    pub expires_at: i64,
    pub scopes: String,
}

pub trait Probe: Sync {
    fn mail(&self, account: &Account, secret: &Secret) -> impl Future<Output = Tried> + Send;
    fn calendar(&self, secret: &Secret) -> impl Future<Output = Tried> + Send;
}

/// The Keychain, or a stand-in in tests.
pub trait Vault: Sync {
    fn get(&self, key: &str) -> Result<Option<Secret>, AppError>;
    fn put(&self, key: &str, value: &str) -> Result<(), AppError>;
    fn remove(&self, key: &str) -> Result<(), AppError>;
    /// Drop older copies local tools would read first.
    fn forget_copies(&self, keys: &[String]);
}

// ── Noticed elsewhere ───────────────────────────────────────────────────────

static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A server refused this address's sign-in during ordinary work. Cheap, and it
/// decides nothing: [`Mac::ask`] tries the sign-in itself before asking.
pub fn note_refused(email: &str) {
    REFUSED.safe_lock().insert(store::key(email));
}

/// The stored secret an account can't sign in without. Missing is as good as
/// refused.
pub fn needed(email: &str, stored: Option<String>, or: AppError) -> Result<String, AppError> {
    stored.ok_or_else(|| {
        note_refused(email);
        or
    })
}

pub fn take_refused() -> BTreeSet<String> {
    std::mem::take(&mut *REFUSED.safe_lock())
}

// ── Signing in by hand ──────────────────────────────────────────────────────

/// How often sharing was turned on since CXMail opened.
static ROUND: AtomicU64 = AtomicU64::new(0);

/// The box "Also add to my other Mac". The answer is about the Mac that was the
/// other one when it was given, and a sign-in may finish long after.
#[derive(Debug, Clone, Copy)]
pub struct Share(Option<u64>);

impl Share {
    pub const NO: Self = Self(None);

    pub fn ticked(yes: bool) -> Self {
        Self(yes.then(|| ROUND.load(Ordering::SeqCst)))
    }

    fn holds(self) -> bool {
        self.0 == Some(ROUND.load(Ordering::SeqCst))
    }
}

/// Sharing is being turned on, maybe with another Mac. Whatever was meant for the
/// last one ends here.
pub fn start_over(conn: &Connection) -> Result<(), AppError> {
    store::start_over(conn)?;
    ROUND.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// Save a sign-in a person just made and checked, and its account: both or
/// neither. `share` is the box on the sign-in screen, kept with the account until
/// [`Mac::send_wanted`] acts on it. Returns the account's id.
pub fn save_sign_in(
    db: &Mutex<Connection>,
    account: &Account,
    items: &[(String, Secret)],
    share: Share,
) -> Result<String, AppError> {
    save_in(&live::EitherStore, db, account, items, share)
}

fn save_in(
    vault: &impl Vault,
    db: &Mutex<Connection>,
    account: &Account,
    items: &[(String, Secret)],
    share: Share,
) -> Result<String, AppError> {
    // Nothing else may save or delete one in between.
    let _turn = crate::keychain::sign_in_turn();
    let undo = put_all(vault, items)?;
    let saved = save_account(&db.safe_lock(), account, share);
    if saved.is_err() {
        // The old servers must not be left with the new password.
        put_back(vault, undo);
    }
    saved
}

fn save_account(conn: &Connection, account: &Account, share: Share) -> Result<String, AppError> {
    let tx = conn.unchecked_transaction()?;
    let new = store::find_account(&tx, &account.email)?.is_none();
    let id = accounts::upsert(&tx, account)?;
    if share.holds() {
        store::want(&tx, &account.email, new)?;
    } else {
        // This answer replaces an earlier one still waiting to be acted on.
        store::unwant(&tx, &account.email)?;
    }
    tx.commit()?;
    Ok(id)
}

/// The same for a calendar a person just connected.
pub fn save_calendar(
    db: &Mutex<Connection>,
    email: &str,
    items: &[(String, Secret)],
) -> Result<(), AppError> {
    let _turn = crate::keychain::sign_in_turn();
    put_all(&live::EitherStore, items)?;
    if let Err(e) = store::want(&db.safe_lock(), email, false) {
        log::warn!("account sharing: the calendar for {email} won't be sent: {e}");
    }
    Ok(())
}

// ── Sending ─────────────────────────────────────────────────────────────────

/// One pass of one Mac's side.
pub struct Mac<'a, V, P> {
    pub db: &'a Mutex<Connection>,
    pub vault: &'a V,
    pub probe: &'a P,
    pub pairing: &'a Pairing,
    pub folders: &'a Folders,
    pub now: i64,
    /// Settings has something new to show.
    pub news: AtomicBool,
}

enum Own {
    Works,
    /// Refused, or not there at all.
    Dead(Option<Secret>),
    Unclear,
}

struct Step {
    outcome: Option<Outcome>,
    /// Nothing more to do with this message.
    finished: bool,
}

impl Step {
    fn done(outcome: Outcome) -> Self {
        Self { outcome: Some(outcome), finished: true }
    }
    const LATER: Self = Self { outcome: None, finished: false };
}

impl<V: Vault, P: Probe> Mac<'_, V, P> {
    /// Send one account, picked by name in Settings, to be added there.
    pub fn send(&self, email: &str) -> Result<(), AppError> {
        let _turn = crate::keychain::sign_in_turn();
        let account = self
            .account(email)?
            .ok_or_else(|| AppError::NotFound(format!("{email} is not on this Mac")))?;
        self.send_new(&account, true)
    }

    fn send_new(&self, account: &Account, by_name: bool) -> Result<(), AppError> {
        if is_private(account) {
            return Err(AppError::General(
                "Hidden and outreach accounts are never added to your other Mac.".into(),
            ));
        }
        let shared = self.pack(account)?;
        self.post(&account.email, Body::Add { account: shared, by_name })?;
        self.log(&account.email, "sent")
    }

    /// Offer the sign-ins people made here to the other Mac. One stays wanted until
    /// it was offered or needn't be. `false`: something went wrong, wait a little.
    pub fn send_wanted(&self) -> Result<(Vec<Change>, bool), AppError> {
        // Someone may be signing in again right now, with the box unticked.
        let _turn = crate::keychain::sign_in_turn();
        let wanted = store::wanted(&self.db.safe_lock())?;
        let (mut changes, mut fine) = (Vec::new(), true);
        for (email, new) in wanted {
            match self.offer(&email, new) {
                Ok((change, done)) => {
                    changes.extend(change);
                    if done {
                        store::unwant(&self.db.safe_lock(), &email)?;
                    }
                }
                Err(e) => {
                    log::warn!("account sharing: could not send {email}: {e}");
                    fine = false;
                }
            }
        }
        Ok((changes, fine))
    }

    /// `new` is a new account with the box ticked. Otherwise it was already here,
    /// or its calendar was just connected, and the other Mac gets that only if it
    /// has the account too. `false`: not yet.
    fn offer(&self, email: &str, new: bool) -> Result<(Option<Change>, bool), AppError> {
        let Some(account) = self.account(email)? else { return Ok((None, true)) };
        // A hidden account's sign-in goes nowhere unasked. The other Mac asks when
        // its own dies.
        if is_private(&account) {
            return Ok((None, true));
        }
        let key = mail_key(&account);
        if !new {
            if key.is_none() {
                return Ok((None, true));
            }
            if !store::is_there(&self.db.safe_lock(), email)? {
                // It may be on its way there right now.
                let sent = store::last_event(&self.db.safe_lock(), email)?;
                return Ok((None, sent.as_deref() != Some("sent")));
            }
        }
        if let Some(key) = &key {
            if self.vault.get(key)?.is_none() {
                return Ok((None, true));
            }
        }
        if new {
            let kept = if key.is_none() {
                Some(Outcome::Unsupported)
            } else if self.looks_like_outreach(&account)? {
                Some(Outcome::KeptHere)
            } else {
                None
            };
            let Some(outcome) = kept else {
                self.send_new(&account, false)?;
                return Ok((None, true));
            };
            self.log(&account.email, &outcome.name())?;
            return Ok((Some(Change { email: account.email, outcome }), true));
        }
        let shared = self.pack(&account)?;
        self.post(&account.email, Body::Repair { account: shared })?;
        self.log(&account.email, "sent")?;
        Ok((None, true))
    }

    /// Throw away what expired, and say so about what the other Mac never took.
    pub fn sweep(&self) -> Result<(), AppError> {
        self.folders.sweep(self.now);
        if store::give_up(&self.db.safe_lock(), self.now - seal::MAX_AGE)? {
            self.news.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Ask for a working copy, but only once our own is known to be dead.
    pub async fn ask(&self, email: &str) -> Result<Asked, AppError> {
        let Some(account) = self.account(email)? else { return Ok(Asked::NoNeed) };
        if mail_key(&account).is_none() {
            return Ok(Asked::NoNeed);
        }
        let mail = self.own_mail(&account).await;
        if !matches!(mail, Own::Dead(_)) {
            // A private account's calendar is never shared, so asking for it would
            // get nowhere every hour.
            let calendar = if is_private(&account) {
                Own::Works
            } else {
                self.own_calendar(&account).await
            };
            match (mail, calendar) {
                (_, Own::Dead(Some(_))) => {}
                (Own::Unclear, _) | (_, Own::Unclear) => return Ok(Asked::CantTell),
                // No calendar at all is not a dead one.
                _ => return Ok(Asked::NoNeed),
            }
        }
        let path = self.post(&account.email, Body::Ask)?;
        self.log(&account.email, "asked")?;
        Ok(Asked::Sent(path))
    }

    /// Calendars Google turned down before this launch. CXMail stopped trying them
    /// then, so nothing else would notice that they still need a sign-in.
    pub fn dead_calendars(&self) -> Result<Vec<String>, AppError> {
        let mut dead = Vec::new();
        for account in accounts::list(&self.db.safe_lock())? {
            let Some(prefix) = calendar_prefix(&account).filter(|_| !is_private(&account)) else {
                continue;
            };
            if self.vault.get(&format!("{prefix}:refresh"))?.is_some()
                && !self.calendar_scopes_ok(&prefix)?
            {
                dead.push(account.email);
            }
        }
        Ok(dead)
    }

    /// Hold the turn while calling this and reading `account`, so that the two
    /// belong together.
    fn pack(&self, account: &Account) -> Result<SharedAccount, AppError> {
        let key = mail_key(account).ok_or_else(|| {
            AppError::General(format!("{} accounts can't be shared yet.", account.provider))
        })?;
        let mail = self.vault.get(&key)?.ok_or_else(|| {
            AppError::General(format!("There is no sign-in for {} on this Mac.", account.email))
        })?;
        let private = is_private(account);
        let calendar = match calendar_prefix(account).filter(|_| !private) {
            Some(prefix) if self.calendar_scopes_ok(&prefix)? => {
                self.vault.get(&format!("{prefix}:refresh"))?
            }
            _ => None,
        };
        Ok(SharedAccount {
            provider: account.provider.clone(),
            display_name: account.display_name.clone(),
            imap_host: account.imap_host.clone(),
            imap_port: account.imap_port,
            imap_security: account.imap_security.clone(),
            imap_username: account.imap_username.clone(),
            smtp_host: account.smtp_host.clone(),
            smtp_port: account.smtp_port,
            smtp_security: account.smtp_security.clone(),
            smtp_username: account.smtp_username.clone(),
            private,
            mail,
            calendar,
        })
    }

    /// A new outreach account isn't hidden yet when it is first signed in, and
    /// the box is easy to leave ticked. Its neighbours give it away.
    fn looks_like_outreach(&self, account: &Account) -> Result<bool, AppError> {
        let domain = |email: &str| store::key(email).rsplit('@').next().map(str::to_string);
        let mine = domain(&account.email);
        let mut others = accounts::list(&self.db.safe_lock())?;
        others.retain(|a| a.id != account.id && domain(&a.email) == mine);
        Ok(!others.is_empty() && others.iter().all(is_private))
    }

    fn post(&self, email: &str, body: Body) -> Result<PathBuf, AppError> {
        let message = seal::new_message(self.pairing, email, body, self.now);
        self.folders.post(&seal::seal(self.pairing, &message)?)
    }

    // ── Receiving ───────────────────────────────────────────────────────────

    /// Act on everything that has arrived.
    pub async fn take_in(&self, retries: &mut Retries) -> Vec<Change> {
        let mut changes = Vec::new();
        let files = self.folders.arrived();
        retries.keep_only(&files);
        for path in files {
            if !retries.due(&path, self.now) {
                continue;
            }
            match self.take_one(&path).await {
                Ok((change, true)) => {
                    changes.extend(change);
                    if let Err(e) = std::fs::remove_file(&path) {
                        log::warn!("account sharing: could not remove a used file: {e}");
                    }
                }
                Ok((change, false)) => {
                    changes.extend(change);
                    retries.later(path, self.now);
                }
                Err(e) => {
                    log::warn!("account sharing: will try a message again: {e}");
                    retries.later(path, self.now);
                }
            }
        }
        changes
    }

    async fn take_one(&self, path: &Path) -> Result<(Option<Change>, bool), AppError> {
        let Some(data) = seal::read_file(path)? else {
            log::warn!("account sharing: ignored something that isn't a sealed file");
            return Ok((None, true));
        };
        let message = match seal::open(self.pairing, &data, self.now) {
            Ok(m) => m,
            // One of the two clocks is wrong, which usually passes.
            Err(Rejected::FromTheFuture) => return Ok((None, false)),
            Err(why) => {
                log::warn!("account sharing: refused a file ({why:?})");
                if why == Rejected::Sealed {
                    self.log("", "unopened")?;
                }
                return Ok((None, true));
            }
        };
        if store::was_seen(&self.db.safe_lock(), &message.id)? {
            log::warn!("account sharing: refused a message that was already used");
            return Ok((None, true));
        }

        // What the other Mac says about an address shows whether it has it.
        let there = match &message.body {
            Body::Receipt { outcome } => outcome.is_there(),
            Body::Ask | Body::Add { .. } | Body::Repair { .. } => Some(true),
        };
        if let Some(there) = there {
            store::set_there(&self.db.safe_lock(), &message.email, there, message.at)?;
        }
        let step = match &message.body {
            Body::Receipt { outcome } => {
                self.log(&message.email, &format!("other:{}", outcome.name()))?;
                Step { outcome: None, finished: true }
            }
            Body::Ask => self.answer(&message).await?,
            Body::Add { account, by_name } => {
                self.receive(&message, account, Some(*by_name)).await?
            }
            Body::Repair { account } => self.receive(&message, account, None).await?,
        };

        let mut finished = step.finished;
        if let Some(outcome) = step.outcome {
            // Not about an account we don't have, which may be a private one there.
            if !matches!(message.body, Body::Ask) && outcome != Outcome::NotHere {
                log::info!("account sharing: {} {}", message.email, outcome.name());
                self.log(&message.email, &outcome.name())?;
            }
            // Before the message counts as used. The other Mac waits for this.
            if let Err(e) = self.post(&message.email, Body::Receipt { outcome }) {
                log::warn!("account sharing: could not answer about {}: {e}", message.email);
                finished = false;
            }
        }
        if finished {
            // Kept twice as long as a message is accepted for.
            store::mark_seen(
                &self.db.safe_lock(),
                &message.id,
                self.now,
                self.now - 2 * seal::MAX_AGE,
            )?;
        }
        let change = step.outcome.map(|outcome| Change { email: message.email, outcome });
        Ok((change, finished))
    }

    /// The other Mac's sign-in died. Send ours if it works.
    async fn answer(&self, message: &Message) -> Result<Step, AppError> {
        // What is tried is what goes. Someone may sign in again while the server
        // answers, to another server even, and the new password must not travel
        // with the old settings.
        let (account, ours) = {
            let _turn = crate::keychain::sign_in_turn();
            let Some(account) = self.account(&message.email)? else {
                return Ok(Step::done(Outcome::NotHere));
            };
            let Some(key) = mail_key(&account) else {
                return Ok(Step::done(Outcome::Unsupported));
            };
            if self.vault.get(&key)?.is_none() {
                return Ok(Step::done(Outcome::NoWorkingCopy));
            }
            let ours = self.pack(&account)?;
            (account, ours)
        };
        Ok(match self.probe.mail(&account, &ours.mail).await {
            Tried::Works(_) => {
                self.post(&message.email, Body::Repair { account: ours })?;
                self.log(&message.email, "sent")?;
                Step { outcome: None, finished: true }
            }
            Tried::Refused => Step::done(Outcome::NoWorkingCopy),
            Tried::Unclear(_) => Step::LATER,
        })
    }

    /// `adding` is `Some(by_name)` for an `Add`, `None` for a `Repair`.
    async fn receive(
        &self,
        message: &Message,
        theirs: &SharedAccount,
        adding: Option<bool>,
    ) -> Result<Step, AppError> {
        let mail = match self.account(&message.email)? {
            Some(account) => self.repair(&account, theirs).await?,
            None => match adding {
                None => Some(Outcome::NotHere),
                Some(by_name) => self.add(message, theirs, by_name).await?,
            },
        };
        let Some(mail) = mail else {
            self.log(&message.email, "waiting")?;
            return Ok(Step::LATER);
        };
        if !matches!(mail, Outcome::Added | Outcome::Repaired | Outcome::AlreadyWorks) {
            return Ok(Step::done(mail));
        }
        let calendar = match self.account(&message.email)? {
            Some(account) => self.receive_calendar(&account, theirs).await?,
            None => Some(None),
        };
        Ok(match calendar {
            // Couldn't check the calendar yet. Come back for it.
            None => Step { outcome: Some(mail).filter(|m| m.changed_something()), finished: false },
            Some(Some(cal)) if mail == Outcome::AlreadyWorks => Step::done(cal),
            Some(_) => Step::done(mail),
        })
    }

    /// `None`: couldn't tell, try again later.
    async fn add(
        &self,
        message: &Message,
        theirs: &SharedAccount,
        by_name: bool,
    ) -> Result<Option<Outcome>, AppError> {
        if theirs.private {
            return Ok(Some(Outcome::Private));
        }
        let removed_at = store::removed_at(&self.db.safe_lock(), &message.email)?;
        if let Some(removed) = removed_at {
            // Picking the account by name, after it was removed, is a person
            // asking for it back. Nothing else is. The two times come from two
            // clocks, so it has to be later by more than those may differ.
            if !by_name || message.at <= removed + seal::MAX_AHEAD {
                return Ok(Some(Outcome::RemovedHere));
            }
        }
        let Ok(Some(mut account)) = new_account(&message.email, theirs) else {
            return Ok(Some(Outcome::Unsupported));
        };
        let Some(key) = mail_key(&account) else { return Ok(Some(Outcome::Unsupported)) };
        let before = self.vault.get(&key)?;
        let proof = match self.probe.mail(&account, &theirs.mail).await {
            Tried::Works(p) => p,
            Tried::Refused => return Ok(Some(Outcome::DoesntWork)),
            Tried::Unclear(why) => return self.unclear(&message.email, &why),
        };
        if store::key(&proof.email) != store::key(&message.email) {
            return Ok(Some(Outcome::WrongAddress));
        }
        account.email = proof.email.clone();

        let _turn = crate::keychain::sign_in_turn();
        // A person may have signed in here while the servers were answering, or
        // signed in and removed it again.
        if self.account(&message.email)?.is_some()
            || self.vault.get(&key)? != before
            || store::removed_at(&self.db.safe_lock(), &message.email)? != removed_at
        {
            return Ok(None);
        }
        let undo = put_all(self.vault, &mail_items(&account, &theirs.mail, &proof))?;
        if let Err(e) = accounts::upsert(&self.db.safe_lock(), &account) {
            put_back(self.vault, undo);
            return Err(e);
        }
        Ok(Some(Outcome::Added))
    }

    /// `None`: couldn't tell, try again later.
    async fn repair(
        &self,
        account: &Account,
        theirs: &SharedAccount,
    ) -> Result<Option<Outcome>, AppError> {
        let Some(key) = mail_key(account) else { return Ok(Some(Outcome::Unsupported)) };
        // A password goes only to the server it was already used with here.
        if !same_setup(account, theirs) {
            return Ok(Some(Outcome::SetUpDifferently));
        }
        let dead = match self.own_mail(account).await {
            Own::Works => return Ok(Some(Outcome::AlreadyWorks)),
            Own::Unclear => return self.unclear(&account.email, "couldn't check our own sign-in"),
            Own::Dead(secret) => secret,
        };
        if dead.as_ref() == Some(&theirs.mail) {
            return Ok(Some(Outcome::DoesntWork));
        }
        let proof = match self.probe.mail(account, &theirs.mail).await {
            Tried::Works(p) => p,
            Tried::Refused => return Ok(Some(Outcome::DoesntWork)),
            Tried::Unclear(why) => return self.unclear(&account.email, &why),
        };
        if store::key(&proof.email) != store::key(&account.email) {
            return Ok(Some(Outcome::WrongAddress));
        }

        let _turn = crate::keychain::sign_in_turn();
        // Replace only the sign-in we saw refused.
        if !self.is_still(account, theirs)? || self.vault.get(&key)? != dead {
            return Ok(None);
        }
        put_all(self.vault, &mail_items(account, &theirs.mail, &proof))?;
        // The next sync is the one that shows the mail: it must not wait out
        // the refusals of the sign-in just replaced.
        crate::email::imap::clear_cooldown(&account.email);
        Ok(Some(Outcome::Repaired))
    }

    /// Outer `None`: couldn't tell. Inner `None`: nothing to do.
    async fn receive_calendar(
        &self,
        account: &Account,
        theirs: &SharedAccount,
    ) -> Result<Option<Option<Outcome>>, AppError> {
        let (Some(prefix), Some(incoming)) = (calendar_prefix(account), &theirs.calendar) else {
            return Ok(Some(None));
        };
        if is_private(account) || theirs.private {
            return Ok(Some(None));
        }
        let dead = match self.own_calendar(account).await {
            Own::Works => return Ok(Some(None)),
            Own::Unclear => return Ok(None),
            Own::Dead(secret) => secret,
        };
        let (proof, tokens) = match self.probe.calendar(incoming).await {
            Tried::Works(Proof { email, tokens: Some(tokens) }) => (email, tokens),
            Tried::Works(_) | Tried::Refused => return Ok(Some(Some(Outcome::DoesntWork))),
            Tried::Unclear(why) => {
                log::info!("account sharing: calendar for {}: {why}", account.email);
                return Ok(None);
            }
        };
        if store::key(&proof) != store::key(&account.email) {
            return Ok(Some(Some(Outcome::WrongAddress)));
        }

        let _turn = crate::keychain::sign_in_turn();
        if !self.is_still(account, theirs)?
            || self.vault.get(&format!("{prefix}:refresh"))? != dead
        {
            return Ok(None);
        }
        let items = [
            (format!("{prefix}:access"), tokens.access),
            (format!("{prefix}:expires"), Secret::new(tokens.expires_at.to_string())),
            (format!("{prefix}:scopes"), Secret::new(tokens.scopes)),
            (format!("{prefix}:refresh"), incoming.clone()),
        ];
        put_all(self.vault, &items)?;
        Ok(Some(Some(Outcome::CalendarConnected)))
    }

    // ── Our own sign-ins ────────────────────────────────────────────────────

    async fn own_mail(&self, account: &Account) -> Own {
        let Some(key) = mail_key(account) else { return Own::Unclear };
        match self.vault.get(&key) {
            Err(_) => Own::Unclear,
            Ok(None) => Own::Dead(None),
            Ok(Some(secret)) => match self.probe.mail(account, &secret).await {
                Tried::Works(_) => Own::Works,
                Tried::Refused => Own::Dead(Some(secret)),
                Tried::Unclear(_) => Own::Unclear,
            },
        }
    }

    async fn own_calendar(&self, account: &Account) -> Own {
        let Some(prefix) = calendar_prefix(account) else { return Own::Dead(None) };
        let secret = match self.vault.get(&format!("{prefix}:refresh")) {
            Err(_) => return Own::Unclear,
            Ok(None) => return Own::Dead(None),
            Ok(Some(s)) => s,
        };
        // Google says what the sign-in allows. Our own record of it may be missing
        // only because connecting was cut short.
        match self.probe.calendar(&secret).await {
            Tried::Works(_) => Own::Works,
            Tried::Refused => Own::Dead(Some(secret)),
            Tried::Unclear(_) => Own::Unclear,
        }
    }

    /// Is it connected as far as CXMail is concerned? The record goes when Google
    /// turns the calendar down for its permissions.
    fn calendar_scopes_ok(&self, prefix: &str) -> Result<bool, AppError> {
        Ok(self
            .vault
            .get(&format!("{prefix}:scopes"))?
            .is_some_and(|s| oauth2::missing_gcal_scopes(s.reveal()).is_empty()))
    }

    // ── Small things ────────────────────────────────────────────────────────

    fn unclear(&self, email: &str, why: &str) -> Result<Option<Outcome>, AppError> {
        log::info!("account sharing: can't check {email} yet: {why}");
        Ok(None)
    }

    fn account(&self, email: &str) -> Result<Option<Account>, AppError> {
        store::find_account(&self.db.safe_lock(), email)
    }

    /// Is this account still here, and still set up like theirs? Someone may have
    /// signed in to another server while this one was being asked, with the same
    /// password even.
    fn is_still(&self, account: &Account, theirs: &SharedAccount) -> Result<bool, AppError> {
        Ok(self.account(&account.email)?.is_some_and(|now| {
            now.id == account.id && now.email == account.email && same_setup(&now, theirs)
        }))
    }

    fn log(&self, email: &str, event: &str) -> Result<(), AppError> {
        self.news.store(true, Ordering::Relaxed);
        store::log(&self.db.safe_lock(), email, event, self.now)
    }
}

/// What came of [`Mac::ask`].
#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    /// The question, waiting for the courier in this file.
    Sent(PathBuf),
    /// Our own works, or there is nothing to ask for.
    NoNeed,
    CantTell,
}

type Undo = Vec<(String, Option<Secret>)>;

/// Save all of them or none. Returns what was there before. For a sign-in from
/// the other Mac, the secret it is tested by comes last: if CXMail is killed
/// halfway, the old one is still there and still dead, so the message is used
/// again.
fn put_all(vault: &impl Vault, items: &[(String, Secret)]) -> Result<Undo, AppError> {
    // First: they are as dead as what is being replaced, and if CXMail were killed
    // before getting to it, nothing would ever come back for them.
    vault.forget_copies(&items.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
    let mut undo = Vec::new();
    for (key, value) in items {
        let result = vault.get(key).and_then(|before| {
            undo.push((key.clone(), before));
            vault.put(key, value.reveal())
        });
        if let Err(e) = result {
            put_back(vault, undo);
            return Err(e);
        }
    }
    Ok(undo)
}

fn put_back(vault: &impl Vault, undo: Undo) {
    for (key, before) in undo.into_iter().rev() {
        let result = match before {
            Some(value) => vault.put(&key, value.reveal()),
            None => vault.remove(&key),
        };
        if let Err(e) = result {
            log::error!("could not put {key} back: {e}");
        }
    }
}

/// Hidden here, or allowed to send outreach.
pub fn is_private(account: &Account) -> bool {
    account.hidden_from_aggregates || account.campaign_sender
}

/// Can this kind of account be shared at all?
pub fn is_supported(account: &Account) -> bool {
    mail_key(account).is_some()
}

/// Where the one secret that signs in to this account lives.
fn mail_key(account: &Account) -> Option<String> {
    match account.provider.as_str() {
        "gmail" => Some(format!("gmail:{}:refresh", account.email)),
        "icloud" | "imap" => Some(imap::password_key(&account.provider, &account.email)),
        _ => None,
    }
}

fn calendar_prefix(account: &Account) -> Option<String> {
    (account.provider == "gmail").then(|| format!("gmail:{}:calendar", account.email))
}

fn mail_items(account: &Account, secret: &Secret, proof: &Proof) -> Vec<(String, Secret)> {
    let mut items = Vec::new();
    if let Some(tokens) = &proof.tokens {
        let prefix = format!("gmail:{}", account.email);
        items.push((format!("{prefix}:access"), tokens.access.clone()));
        items.push((format!("{prefix}:expires"), Secret::new(tokens.expires_at.to_string())));
    }
    items.push((mail_key(account).unwrap_or_default(), secret.clone()));
    items
}

/// One password signs in to both servers, so both have to be the same ones.
fn same_setup(ours: &Account, theirs: &SharedAccount) -> bool {
    if ours.provider != theirs.provider {
        return false;
    }
    ours.provider != "imap"
        || (ours.imap_host.eq_ignore_ascii_case(&theirs.imap_host)
            && ours.smtp_host.eq_ignore_ascii_case(&theirs.smtp_host)
            && (ours.imap_port, ours.smtp_port) == (theirs.imap_port, theirs.smtp_port)
            && ours.imap_security == theirs.imap_security
            && ours.smtp_security == theirs.smtp_security
            && ours.imap_username == theirs.imap_username
            && ours.smtp_username == theirs.smtp_username)
}

/// The row a new account gets. Gmail's and iCloud's servers are written here,
/// never taken from the message.
fn new_account(email: &str, theirs: &SharedAccount) -> Result<Option<Account>, AppError> {
    let (imap_host, smtp_host, color) = match theirs.provider.as_str() {
        "gmail" => ("imap.gmail.com".into(), "smtp.gmail.com".into(), "#0a84ff"),
        "icloud" => ("imap.mail.me.com".into(), "smtp.mail.me.com".into(), "#a0aec0"),
        "imap" => {
            for (port, label) in [(theirs.imap_port, "IMAP"), (theirs.smtp_port, "SMTP")] {
                providers::security_for_port(providers::port_from_i32(port, label)?)?;
            }
            if providers::TlsMode::parse(&theirs.imap_security)? != providers::TlsMode::Implicit {
                return Ok(None);
            }
            providers::TlsMode::parse(&theirs.smtp_security)?;
            (
                providers::validate_host(&theirs.imap_host)?,
                providers::validate_host(&theirs.smtp_host)?,
                "#8e8e93",
            )
        }
        _ => return Ok(None),
    };
    let generic = theirs.provider == "imap";
    Ok(Some(Account {
        id: uuid::Uuid::new_v4().to_string(),
        email: email.to_string(),
        display_name: theirs.display_name.clone(),
        provider: theirs.provider.clone(),
        imap_host,
        imap_port: if generic { theirs.imap_port } else { 993 },
        smtp_host,
        smtp_port: if generic { theirs.smtp_port } else { 587 },
        imap_security: if generic { theirs.imap_security.clone() } else { "implicit".into() },
        smtp_security: if generic { theirs.smtp_security.clone() } else { "starttls".into() },
        imap_username: theirs.imap_username.clone().filter(|_| generic),
        smtp_username: theirs.smtp_username.clone().filter(|_| generic),
        color: Some(color.into()),
        is_active: true,
        sort_order: 0,
        group_name: None,
        notify_enabled: true,
        track_opens_enabled: false,
        hidden_from_aggregates: false,
        triage_enabled: false,
        campaign_sender: false,
    }))
}

/// The sign-ins here known to be dead, and when to ask about each again: hourly
/// while it stays dead, but not while the last question is still undelivered.
#[derive(Default)]
pub struct Asking {
    dead: HashMap<String, (i64, Option<PathBuf>)>,
    /// Tried and working, so the next hint waits until then. A server that turns
    /// CXMail away for another reason gives one at every sync.
    fine: HashMap<String, i64>,
}

impl Asking {
    const AGAIN: i64 = 3_600;
    const SOON: i64 = 300;

    /// Never dropped: a calendar gives its hint once and then stops syncing.
    pub fn note(&mut self, email: String) {
        let next = self.fine.get(&email).copied().unwrap_or(0);
        self.dead.entry(email).or_insert((next, None));
    }

    pub fn due(&self, now: i64) -> Vec<String> {
        let undelivered = |file: &Option<PathBuf>| file.as_ref().is_some_and(|f| f.exists());
        let due = self.dead.iter().filter(|(_, (next, file))| now >= *next && !undelivered(file));
        due.map(|(email, _)| email.clone()).collect()
    }

    pub fn settle(&mut self, email: &str, asked: Result<Asked, AppError>, now: i64) {
        let entry = match asked {
            Ok(Asked::NoNeed) => {
                self.dead.remove(email);
                self.fine.insert(email.to_string(), now + Self::SOON);
                return;
            }
            Ok(Asked::Sent(file)) => (now + Self::AGAIN, Some(file)),
            Ok(Asked::CantTell) => (now + Self::SOON, None),
            Err(e) => {
                log::warn!("account sharing: could not ask about {email}: {e}");
                (now + Self::SOON, None)
            }
        };
        self.dead.insert(email.to_string(), entry);
    }
}

/// When to look again at a message that couldn't be settled: after a minute,
/// then less and less often, at least hourly.
#[derive(Default)]
pub struct Retries(HashMap<PathBuf, (u32, i64)>);

impl Retries {
    fn due(&self, path: &Path, now: i64) -> bool {
        self.0.get(path).is_none_or(|(_, next)| now >= *next)
    }

    fn later(&mut self, path: PathBuf, now: i64) {
        let (tries, next) = self.0.entry(path).or_default();
        *next = now + (60i64 << (*tries).min(6)).min(3_600);
        *tries += 1;
    }

    fn keep_only(&mut self, files: &[PathBuf]) {
        self.0.retain(|p, _| files.contains(p));
    }
}

//! The pairing key, the sealed message, and the two folders it waits in.
//!
//! A message is sealed with a key only the two Macs hold, so whatever carries
//! the file can delay or lose it, never read or change it.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use ring::hkdf;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use super::Outcome;
use crate::error::AppError;

const MAGIC: &[u8] = b"CXSHARE1";
const VERSION: u32 = 1;
const EXTENSION: &str = "cxshare";
/// A sealed sign-in is about 1 KB.
const MAX_FILE: u64 = 64 * 1024;
/// How long a message stays good: long enough for a laptop left closed over a
/// holiday.
pub const MAX_AGE: i64 = 14 * 86_400;
/// How far ahead of ours the other Mac's clock may be. A file from further ahead
/// waits until our clock gets there.
pub const MAX_AHEAD: i64 = 300;

// ── Pairing ─────────────────────────────────────────────────────────────────

/// What makes two Macs a pair: the key they share, and this Mac's own name in
/// the messages it sends.
pub struct Pairing {
    key: [u8; 32],
    device: String,
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pairing(…)")
    }
}

impl Pairing {
    /// From a delivered key: exactly 32 bytes in hex, as `openssl rand -hex 32`
    /// prints them. Anything shorter could be guessed, so nothing else is taken.
    pub fn from_key(hex: &str) -> Result<Self, AppError> {
        let bad = || AppError::General("The pairing key must be 64 hex characters.".into());
        let hex = hex.trim();
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let mut key = [0u8; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| bad())?;
        }
        Ok(Self { key, device: uuid::Uuid::new_v4().to_string() })
    }

    /// The Keychain item.
    pub fn to_item(&self) -> String {
        let hex: String = self.key.iter().map(|b| format!("{b:02x}")).collect();
        format!("{hex}:{}", self.device)
    }

    pub fn from_item(item: &str) -> Result<Self, AppError> {
        let (key, device) = item
            .split_once(':')
            .filter(|(_, d)| !d.is_empty())
            .ok_or_else(|| AppError::Keychain("The stored pairing is unreadable.".into()))?;
        Ok(Self { device: device.to_string(), ..Self::from_key(key)? })
    }

    /// Six characters that match on both Macs when the key does. One-way.
    pub fn check_code(&self) -> String {
        let mut out = [0u8; 6];
        self.derive(b"check code", ByteCount(6)).fill(&mut out).expect("6 bytes from HKDF");
        // No 0/o or 1/l/i, as in the email codes.
        const LETTERS: &[u8; 31] = b"23456789abcdefghjkmnpqrstuvwxyz";
        out.iter().map(|b| LETTERS[*b as usize % 31] as char).collect()
    }

    fn derive<L: hkdf::KeyType + Copy>(&self, purpose: &'static [u8], len: L) -> Derived<L> {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"cxmail account sharing v1").extract(&self.key);
        Derived { prk, purpose, len }
    }

    fn sealing_key(&self) -> LessSafeKey {
        let d = self.derive(b"seal", &CHACHA20_POLY1305);
        let info = [d.purpose];
        LessSafeKey::new(UnboundKey::from(d.prk.expand(&info, d.len).expect("a 32-byte key")))
    }
}

struct Derived<L> {
    prk: hkdf::Prk,
    purpose: &'static [u8],
    len: L,
}

impl Derived<ByteCount> {
    fn fill(&self, out: &mut [u8]) -> Result<(), ring::error::Unspecified> {
        self.prk.expand(&[self.purpose], self.len)?.fill(out)
    }
}

#[derive(Clone, Copy)]
struct ByteCount(usize);

impl hkdf::KeyType for ByteCount {
    fn len(&self) -> usize {
        self.0
    }
}

// ── The message ─────────────────────────────────────────────────────────────

/// A password or refresh token. Its `Debug` says nothing, so neither can a log
/// line or a failed assertion that prints whatever holds one.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// One account, with everything needed to sign in to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedAccount {
    pub provider: String,
    pub display_name: Option<String>,
    pub imap_host: String,
    pub imap_port: i32,
    pub imap_security: String,
    pub imap_username: Option<String>,
    pub smtp_host: String,
    pub smtp_port: i32,
    pub smtp_security: String,
    pub smtp_username: Option<String>,
    /// Hidden, or an outreach sender, on the Mac it came from.
    pub private: bool,
    /// Gmail's refresh token, or the password. Never an access token: the
    /// receiver mints its own, and that is the test.
    pub mail: Secret,
    /// The separate Google Calendar grant, when there is one.
    pub calendar: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Body {
    /// A person signed in here with the box ticked, or pressed Send. The only
    /// kind that can add an account.
    Add {
        account: SharedAccount,
        /// They picked this account by name, so it may return to a Mac it was
        /// removed from.
        by_name: bool,
    },
    /// An answer to `Ask`, or a fresh sign-in to an account that was already
    /// here. Can only fix an account the other Mac has.
    Repair { account: SharedAccount },
    /// "My sign-in for this address was refused. Does yours work?"
    Ask,
    /// What became of the last `Add` or `Repair`.
    Receipt { outcome: Outcome },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub v: u32,
    pub id: String,
    /// The sending Mac's [`Pairing`] device id.
    pub from: String,
    pub at: i64,
    pub email: String,
    pub body: Body,
}

/// Why a file was thrown away. Nothing on this Mac changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// Not sealed with our key, or altered since.
    Sealed,
    /// From a newer CXMail, or not a message at all.
    Unreadable,
    /// One of our own, come back.
    Ours,
    Expired,
    FromTheFuture,
}

pub fn new_message(pairing: &Pairing, email: &str, body: Body, now: i64) -> Message {
    Message {
        v: VERSION,
        id: uuid::Uuid::new_v4().to_string(),
        from: pairing.device.clone(),
        at: now,
        email: email.trim().to_string(),
        body,
    }
}

pub fn seal(pairing: &Pairing, message: &Message) -> Result<Vec<u8>, AppError> {
    let failed = || AppError::General("Could not seal the message.".into());
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).map_err(|_| failed())?;
    let mut data = serde_json::to_vec(message).map_err(|_| failed())?;
    pairing
        .sealing_key()
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(MAGIC),
            &mut data,
        )
        .map_err(|_| failed())?;
    Ok([MAGIC, &nonce, &data].concat())
}

/// Open a file and check it is one we should look at. Whether it was already
/// used is the caller's question: that needs the database.
pub fn open(pairing: &Pairing, file: &[u8], now: i64) -> Result<Message, Rejected> {
    let rest = file.strip_prefix(MAGIC).ok_or(Rejected::Sealed)?;
    if rest.len() < NONCE_LEN {
        return Err(Rejected::Sealed);
    }
    let (nonce, sealed) = rest.split_at(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| Rejected::Sealed)?;
    let mut data = sealed.to_vec();
    let plain = pairing
        .sealing_key()
        .open_in_place(nonce, Aad::from(MAGIC), &mut data)
        .map_err(|_| Rejected::Sealed)?;
    let message: Message = serde_json::from_slice(plain).map_err(|_| Rejected::Unreadable)?;
    if message.v != VERSION || message.id.len() != 36 || !message.email.contains('@') {
        return Err(Rejected::Unreadable);
    }
    if message.from == pairing.device {
        return Err(Rejected::Ours);
    }
    if message.at < now - MAX_AGE {
        return Err(Rejected::Expired);
    }
    if message.at > now + MAX_AHEAD {
        return Err(Rejected::FromTheFuture);
    }
    Ok(message)
}

// ── The folders ─────────────────────────────────────────────────────────────

/// `AccountShare/outbox` and `AccountShare/inbox` in the app's data folder.
/// `scripts/account_share_courier.py` moves files from each Mac's outbox to the
/// other's inbox.
#[derive(Debug, Clone)]
pub struct Folders {
    root: PathBuf,
}

impl Folders {
    pub fn new(app_data: &Path) -> Self {
        Self { root: app_data.join("AccountShare") }
    }

    pub fn inbox(&self) -> PathBuf {
        self.root.join("inbox")
    }

    pub fn outbox(&self) -> PathBuf {
        self.root.join("outbox")
    }

    pub fn create(&self) -> Result<(), AppError> {
        for dir in [&self.root, &self.inbox(), &self.outbox()] {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            if fs::symlink_metadata(dir)?.file_type().is_symlink() {
                return Err(AppError::General(format!("{} is a link", dir.display())));
            }
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// All there, and none of them a link to somewhere else.
    pub fn ready(&self) -> bool {
        [&self.root, &self.inbox(), &self.outbox()]
            .into_iter()
            .all(|dir| fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()))
    }

    /// Off: nothing sealed stays behind, and with no inbox the courier stops
    /// delivering here.
    pub fn remove(&self) -> Result<(), AppError> {
        match fs::remove_dir_all(&self.root) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Leave a sealed message for the courier. It appears whole or not at all.
    /// Doesn't create the folder: a missing one means sharing was just turned off.
    pub fn post(&self, sealed: &[u8]) -> Result<PathBuf, AppError> {
        let name = uuid::Uuid::new_v4().to_string();
        let part = self.outbox().join(format!("{name}.part"));
        let path = self.outbox().join(format!("{name}.{EXTENSION}"));
        let mut file =
            fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part)?;
        file.write_all(sealed)?;
        file.sync_all()?;
        fs::rename(&part, &path)?;
        Ok(path)
    }

    /// Everything waiting to be read, in no useful order.
    pub fn arrived(&self) -> Vec<PathBuf> {
        let Ok(dir) = fs::read_dir(self.inbox()) else { return Vec::new() };
        let mut files: Vec<PathBuf> = dir
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == EXTENSION))
            .collect();
        files.sort();
        files
    }

    /// Throw away what nobody will accept any more: our own files, nothing else.
    pub fn sweep(&self, now: i64) {
        for dir in [self.inbox(), self.outbox()] {
            let Ok(entries) = fs::read_dir(dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.extension().is_some_and(|e| e == EXTENSION || e == "part") {
                    continue;
                }
                let old = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .is_some_and(|t| (t.as_secs() as i64) < now - MAX_AGE);
                if old {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

/// Read one arrived file. `None` when it isn't an ordinary, small file: a link
/// or a pipe is not something the courier leaves.
pub fn read_file(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Ok(None);
    }
    let mut data = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut data)?;
    Ok((data.len() as u64 <= MAX_FILE).then_some(data))
}

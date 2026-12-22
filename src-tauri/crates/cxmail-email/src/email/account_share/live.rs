//! The real servers and the real Keychain.

use std::time::Duration;

use super::seal::Secret;
use super::{Probe, Proof, Tokens, Tried, Vault};
use crate::db::accounts::Account;
use crate::email::imap::{self, Login};
use crate::email::oauth2::{self, Refresh};
use crate::email::providers::{self, TlsMode};
use crate::error::AppError;
use crate::{keychain, secrets};

const LIMIT: Duration = Duration::from_secs(45);
const MAIL_SCOPE: &str = "https://mail.google.com/";

/// Google's addresses, so tests can stand in for them.
pub struct Live {
    pub token: String,
    pub userinfo: String,
    pub primary_calendar: String,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            token: secrets::GOOGLE_TOKEN_URI.into(),
            userinfo: oauth2::GOOGLE_USERINFO_URI.into(),
            primary_calendar:
                "https://www.googleapis.com/calendar/v3/users/me/calendarList/primary".into(),
        }
    }
}

impl Live {
    /// Mint an access token, check what it may do, and ask Google whose it is.
    async fn google(
        &self,
        secret: &Secret,
        allowed: impl Fn(&str) -> bool,
        whoami: &str,
        field: &str,
    ) -> Tried {
        let tokens = match oauth2::try_refresh(&self.token, secret.reveal()).await {
            Refresh::Granted { access, expires_at, scopes } => {
                Tokens { access, expires_at, scopes }
            }
            Refresh::Refused => return Tried::Refused,
            Refresh::Unclear(why) => return Tried::Unclear(why),
        };
        if tokens.scopes.is_empty() {
            return Tried::Unclear("Google didn't say what the sign-in allows".into());
        }
        if !allowed(&tokens.scopes) {
            return Tried::Refused;
        }
        match oauth2::google_field(whoami, tokens.access.reveal(), field).await {
            Ok(email) => Tried::Works(Proof { email, tokens: Some(tokens) }),
            Err(e) => Tried::Unclear(e.to_string()),
        }
    }
}

impl Probe for Live {
    async fn mail(&self, account: &Account, secret: &Secret) -> Tried {
        let work = async {
            let (host, port, username) = match account.provider.as_str() {
                "gmail" => {
                    let mail = |s: &str| s.split_whitespace().any(|s| s == MAIL_SCOPE);
                    return self.google(secret, mail, &self.userinfo, "email").await;
                }
                "icloud" => ("imap.mail.me.com".to_string(), 993, account.email.as_str()),
                "imap" => {
                    if !matches!(TlsMode::parse(&account.imap_security), Ok(TlsMode::Implicit)) {
                        return Tried::Unclear("this server's encryption isn't supported".into());
                    }
                    let host = providers::validate_host(&account.imap_host);
                    let port = providers::port_from_i32(account.imap_port, "IMAP");
                    let (Ok(host), Ok(port)) = (host, port) else {
                        return Tried::Unclear("the server address is invalid".into());
                    };
                    let username = account
                        .imap_username
                        .as_deref()
                        .filter(|u| !u.trim().is_empty())
                        .unwrap_or(&account.email);
                    (host, port, username)
                }
                other => return Tried::Unclear(format!("{other} accounts can't be checked")),
            };
            match imap::try_login(&host, port, username, secret.reveal()).await {
                // The most a mail server can say: this login name and password
                // are right. They are the account's own.
                Login::Accepted => {
                    Tried::Works(Proof { email: account.email.clone(), tokens: None })
                }
                Login::Refused => Tried::Refused,
                Login::Unclear(why) => Tried::Unclear(why),
            }
        };
        tokio::time::timeout(LIMIT, work)
            .await
            .unwrap_or_else(|_| Tried::Unclear("the server took too long".into()))
    }

    async fn calendar(&self, secret: &Secret) -> Tried {
        let enough = |s: &str| oauth2::missing_gcal_scopes(s).is_empty();
        tokio::time::timeout(
            LIMIT,
            // The primary calendar's id is the account's address. The grant has
            // no permission to ask for the address itself.
            self.google(secret, enough, &self.primary_calendar, "id"),
        )
        .await
        .unwrap_or_else(|_| Tried::Unclear("Google took too long".into()))
    }
}

/// The Keychain and nothing else. The file store behind
/// `keychain::store_credential` is scrambled, not encrypted, so a sign-in that
/// can't go in the Keychain isn't saved.
pub struct Keychain;

impl Vault for Keychain {
    fn get(&self, key: &str) -> Result<Option<Secret>, AppError> {
        // Our own sign-in may still be in the old file, so reading covers both,
        // and a failed read is an error rather than "no sign-in here".
        Ok(keychain::get_credential_strict(key)?.map(Secret::new))
    }
    fn put(&self, key: &str, value: &str) -> Result<(), AppError> {
        keychain::store_in_keychain_only(key, value)
    }
    fn remove(&self, key: &str) -> Result<(), AppError> {
        keychain::delete_from_keychain_only(key)
    }
    fn forget_copies(&self, keys: &[String]) {
        if let Err(e) = keychain::forget_file_copies(keys) {
            log::warn!("account sharing: an older copy of a sign-in is still in the file: {e}");
        }
    }
}

/// Where a sign-in made on this Mac goes: the Keychain, or the file for a
/// developer's build.
pub struct EitherStore;

impl Vault for EitherStore {
    fn get(&self, key: &str) -> Result<Option<Secret>, AppError> {
        Ok(keychain::get_credential_strict(key)?.map(Secret::new))
    }
    fn put(&self, key: &str, value: &str) -> Result<(), AppError> {
        keychain::store_and_check(key, value)
    }
    fn remove(&self, key: &str) -> Result<(), AppError> {
        keychain::delete_credential(key)
    }
    fn forget_copies(&self, _: &[String]) {}
}

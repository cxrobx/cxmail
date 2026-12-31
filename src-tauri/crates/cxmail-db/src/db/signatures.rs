//! Contextual email signatures (v68).
//!
//! Accounts and send-as aliases can define multiple named signature presets
//! (e.g. *Full*, *Short*) and bind each sending context (`new`, `reply`,
//! `styled`) to a preset or to explicit `None`.
//!
//! One resolver ([`resolve`]) serves desktop compose, the MCP server
//! (`compose_draft`, `edit_draft`, `compose_identity`, `list_accounts`), and
//! campaigns — so every surface picks the exact same signature for a given
//! `(account, from_address, context)`.
//!
//! Scope convention in `signature_defaults`: `identity_id = 0` is the
//! account-level default; a positive `identity_id` is a per-alias override
//! referencing `identities.id`. SQLite treats `NULL`s as distinct in composite
//! primary keys, so `0` keeps the PK honest and cleanly distinguishes "no alias
//! override (inherit account)" (row absent) from "alias explicitly uses no
//! signature" (row present with `signature_id = NULL`).

use crate::db::identities::{self, SendAsAddress};
use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignatureContext {
    New,
    Reply,
    Styled,
}

impl SignatureContext {
    pub const ALL: [Self; 3] = [Self::New, Self::Reply, Self::Styled];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Reply => "reply",
            Self::Styled => "styled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, AppError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "new" => Ok(Self::New),
            "reply" => Ok(Self::Reply),
            "styled" => Ok(Self::Styled),
            other => Err(AppError::General(format!(
                "Invalid signature context \"{other}\". Expected \"new\", \"reply\", or \"styled\"."
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignaturePreset {
    pub id: i64,
    pub account_id: String,
    /// `None` = account-level preset (available to primary and inherited by aliases).
    /// `Some(id)` = scoped to a specific `identities.id` alias row.
    pub identity_id: Option<i64>,
    pub name: String,
    pub html: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureDefault {
    pub account_id: String,
    /// `0` = account-level default; positive = alias `identities.id` override.
    pub identity_id: i64,
    pub context: SignatureContext,
    /// `None` = explicitly no signature for this context.
    pub signature_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureAccountConfig {
    pub presets: Vec<SignaturePreset>,
    pub defaults: Vec<SignatureDefault>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSignature {
    /// `None` only when resolved via legacy `identities.signature_html` fallback.
    pub id: Option<i64>,
    pub name: String,
    pub html: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSignatureResponse {
    pub resolved: Option<ResolvedSignature>,
    pub presets: Vec<SignaturePreset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureSelection<'a> {
    Auto,
    None,
    Named(&'a str),
}

impl<'a> SignatureSelection<'a> {
    pub fn parse(raw: Option<&'a str>) -> Self {
        let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::Auto;
        };
        if trimmed.eq_ignore_ascii_case("auto") {
            Self::Auto
        } else if trimmed.eq_ignore_ascii_case("none") {
            Self::None
        } else {
            Self::Named(trimmed)
        }
    }
}

/// Create the v68 tables and indexes. Safe to re-run.
pub(crate) fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS signatures (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            account_id  TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
            identity_id INTEGER REFERENCES identities(id) ON DELETE CASCADE,
            name        TEXT NOT NULL,
            html        TEXT NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_signatures_scope_name
            ON signatures(account_id, COALESCE(identity_id, 0), lower(trim(name)));
        CREATE INDEX IF NOT EXISTS idx_signatures_account
            ON signatures(account_id);

        CREATE TABLE IF NOT EXISTS signature_defaults (
            account_id   TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
            identity_id  INTEGER NOT NULL DEFAULT 0,
            context      TEXT NOT NULL CHECK (context IN ('new', 'reply', 'styled')),
            signature_id INTEGER REFERENCES signatures(id) ON DELETE SET NULL,
            PRIMARY KEY (account_id, identity_id, context)
        );",
    )
}

/// v68 migration: create tables and seed any non-empty `identities.signature_html`
/// as a `"Default"` preset assigned to `new` + `reply` (and `NULL` / None for `styled`).
///
/// Idempotent: any account that already has rows in `signatures` or
/// `signature_defaults` is skipped so a downgrade/re-run never clobbers edits.
pub(crate) fn migrate_v68(conn: &Connection) -> rusqlite::Result<()> {
    create_tables(conn)?;

    let mut acct_stmt = conn.prepare("SELECT id, email FROM accounts")?;
    let accounts: Vec<(String, String)> = acct_stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;

    for (account_id, account_email) in accounts {
        let already_migrated: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM signatures WHERE account_id = ?1)
                 OR EXISTS(SELECT 1 FROM signature_defaults WHERE account_id = ?1)",
            params![account_id],
            |row| row.get::<_, i32>(0).map(|v| v != 0),
        )?;
        if already_migrated {
            continue;
        }

        let mut id_stmt = conn.prepare(
            "SELECT id, email, signature_html, is_default
             FROM identities
             WHERE account_id = ?1
               AND signature_html IS NOT NULL
               AND trim(signature_html) != ''
             ORDER BY is_default DESC, id ASC",
        )?;
        let rows: Vec<(i64, String, String, bool)> = id_stmt
            .query_map(params![account_id], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get::<_, i32>(3)? != 0,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        if rows.is_empty() {
            continue;
        }

        let primary_key = identities::normalize_addr(&account_email);
        // Pick the row that represents the account-level signature: a row whose
        // email matches the account primary wins; else the `is_default` row.
        let primary_row_id = rows
            .iter()
            .find(|(_, email, _, _)| identities::normalize_addr(email) == primary_key)
            .or_else(|| rows.iter().find(|(_, _, _, is_def)| *is_def))
            .map(|(id, _, _, _)| *id);

        if let Some(pid) = primary_row_id {
            if let Some((_, _, html, _)) = rows.iter().find(|(id, _, _, _)| *id == pid) {
                conn.execute(
                    "INSERT INTO signatures (account_id, identity_id, name, html)
                     VALUES (?1, NULL, 'Default', ?2)",
                    params![account_id, html],
                )?;
                let sig_id = conn.last_insert_rowid();
                seed_scope_defaults(conn, &account_id, 0, sig_id)?;
            }
        }

        // Any other non-primary alias row with its own signature becomes an
        // alias-scoped `"Default"` preset with its own `new` + `reply` defaults.
        for (id, email, html, _) in &rows {
            if Some(*id) == primary_row_id {
                continue;
            }
            if identities::normalize_addr(email) == primary_key {
                continue;
            }
            conn.execute(
                "INSERT INTO signatures (account_id, identity_id, name, html)
                 VALUES (?1, ?2, 'Default', ?3)",
                params![account_id, id, html],
            )?;
            let sig_id = conn.last_insert_rowid();
            seed_scope_defaults(conn, &account_id, *id, sig_id)?;
        }
    }

    Ok(())
}

fn seed_scope_defaults(
    conn: &Connection,
    account_id: &str,
    identity_id: i64,
    sig_id: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO signature_defaults (account_id, identity_id, context, signature_id)
         VALUES (?1, ?2, 'new', ?3)",
        params![account_id, identity_id, sig_id],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO signature_defaults (account_id, identity_id, context, signature_id)
         VALUES (?1, ?2, 'reply', ?3)",
        params![account_id, identity_id, sig_id],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO signature_defaults (account_id, identity_id, context, signature_id)
         VALUES (?1, ?2, 'styled', NULL)",
        params![account_id, identity_id],
    )?;
    Ok(())
}

fn row_to_preset(row: &rusqlite::Row<'_>) -> rusqlite::Result<SignaturePreset> {
    Ok(SignaturePreset {
        id: row.get(0)?,
        account_id: row.get(1)?,
        identity_id: row.get(2)?,
        name: row.get(3)?,
        html: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

pub fn list_by_account(conn: &Connection, account_id: &str) -> Result<Vec<SignaturePreset>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, identity_id, name, html, created_at, updated_at
         FROM signatures
         WHERE account_id = ?1
         ORDER BY identity_id IS NOT NULL ASC, lower(trim(name)) ASC, id ASC",
    )?;
    let rows = stmt
        .query_map(params![account_id], row_to_preset)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn list_defaults_by_account(
    conn: &Connection,
    account_id: &str,
) -> Result<Vec<SignatureDefault>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT account_id, identity_id, context, signature_id
         FROM signature_defaults
         WHERE account_id = ?1
         ORDER BY identity_id ASC, context ASC",
    )?;
    let mut out = Vec::new();
    let rows = stmt.query_map(params![account_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<i64>>(3)?,
        ))
    })?;
    for row in rows {
        let (acct, identity_id, ctx_raw, signature_id) = row?;
        if let Ok(context) = SignatureContext::parse(&ctx_raw) {
            out.push(SignatureDefault {
                account_id: acct,
                identity_id,
                context,
                signature_id,
            });
        }
    }
    Ok(out)
}

pub fn get_account_config(
    conn: &Connection,
    account_id: &str,
) -> Result<SignatureAccountConfig, AppError> {
    Ok(SignatureAccountConfig {
        presets: list_by_account(conn, account_id)?,
        defaults: list_defaults_by_account(conn, account_id)?,
    })
}

/// Presets available when composing from `(account_id, alias_identity_id)`.
///
/// Alias-scoped presets come first and shadow an account-level preset with the
/// same case-insensitive name. Account-level presets follow.
pub fn list_for_address(
    conn: &Connection,
    account_id: &str,
    alias_identity_id: Option<i64>,
) -> Result<Vec<SignaturePreset>, AppError> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, account_id, identity_id, name, html, created_at, updated_at
         FROM signatures
         WHERE account_id = ?1
           AND (identity_id IS NULL OR (?2 IS NOT NULL AND identity_id = ?2))
         ORDER BY identity_id IS NULL ASC, lower(trim(name)) ASC, id ASC",
    ) else {
        // Pre-v68 read-only DB: no `signatures` table yet.
        return Ok(Vec::new());
    };
    let raw = stmt
        .query_map(params![account_id, alias_identity_id], row_to_preset)?
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(raw.len());
    for preset in raw {
        let key = preset.name.trim().to_ascii_lowercase();
        if seen.insert(key) {
            out.push(preset);
        }
    }
    Ok(out)
}

pub fn get_by_id(conn: &Connection, id: i64) -> Result<Option<SignaturePreset>, AppError> {
    let row = conn
        .query_row(
            "SELECT id, account_id, identity_id, name, html, created_at, updated_at
             FROM signatures WHERE id = ?1",
            params![id],
            row_to_preset,
        )
        .optional()?;
    Ok(row)
}

fn validate_preset_name(name: &str) -> Result<String, AppError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::General("Signature name cannot be empty.".into()));
    }
    if trimmed.len() > 80 {
        return Err(AppError::General(
            "Signature name must be 80 characters or fewer.".into(),
        ));
    }
    if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("auto") {
        return Err(AppError::General(format!(
            "\"{trimmed}\" is a reserved signature keyword. Choose another name."
        )));
    }
    Ok(trimmed.to_string())
}

/// Insert or update a named signature preset.
///
/// Caller is responsible for sanitizing `html` through ammonia before saving.
pub fn upsert(
    conn: &Connection,
    id: Option<i64>,
    account_id: &str,
    identity_id: Option<i64>,
    name: &str,
    html: &str,
) -> Result<SignaturePreset, AppError> {
    let clean_name = validate_preset_name(name)?;
    if html.trim().is_empty() {
        return Err(AppError::General("Signature content cannot be empty.".into()));
    }
    if let Some(iid) = identity_id {
        let owns_identity: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM identities WHERE id = ?1 AND account_id = ?2)",
                params![iid, account_id],
                |r| r.get::<_, i32>(0).map(|v| v != 0),
            )?;
        if !owns_identity {
            return Err(AppError::NotFound("Identity not found for this account.".into()));
        }
    }

    let row_id = match id {
        Some(existing_id) => {
            let updated = conn
                .execute(
                    "UPDATE signatures
                     SET name = ?2, html = ?3, identity_id = ?4, updated_at = datetime('now')
                     WHERE id = ?1 AND account_id = ?5",
                    params![existing_id, clean_name, html, identity_id, account_id],
                )
                .map_err(|e| map_unique_name_error(e, &clean_name))?;
            if updated == 0 {
                return Err(AppError::NotFound("Signature not found.".into()));
            }
            existing_id
        }
        None => {
            conn.execute(
                "INSERT INTO signatures (account_id, identity_id, name, html)
                 VALUES (?1, ?2, ?3, ?4)",
                params![account_id, identity_id, clean_name, html],
            )
            .map_err(|e| map_unique_name_error(e, &clean_name))?;
            conn.last_insert_rowid()
        }
    };

    get_by_id(conn, row_id)?
        .ok_or_else(|| AppError::General("Saved signature could not be reloaded.".into()))
}

fn map_unique_name_error(err: rusqlite::Error, name: &str) -> AppError {
    if let rusqlite::Error::SqliteFailure(ref code, _) = err {
        if code.code == rusqlite::ErrorCode::ConstraintViolation {
            return AppError::General(format!(
                "A signature named \"{name}\" already exists in this scope."
            ));
        }
    }
    AppError::Database(err)
}

pub fn delete(conn: &Connection, id: i64) -> Result<(), AppError> {
    conn.execute("DELETE FROM signatures WHERE id = ?1", params![id])?;
    Ok(())
}

/// Bind `(account_id, identity_id, context)` to a preset (`Some(sig_id)`) or
/// explicit None (`None`). `identity_id = 0` is the account-level default.
pub fn set_default(
    conn: &Connection,
    account_id: &str,
    identity_id: i64,
    context: SignatureContext,
    signature_id: Option<i64>,
) -> Result<(), AppError> {
    if identity_id < 0 {
        return Err(AppError::General("Invalid identity scope.".into()));
    }
    if identity_id > 0 {
        let owns_identity: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM identities WHERE id = ?1 AND account_id = ?2)",
            params![identity_id, account_id],
            |r| r.get::<_, i32>(0).map(|v| v != 0),
        )?;
        if !owns_identity {
            return Err(AppError::NotFound("Identity not found for this account.".into()));
        }
    }
    if let Some(sid) = signature_id {
        let valid: bool = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM signatures
                WHERE id = ?1 AND account_id = ?2
                  AND (identity_id IS NULL OR (?3 > 0 AND identity_id = ?3))
            )",
            params![sid, account_id, identity_id],
            |r| r.get::<_, i32>(0).map(|v| v != 0),
        )?;
        if !valid {
            return Err(AppError::General(
                "Selected signature does not belong to this account/alias scope.".into(),
            ));
        }
    }

    conn.execute(
        "INSERT INTO signature_defaults (account_id, identity_id, context, signature_id)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(account_id, identity_id, context)
         DO UPDATE SET signature_id = excluded.signature_id",
        params![account_id, identity_id, context.as_str(), signature_id],
    )?;
    Ok(())
}

/// Remove a per-alias default override so the alias inherits the account default again.
pub fn clear_alias_default(
    conn: &Connection,
    account_id: &str,
    identity_id: i64,
    context: SignatureContext,
) -> Result<(), AppError> {
    if identity_id <= 0 {
        return Err(AppError::General(
            "Account-level defaults cannot inherit; set to None instead.".into(),
        ));
    }
    conn.execute(
        "DELETE FROM signature_defaults
         WHERE account_id = ?1 AND identity_id = ?2 AND context = ?3",
        params![account_id, identity_id, context.as_str()],
    )?;
    Ok(())
}

fn account_has_modern_config(conn: &Connection, account_id: &str) -> Option<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM signatures WHERE account_id = ?1)
             OR EXISTS(SELECT 1 FROM signature_defaults WHERE account_id = ?1)",
        params![account_id],
        |row| row.get::<_, i32>(0).map(|v| v != 0),
    )
    .ok()
}

fn alias_has_modern_config(conn: &Connection, account_id: &str, identity_id: i64) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM signatures WHERE account_id = ?1 AND identity_id = ?2)
             OR EXISTS(SELECT 1 FROM signature_defaults WHERE account_id = ?1 AND identity_id = ?2)",
        params![account_id, identity_id],
        |row| row.get::<_, i32>(0).map(|v| v != 0),
    )
    .unwrap_or(false)
}

fn legacy_default_signature(conn: &Connection, account_id: &str) -> Option<String> {
    identities::list_by_account(conn, account_id)
        .ok()
        .and_then(|ids| ids.into_iter().find(|i| i.is_default))
        .and_then(|i| i.signature_html)
        .filter(|s| !s.trim().is_empty())
}

fn legacy_signature_for_send_as(
    conn: &Connection,
    account_id: &str,
    from: &SendAsAddress,
) -> Option<String> {
    from.signature_html
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| legacy_default_signature(conn, account_id))
}

fn lookup_default_row(
    conn: &Connection,
    account_id: &str,
    identity_id: i64,
    context: SignatureContext,
) -> Result<Option<Option<i64>>, AppError> {
    let row = conn
        .query_row(
            "SELECT signature_id FROM signature_defaults
             WHERE account_id = ?1 AND identity_id = ?2 AND context = ?3",
            params![account_id, identity_id, context.as_str()],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?;
    Ok(row)
}

fn load_preset_as_resolved(
    conn: &Connection,
    sig_id: i64,
) -> Result<Option<ResolvedSignature>, AppError> {
    Ok(get_by_id(conn, sig_id)?
        .filter(|p| !p.html.trim().is_empty())
        .map(|p| ResolvedSignature {
            id: Some(p.id),
            name: p.name,
            html: p.html,
        }))
}

/// Canonical signature resolver shared across Desktop Compose, MCP, and Campaigns.
///
/// Precedence:
/// 1. `SignatureSelection::None` → `Ok(None)`.
/// 2. `SignatureSelection::Named(name)` → match case-insensitively across alias
///    presets then account presets; unknown names return an error.
/// 3. `SignatureSelection::Auto`:
///    - Alias-level `signature_defaults` row (if alias has one; explicit `NULL`
///      stops inheritance and returns `None`).
///    - Account-level `signature_defaults` row (`identity_id = 0`).
///    - Pre-v68 / legacy-only fallback: `identities.signature_html` for `New`
///      and `Reply`, `None` for `Styled`.
pub fn resolve(
    conn: &Connection,
    account_id: &str,
    from: &SendAsAddress,
    context: SignatureContext,
    selection: SignatureSelection<'_>,
) -> Result<Option<ResolvedSignature>, AppError> {
    if matches!(selection, SignatureSelection::None) {
        return Ok(None);
    }

    let alias_id = if from.is_primary {
        None
    } else {
        from.identity_id
    };

    let has_modern = account_has_modern_config(conn, account_id);

    if let SignatureSelection::Named(requested) = selection {
        let needle = requested.trim().to_ascii_lowercase();
        let presets = if has_modern.is_some() {
            list_for_address(conn, account_id, alias_id)?
        } else {
            Vec::new()
        };
        if let Some(hit) = presets
            .iter()
            .find(|p| p.name.trim().to_ascii_lowercase() == needle)
        {
            return Ok(Some(ResolvedSignature {
                id: Some(hit.id),
                name: hit.name.clone(),
                html: hit.html.clone(),
            }));
        }
        // Legacy fallback when the account hasn't created any modern presets yet.
        if has_modern != Some(true) && needle == "default" {
            if let Some(html) = legacy_signature_for_send_as(conn, account_id, from) {
                return Ok(Some(ResolvedSignature {
                    id: None,
                    name: "Default".into(),
                    html,
                }));
            }
        }
        let available = if presets.is_empty() {
            "none configured".to_string()
        } else {
            presets
                .iter()
                .map(|p| format!("\"{}\"", p.name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        return Err(AppError::General(format!(
            "Unknown signature \"{requested}\" for {}. Available: {available} (or \"none\").",
            from.email
        )));
    }

    // Auto (contextual default) resolution.
    match has_modern {
        Some(true) => {
            if let Some(aid) = alias_id {
                if let Some(opt_sig_id) = lookup_default_row(conn, account_id, aid, context)? {
                    return match opt_sig_id {
                        Some(sid) => load_preset_as_resolved(conn, sid),
                        None => Ok(None),
                    };
                }
                // An alias row written directly to `identities.signature_html`
                // without modern alias config still honors its own signature on
                // New/Reply (never Styled) before falling back to account defaults.
                if !alias_has_modern_config(conn, account_id, aid) && context != SignatureContext::Styled {
                    if let Some(html) = from.signature_html.as_ref().filter(|s| !s.trim().is_empty()) {
                        return Ok(Some(ResolvedSignature {
                            id: None,
                            name: "Default".into(),
                            html: html.clone(),
                        }));
                    }
                }
            }

            if let Some(opt_sig_id) = lookup_default_row(conn, account_id, 0, context)? {
                return match opt_sig_id {
                    Some(sid) => load_preset_as_resolved(conn, sid),
                    None => Ok(None),
                };
            }

            Ok(None)
        }
        // Either pre-v68 DB (`None`) or account has no rows in `signatures`/`signature_defaults` yet (`Some(false)`).
        _ => {
            if context == SignatureContext::Styled {
                return Ok(None);
            }
            Ok(
                legacy_signature_for_send_as(conn, account_id, from).map(|html| {
                    ResolvedSignature {
                        id: None,
                        name: "Default".into(),
                        html,
                    }
                }),
            )
        }
    }
}

/// Fewest letters and digits a signature needs before it is matched in sent
/// text. Below this ("Chris", "Thanks, Sam") it could be the closing the user
/// typed, which is exactly what voice learning must keep.
const MIN_SIGNATURE_CHARS: usize = 20;

/// Letters and digits only, lower-cased. Sent copies lose the signature's line
/// breaks and run its cells together, so spacing can't be part of the match.
fn letters(text: &str) -> Vec<(usize, char)> {
    text.char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .flat_map(|(i, c)| c.to_lowercase().map(move |l| (i, l)))
        .collect()
}

/// Every signature this account can add to a message, ready for
/// [`cut_signature`].
pub fn match_keys(conn: &Connection, account_id: &str) -> Vec<Vec<char>> {
    let mut stmt = match conn.prepare(
        "SELECT html FROM signatures WHERE account_id = ?1
         UNION SELECT signature_html FROM identities
         WHERE account_id = ?1 AND signature_html IS NOT NULL",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let Ok(rows) = stmt.query_map(params![account_id], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    let mut keys: Vec<Vec<char>> = rows
        .flatten()
        .map(|html| {
            letters(&cxmail_core::mail::text::html_to_plain_text(&html))
                .into_iter()
                .map(|(_, c)| c)
                .collect()
        })
        .filter(|key: &Vec<char>| key.len() >= MIN_SIGNATURE_CHARS)
        .collect();
    // Longest first, so a short preset can't cut a longer one in half.
    keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
    keys
}

/// Cut `text` where one of the account's own signatures starts. What follows a
/// signature is quoted history, so it goes too; a message that is only a
/// signature leaves nothing. An edited or unknown signature
/// matches nothing and the text is returned whole: leaving a signature in is a
/// smaller mistake than deleting something the user wrote.
pub fn cut_signature<'a>(text: &'a str, keys: &[Vec<char>]) -> &'a str {
    if keys.is_empty() {
        return text;
    }
    let body = letters(text);
    for key in keys {
        let found = body
            .windows(key.len())
            .position(|w| w.iter().map(|(_, c)| c).eq(key.iter()));
        if let Some(at) = found {
            return text[..body[at].0].trim_end();
        }
    }
    text
}

/// Concise human/agent-readable summary for MCP `list_accounts`.
///
/// Examples:
/// - `none`
/// - `new=Full, reply=Short, styled=none`
/// - `new=Full, reply=Short, styled=none (available: Full, Short, Formal)`
pub fn describe_for_account(
    conn: &Connection,
    account_id: &str,
    primary_from: &SendAsAddress,
) -> String {
    let presets = list_by_account(conn, account_id).unwrap_or_default();
    let new_sig = resolve(
        conn,
        account_id,
        primary_from,
        SignatureContext::New,
        SignatureSelection::Auto,
    )
    .ok()
    .flatten();
    let reply_sig = resolve(
        conn,
        account_id,
        primary_from,
        SignatureContext::Reply,
        SignatureSelection::Auto,
    )
    .ok()
    .flatten();
    let styled_sig = resolve(
        conn,
        account_id,
        primary_from,
        SignatureContext::Styled,
        SignatureSelection::Auto,
    )
    .ok()
    .flatten();

    if presets.is_empty() && new_sig.is_none() && reply_sig.is_none() && styled_sig.is_none() {
        return "none".to_string();
    }

    fn label(s: &Option<ResolvedSignature>) -> &str {
        s.as_ref().map(|r| r.name.as_str()).unwrap_or("none")
    }
    let summary = format!(
        "new={}, reply={}, styled={}",
        label(&new_sig),
        label(&reply_sig),
        label(&styled_sig)
    );

    // Collect distinct preset names not already shown in the defaults summary.
    let shown: HashSet<String> = [&new_sig, &reply_sig, &styled_sig]
        .into_iter()
        .flatten()
        .map(|s| s.name.trim().to_ascii_lowercase())
        .collect();
    let mut extras = Vec::new();
    let mut seen_extra = HashSet::new();
    for p in &presets {
        let key = p.name.trim().to_ascii_lowercase();
        if !shown.contains(&key) && seen_extra.insert(key) {
            extras.push(p.name.as_str());
        }
    }
    if extras.is_empty() {
        summary
    } else {
        format!("{summary}; other presets: {}", extras.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::identities::{self, Identity};

    fn setup_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES ('acct', 'chris@example.com', 'gmail', 'imap.gmail.com', 'smtp.gmail.com')",
            [],
        )
        .unwrap();
        conn
    }

    fn primary(conn: &Connection) -> SendAsAddress {
        identities::send_as_addresses(conn, "acct", "chris@example.com", Some("Chris"))
            .unwrap()
            .into_iter()
            .find(|a| a.is_primary)
            .unwrap()
    }

    #[test]
    fn contextual_defaults_resolve_new_reply_and_styled() {
        let conn = setup_db();
        let full = upsert(&conn, None, "acct", None, "Full", "<p>Full Sig</p>").unwrap();
        let short = upsert(&conn, None, "acct", None, "Short", "<p>— Chris</p>").unwrap();
        set_default(&conn, "acct", 0, SignatureContext::New, Some(full.id)).unwrap();
        set_default(&conn, "acct", 0, SignatureContext::Reply, Some(short.id)).unwrap();
        set_default(&conn, "acct", 0, SignatureContext::Styled, None).unwrap();

        let from = primary(&conn);
        assert_eq!(
            resolve(&conn, "acct", &from, SignatureContext::New, SignatureSelection::Auto)
                .unwrap()
                .map(|s| s.name),
            Some("Full".into())
        );
        assert_eq!(
            resolve(&conn, "acct", &from, SignatureContext::Reply, SignatureSelection::Auto)
                .unwrap()
                .map(|s| s.name),
            Some("Short".into())
        );
        assert_eq!(
            resolve(&conn, "acct", &from, SignatureContext::Styled, SignatureSelection::Auto)
                .unwrap(),
            None
        );

        // Explicit named override works even on Styled, case-insensitively.
        assert_eq!(
            resolve(
                &conn,
                "acct",
                &from,
                SignatureContext::Styled,
                SignatureSelection::Named("short"),
            )
            .unwrap()
            .map(|s| s.html),
            Some("<p>— Chris</p>".into())
        );

        // Explicit "none" suppresses on New.
        assert_eq!(
            resolve(&conn, "acct", &from, SignatureContext::New, SignatureSelection::None)
                .unwrap(),
            None
        );

        // Unknown preset name returns an error listing available presets.
        let err = resolve(
            &conn,
            "acct",
            &from,
            SignatureContext::New,
            SignatureSelection::Named("Fancy"),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("Unknown signature") && err.contains("Full") && err.contains("Short"), "{err}");
    }

    #[test]
    fn alias_inherits_account_defaults_and_supports_explicit_none_override() {
        let conn = setup_db();
        let alias_id = identities::insert(
            &conn,
            &Identity {
                id: None,
                account_id: "acct".into(),
                email: "sales@example.com".into(),
                display_name: Some("Sales".into()),
                signature_html: None,
                is_default: false,
            },
        )
        .unwrap();

        let full = upsert(&conn, None, "acct", None, "Full", "<p>Account Full</p>").unwrap();
        let alias_sig =
            upsert(&conn, None, "acct", Some(alias_id), "Sales", "<p>Sales Team</p>").unwrap();
        set_default(&conn, "acct", 0, SignatureContext::New, Some(full.id)).unwrap();
        set_default(&conn, "acct", 0, SignatureContext::Reply, Some(full.id)).unwrap();

        let alias_addr = identities::send_as_addresses(&conn, "acct", "chris@example.com", None)
            .unwrap()
            .into_iter()
            .find(|a| a.email == "sales@example.com")
            .unwrap();

        // Without alias defaults, inherits account's default.
        assert_eq!(
            resolve(&conn, "acct", &alias_addr, SignatureContext::New, SignatureSelection::Auto)
                .unwrap()
                .map(|s| s.html),
            Some("<p>Account Full</p>".into())
        );

        // Override alias New → Sales, Reply → explicit None.
        set_default(&conn, "acct", alias_id, SignatureContext::New, Some(alias_sig.id)).unwrap();
        set_default(&conn, "acct", alias_id, SignatureContext::Reply, None).unwrap();

        assert_eq!(
            resolve(&conn, "acct", &alias_addr, SignatureContext::New, SignatureSelection::Auto)
                .unwrap()
                .map(|s| s.html),
            Some("<p>Sales Team</p>".into())
        );
        assert_eq!(
            resolve(&conn, "acct", &alias_addr, SignatureContext::Reply, SignatureSelection::Auto)
                .unwrap(),
            None
        );

        // Clearing alias Reply override restores inheritance from account.
        clear_alias_default(&conn, "acct", alias_id, SignatureContext::Reply).unwrap();
        assert_eq!(
            resolve(&conn, "acct", &alias_addr, SignatureContext::Reply, SignatureSelection::Auto)
                .unwrap()
                .map(|s| s.html),
            Some("<p>Account Full</p>".into())
        );
    }

    #[test]
    fn migrate_v68_seeds_existing_identities_idempotently_and_skips_styled() {
        let conn = setup_db();
        identities::insert(
            &conn,
            &Identity {
                id: None,
                account_id: "acct".into(),
                email: "chris@example.com".into(),
                display_name: Some("Chris".into()),
                signature_html: Some("<p>Primary Sig</p>".into()),
                is_default: true,
            },
        )
        .unwrap();
        identities::insert(
            &conn,
            &Identity {
                id: None,
                account_id: "acct".into(),
                email: "team@example.com".into(),
                display_name: Some("Team".into()),
                signature_html: Some("<p>Team Sig</p>".into()),
                is_default: false,
            },
        )
        .unwrap();

        migrate_v68(&conn).unwrap();
        // Second run must be a no-op (no duplicate rows, no errors).
        migrate_v68(&conn).unwrap();

        let presets = list_by_account(&conn, "acct").unwrap();
        assert_eq!(presets.len(), 2);

        let addrs = identities::send_as_addresses(&conn, "acct", "chris@example.com", None).unwrap();
        let prim = addrs.iter().find(|a| a.is_primary).unwrap();
        let team = addrs.iter().find(|a| a.email == "team@example.com").unwrap();

        assert_eq!(
            resolve(&conn, "acct", prim, SignatureContext::New, SignatureSelection::Auto)
                .unwrap()
                .map(|s| s.html),
            Some("<p>Primary Sig</p>".into())
        );
        assert_eq!(
            resolve(&conn, "acct", prim, SignatureContext::Styled, SignatureSelection::Auto).unwrap(),
            None
        );
        assert_eq!(
            resolve(&conn, "acct", team, SignatureContext::Reply, SignatureSelection::Auto)
                .unwrap()
                .map(|s| s.html),
            Some("<p>Team Sig</p>".into())
        );
        assert_eq!(
            resolve(&conn, "acct", team, SignatureContext::Styled, SignatureSelection::Auto).unwrap(),
            None
        );
    }

    #[test]
    fn reserved_and_duplicate_names_are_rejected() {
        let conn = setup_db();
        assert!(upsert(&conn, None, "acct", None, "none", "<p>x</p>").is_err());
        assert!(upsert(&conn, None, "acct", None, "AUTO", "<p>x</p>").is_err());
        assert!(upsert(&conn, None, "acct", None, "  ", "<p>x</p>").is_err());
        upsert(&conn, None, "acct", None, "Full", "<p>1</p>").unwrap();
        assert!(upsert(&conn, None, "acct", None, "full", "<p>2</p>").is_err());
    }

    #[test]
    fn describe_for_account_formats_defaults_and_extra_presets() {
        let conn = setup_db();
        let from = primary(&conn);
        assert_eq!(describe_for_account(&conn, "acct", &from), "none");

        let full = upsert(&conn, None, "acct", None, "Full", "<p>Full</p>").unwrap();
        let short = upsert(&conn, None, "acct", None, "Short", "<p>Short</p>").unwrap();
        upsert(&conn, None, "acct", None, "Formal", "<p>Formal</p>").unwrap();
        set_default(&conn, "acct", 0, SignatureContext::New, Some(full.id)).unwrap();
        set_default(&conn, "acct", 0, SignatureContext::Reply, Some(short.id)).unwrap();
        set_default(&conn, "acct", 0, SignatureContext::Styled, None).unwrap();

        assert_eq!(
            describe_for_account(&conn, "acct", &from),
            "new=Full, reply=Short, styled=none; other presets: Formal"
        );
    }

    #[test]
    fn cuts_only_the_accounts_own_signature() {
        let conn = setup_db();
        let account: String =
            conn.query_row("SELECT id FROM accounts LIMIT 1", [], |r| r.get(0)).unwrap();
        for (name, html) in [
            ("Full", "<div>Fixture Co</div><b>Sam Fixture</b><br>+1 (555) 010-0199 | sam@outbox.example"),
            ("Short", "Sam"),
        ] {
            conn.execute(
                "INSERT INTO signatures (account_id, name, html) VALUES (?1, ?2, ?3)",
                params![account, name, html],
            )
            .unwrap();
        }
        let keys = match_keys(&conn, &account);
        // A sent copy runs the cells together and the quote straight on.
        assert_eq!(
            cut_signature(
                "Hi Pat,\nWorks for me.\nThanks!\n Fixture CoSam Fixture +1 (555) 010-0199 | sam@outbox.examplePat wrote on 1/2/2026, 3:04 PM:Old text",
                &keys
            ),
            "Hi Pat,\nWorks for me.\nThanks!"
        );
        // "Sam" alone is too short to be told apart from a typed closing, and an
        // edited signature isn't ours to cut.
        for kept in [
            "See you then.\nThanks,\nSam",
            "Works for me.\nFixture Co\nSam Fixture\n+1 (555) 010-0142",
        ] {
            assert_eq!(cut_signature(kept, &keys), kept);
        }
        assert_eq!(
            cut_signature("Fixture Co Sam Fixture +1 (555) 010-0199 | sam@outbox.example", &keys),
            ""
        );
    }
}

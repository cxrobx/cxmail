// Google "Desktop app" OAuth client. Its client_secret is still required on code exchange and
// refresh even
// with PKCE (verified; a new Desktop client won't change that) and Google treats it as
// non-confidential.
// Both values stay out of this public source to protect the release project's 100-user lifetime
// cap.
// Release builds get them from CI, dev builds from the Keychain (scripts/dev-signed.sh).
// A build without them has no Gmail sign-in: use an app password or export your own client before
// building.
pub const GOOGLE_CLIENT_ID: &str = match option_env!("CXMAIL_GOOGLE_CLIENT_ID") {
    Some(value) => value,
    None => "",
};
pub const GOOGLE_CLIENT_SECRET: &str = match option_env!("CXMAIL_GOOGLE_CLIENT_SECRET") {
    Some(value) => value,
    None => "",
};
pub const GOOGLE_AUTH_URI: &str = "https://accounts.google.com/o/oauth2/auth";
pub const GOOGLE_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

// Microsoft public client (PKCE, NO secret). Keep the `http://localhost` redirect under
// publicClient, not web,
// or Azure demands a client secret. The default is the real production ID (a public identifier,
// safe in
// source) so dev builds can add Outlook accounts; CI may override via CXMAIL_MS_CLIENT_ID.
pub const MS_CLIENT_ID: &str = match option_env!("CXMAIL_MS_CLIENT_ID") {
    Some(value) => value,
    None => "be24a6c6-2d4d-46ed-b466-b1cb253f2224",
};
pub const MS_AUTH_URI: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/authorize";
pub const MS_TOKEN_URI: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";

pub fn require_client_id(provider: &str) -> Result<&'static str, crate::error::AppError> {
    let value = match provider {
        "gmail" => GOOGLE_CLIENT_ID,
        "outlook" => MS_CLIENT_ID,
        _ => "",
    };
    // Google's token endpoint rejects an exchange without the secret (see the
    // header comment), so an ID without its secret is "not configured" too —
    // better reported here than as a failed exchange after the consent screen.
    let secret_present = match provider {
        "gmail" => !GOOGLE_CLIENT_SECRET.trim().is_empty(),
        _ => true,
    };
    if value.trim().is_empty() || !secret_present {
        Err(crate::error::AppError::OAuth2(format!(
            "{provider} OAuth is not configured in this build"
        )))
    } else {
        Ok(value)
    }
}

//! OAuth 2 with PKCE: the application has no secret, which is what a
//! desktop program and a web page need.

use crate::hash::hex;
use crate::platform::{HttpRequest, HttpResponse, Platform, SyncError};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const AUTHORIZE: &str = "https://www.dropbox.com/oauth2/authorize";
const TOKEN: &str = "https://api.dropboxapi.com/oauth2/token";
const REVOKE: &str = "https://api.dropboxapi.com/2/auth/token/revoke";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Tokens {
    pub access_token: String,
    pub expires_at_ms: u64,
    pub refresh_token: String,
    #[serde(default)]
    pub account_id: String,
}

/// An authorization that was started and waits for its code. It is part of
/// the saved state because the web application leaves the page meanwhile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct PendingAuth {
    pub verifier: String,
    pub state: String,
    pub redirect_uri: Option<String>,
}

pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn form(pairs: &[(&str, &str)]) -> Vec<u8> {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
        .into_bytes()
}

pub(crate) fn begin<P: Platform>(
    platform: &P,
    app_key: &str,
    redirect_uri: Option<&str>,
) -> (String, PendingAuth) {
    let mut random = [0u8; 48];
    platform.random_bytes(&mut random);
    // 43 characters of the unreserved set, as RFC 7636 asks.
    let verifier = URL_SAFE_NO_PAD.encode(&random[..32]);
    let state = hex(&random[32..]);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = format!(
        "{AUTHORIZE}?client_id={}&response_type=code&token_access_type=offline\
         &code_challenge_method=S256&code_challenge={challenge}&state={state}",
        percent_encode(app_key)
    );
    if let Some(uri) = redirect_uri {
        url.push_str("&redirect_uri=");
        url.push_str(&percent_encode(uri));
    }
    let pending = PendingAuth {
        verifier,
        state,
        redirect_uri: redirect_uri.map(str::to_owned),
    };
    (url, pending)
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
    account_id: Option<String>,
}

async fn token_request<P: Platform>(
    platform: &P,
    body: Vec<u8>,
) -> Result<TokenResponse, SyncError> {
    let response = platform
        .http(HttpRequest {
            method: "POST",
            url: TOKEN.into(),
            headers: vec![(
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            )],
            body,
        })
        .await
        .map_err(SyncError::Network)?;
    if response.status == 200 {
        return serde_json::from_slice(&response.body).map_err(|e| SyncError::Api {
            status: 200,
            summary: format!("unreadable token response: {e}"),
        });
    }
    Err(token_error(&response))
}

fn token_error(response: &HttpResponse) -> SyncError {
    let text = String::from_utf8_lossy(&response.body).into_owned();
    // 400 with invalid_grant: the code or the refresh token is not valid
    // (any more). Everything else may pass.
    if response.status == 400 || response.status == 401 {
        SyncError::Auth(text)
    } else if response.status == 429 {
        SyncError::RateLimited(retry_after(response))
    } else {
        SyncError::Api {
            status: response.status,
            summary: text,
        }
    }
}

pub(crate) fn retry_after(response: &HttpResponse) -> u64 {
    response
        .header("Retry-After")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(30)
}

fn expires_at<P: Platform>(platform: &P, expires_in: Option<u64>) -> u64 {
    platform.now_ms() + expires_in.unwrap_or(14_400) * 1000
}

pub(crate) async fn finish<P: Platform>(
    platform: &P,
    app_key: &str,
    pending: &PendingAuth,
    code: &str,
) -> Result<Tokens, SyncError> {
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code.trim()),
        ("client_id", app_key),
        ("code_verifier", pending.verifier.as_str()),
    ];
    if let Some(uri) = &pending.redirect_uri {
        pairs.push(("redirect_uri", uri));
    }
    let r = token_request(platform, form(&pairs)).await?;
    let Some(refresh_token) = r.refresh_token else {
        return Err(SyncError::Auth("Dropbox sent no refresh token".into()));
    };
    Ok(Tokens {
        access_token: r.access_token,
        expires_at_ms: expires_at(platform, r.expires_in),
        refresh_token,
        account_id: r.account_id.unwrap_or_default(),
    })
}

pub(crate) async fn refresh<P: Platform>(
    platform: &P,
    app_key: &str,
    tokens: &mut Tokens,
) -> Result<(), SyncError> {
    let r = token_request(
        platform,
        form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &tokens.refresh_token),
            ("client_id", app_key),
        ]),
    )
    .await?;
    tokens.access_token = r.access_token;
    tokens.expires_at_ms = expires_at(platform, r.expires_in);
    Ok(())
}

/// Best effort: the link is forgotten locally whatever Dropbox answers.
pub(crate) async fn revoke<P: Platform>(platform: &P, tokens: &Tokens) {
    let _ = platform
        .http(HttpRequest {
            method: "POST",
            url: REVOKE.into(),
            headers: vec![
                (
                    "Authorization".into(),
                    format!("Bearer {}", tokens.access_token),
                ),
                ("Content-Type".into(), "application/json".into()),
            ],
            // An RPC call without arguments still wants a JSON body.
            body: b"null".to_vec(),
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_reserved_characters() {
        assert_eq!(
            percent_encode("https://www.notepadex.com/app/"),
            "https%3A%2F%2Fwww.notepadex.com%2Fapp%2F"
        );
        assert_eq!(percent_encode("a-b_c.d~e"), "a-b_c.d~e");
    }
}

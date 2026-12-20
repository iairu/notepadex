//! OAuth 2 with PKCE: the application has no secret, which is what a
//! desktop program and a web page need. (Google still asks for the
//! "secret" of its client, which it does not treat as one for desktop
//! programs: [`Client::secret`].)

use crate::hash::hex;
use crate::platform::{HttpRequest, HttpResponse, Platform, SyncError};
use crate::provider::{Client, Provider};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const DROPBOX_AUTHORIZE: &str = "https://www.dropbox.com/oauth2/authorize";
const DROPBOX_TOKEN: &str = "https://api.dropboxapi.com/oauth2/token";
const DROPBOX_REVOKE: &str = "https://api.dropboxapi.com/2/auth/token/revoke";

const GOOGLE_AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_REVOKE: &str = "https://oauth2.googleapis.com/revoke";
/// The application data folder of Drive, and nothing else.
const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";

const MICROSOFT_AUTHORIZE: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/authorize";
const MICROSOFT_TOKEN: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";
/// The app folder of OneDrive, and a refresh token.
const MICROSOFT_SCOPE: &str = "Files.ReadWrite.AppFolder offline_access";

fn authorize_url(provider: Provider) -> &'static str {
    match provider {
        Provider::Dropbox => DROPBOX_AUTHORIZE,
        Provider::GoogleDrive => GOOGLE_AUTHORIZE,
        Provider::OneDrive => MICROSOFT_AUTHORIZE,
    }
}

fn token_url(provider: Provider) -> &'static str {
    match provider {
        Provider::Dropbox => DROPBOX_TOKEN,
        Provider::GoogleDrive => GOOGLE_TOKEN,
        Provider::OneDrive => MICROSOFT_TOKEN,
    }
}

/// What each service needs, beyond the standard parameters, to hand out a
/// refresh token for the right access.
fn authorize_extra(provider: Provider) -> String {
    match provider {
        Provider::Dropbox => "&token_access_type=offline".into(),
        Provider::GoogleDrive => format!(
            "&scope={}&access_type=offline&prompt=consent",
            percent_encode(GOOGLE_SCOPE)
        ),
        Provider::OneDrive => format!(
            "&scope={}&response_mode=query",
            percent_encode(MICROSOFT_SCOPE)
        ),
    }
}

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

/// `%2F` back to `/`; anything that is not a valid escape stays as it is.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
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
    client: &Client,
    redirect_uri: Option<&str>,
) -> (String, PendingAuth) {
    let mut random = [0u8; 48];
    platform.random_bytes(&mut random);
    // 43 characters of the unreserved set, as RFC 7636 asks.
    let verifier = URL_SAFE_NO_PAD.encode(&random[..32]);
    let state = hex(&random[32..]);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = format!(
        "{}?client_id={}&response_type=code{}\
         &code_challenge_method=S256&code_challenge={challenge}&state={state}",
        authorize_url(client.provider),
        percent_encode(&client.id),
        authorize_extra(client.provider),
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

/// The parameters every token request of `client` carries.
fn client_pairs(client: &Client) -> Vec<(&'static str, &str)> {
    let mut pairs = vec![("client_id", client.id.as_str())];
    if let Some(secret) = &client.secret {
        pairs.push(("client_secret", secret));
    }
    if client.provider == Provider::OneDrive {
        pairs.push(("scope", MICROSOFT_SCOPE));
    }
    pairs
}

async fn token_request<P: Platform>(
    platform: &P,
    client: &Client,
    body: Vec<u8>,
) -> Result<TokenResponse, SyncError> {
    let response = platform
        .http(HttpRequest {
            method: "POST",
            url: token_url(client.provider).into(),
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
    client: &Client,
    pending: &PendingAuth,
    code: &str,
) -> Result<Tokens, SyncError> {
    // A code pasted from the address bar may still be percent-encoded
    // (Google's start with "4/", sent as "4%2F").
    let code = percent_decode(code.trim());
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("code_verifier", pending.verifier.as_str()),
    ];
    pairs.extend(client_pairs(client));
    if let Some(uri) = &pending.redirect_uri {
        pairs.push(("redirect_uri", uri));
    }
    let r = token_request(platform, client, form(&pairs)).await?;
    let Some(refresh_token) = r.refresh_token else {
        return Err(SyncError::Auth(format!(
            "{} sent no refresh token",
            client.provider
        )));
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
    client: &Client,
    tokens: &mut Tokens,
) -> Result<(), SyncError> {
    let mut pairs = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", tokens.refresh_token.as_str()),
    ];
    pairs.extend(client_pairs(client));
    let r = token_request(platform, client, form(&pairs)).await?;
    tokens.access_token = r.access_token;
    tokens.expires_at_ms = expires_at(platform, r.expires_in);
    // Microsoft hands out a new refresh token with every access token.
    if let Some(refresh_token) = r.refresh_token.filter(|t| !t.is_empty()) {
        tokens.refresh_token = refresh_token;
    }
    Ok(())
}

/// Best effort: the link is forgotten locally whatever the service
/// answers. Microsoft has no call for it: its refresh tokens of a public
/// client lapse by themselves when unused.
pub(crate) async fn revoke<P: Platform>(platform: &P, provider: Provider, tokens: &Tokens) {
    match provider {
        Provider::Dropbox => revoke_dropbox(platform, tokens).await,
        Provider::GoogleDrive => {
            let _ = platform
                .http(HttpRequest {
                    method: "POST",
                    url: GOOGLE_REVOKE.into(),
                    headers: vec![(
                        "Content-Type".into(),
                        "application/x-www-form-urlencoded".into(),
                    )],
                    body: form(&[("token", &tokens.refresh_token)]),
                })
                .await;
        }
        Provider::OneDrive => {}
    }
}

async fn revoke_dropbox<P: Platform>(platform: &P, tokens: &Tokens) {
    let _ = platform
        .http(HttpRequest {
            method: "POST",
            url: DROPBOX_REVOKE.into(),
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

    #[test]
    fn decodes_pasted_codes() {
        assert_eq!(percent_decode("4%2F0AbC"), "4/0AbC");
        assert_eq!(percent_decode("abc%zz%"), "abc%zz%");
        assert_eq!(percent_decode("M.C507_x"), "M.C507_x");
    }
}

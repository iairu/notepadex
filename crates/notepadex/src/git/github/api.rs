//! GitHub's and GitLab's REST APIs, and the token they are used with.
//!
//! A token belongs to one host: a repository's remote can name any server
//! ("github.example.com"), and only the server the user signed in to gets
//! the token. Redirects to another host lose it.

use super::model::{Forge, Repo};
use crate::agent::secrets;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Saved in place of a token: ask the site's own command line tool (gh or
/// glab) for its token each time.
const FROM_CLI: &str = "github-cli";

/// Where a token comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// Pasted by the user, kept in the system's credential store.
    Saved,
    /// The GitHub CLI's (`gh auth token`), or the GitLab CLI's.
    Cli,
}

/// Who is signed in to a host.
#[derive(Clone)]
pub struct Login {
    host: String,
    /// The token, and since when it is known.
    token: Arc<Mutex<(String, Instant)>>,
    pub name: String,
    pub source: Source,
}

impl Login {
    /// The token to use now. One the GitLab CLI got through the browser
    /// lasts two hours: it is asked for again well before that. Can take
    /// a moment: not for the interface's thread.
    fn token(&self) -> String {
        let mut t = self.token.lock().unwrap_or_else(|e| e.into_inner());
        let short_lived = self.source == Source::Cli && Forge::of(&self.host) == Forge::GitLab;
        if short_lived && t.1.elapsed() > Duration::from_secs(20 * 60) {
            if let Ok(new) = cli_token(&self.host) {
                *t = (new, Instant::now());
            }
        }
        t.0.clone()
    }
}

fn account(host: &str) -> String {
    match Forge::of(host) {
        Forge::GitHub => format!("github-token-{host}"),
        Forge::GitLab => format!("gitlab-token-{host}"),
    }
}

/// What command line tool `name` prints to `args`; `None` when it is not
/// installed.
fn run_cli(name: &str, args: &[&str]) -> Option<std::process::Output> {
    // programs started from the macOS Dock do not see Homebrew's folder
    for dir in ["", "/opt/homebrew/bin/", "/usr/local/bin/"] {
        let mut c = std::process::Command::new(format!("{dir}{name}"));
        c.args(args).stdin(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        if let Ok(out) = c.output() {
            return Some(out);
        }
    }
    None
}

/// Asks the GitHub or GitLab CLI for the token it is signed in to `host`
/// with.
fn cli_token(host: &str) -> Result<String, String> {
    let said = |out: &std::process::Output| {
        let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !token.is_empty()).then_some(token)
    };
    match Forge::of(host) {
        Forge::GitHub => {
            let out = run_cli("gh", &["auth", "token", "--hostname", host])
                .ok_or("The GitHub CLI (gh) is not installed.")?;
            said(&out).ok_or_else(|| {
                format!("The GitHub CLI is not signed in to {host}. Run: gh auth login")
            })
        }
        Forge::GitLab => {
            // this renews a sign-in through the browser, which lasts two
            // hours; older versions only print what they have. The host is
            // read from the repository's address, which is not looked up
            let any = format!("https://{host}/any/repository");
            let out = run_cli("glab", &["auth", "credential-helper", "-R", &any])
                .ok_or("The GitLab CLI (glab) is not installed.")?;
            if let Some(token) = said(&out).and_then(|t| helper_token(&t, host)) {
                return Ok(token);
            }
            run_cli("glab", &["config", "get", "token", "--host", host])
                .and_then(|out| said(&out))
                .ok_or_else(|| {
                    format!("The GitLab CLI is not signed in to {host}. Run: glab auth login")
                })
        }
    }
}

/// The token in the answer of `glab auth credential-helper`, when it is
/// `host`'s.
fn helper_token(answer: &str, host: &str) -> Option<String> {
    let v: Value = serde_json::from_str(answer).ok()?;
    let of = v["instance_url"].as_str()?.split_once("://")?.1;
    let of = of.split(['/', ':']).next()?;
    let token = v["token"]["token"].as_str().filter(|t| !t.is_empty())?;
    of.eq_ignore_ascii_case(host).then(|| token.to_string())
}

/// Signs in with what is saved for `host`; `Ok(None)` when nothing is.
pub fn saved_login(host: &str) -> Result<Option<Login>, String> {
    match secrets::read(&account(host)).filter(|t| !t.is_empty()) {
        None => Ok(None),
        Some(t) if t == FROM_CLI => check(host, cli_token(host)?, Source::Cli).map(Some),
        Some(t) => check(host, t, Source::Saved).map(Some),
    }
}

/// Signs in with a token the user pasted, or (`None`) the GitHub CLI's,
/// and keeps that for the next time.
pub fn sign_in(host: &str, token: Option<String>) -> Result<Login, String> {
    let (token, source) = match token {
        Some(t) => (t.trim().to_string(), Source::Saved),
        None => (cli_token(host)?, Source::Cli),
    };
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err(format!("This is not a {} token.", Forge::of(host).name()));
    }
    let login = check(host, token.clone(), source)?;
    let kept = match source {
        Source::Saved => token.as_str(),
        Source::Cli => FROM_CLI,
    };
    secrets::write(
        &account(host),
        kept,
        &format!("NotepadEX {} token ({host})", Forge::of(host).name()),
    )?;
    Ok(login)
}

pub fn sign_out(host: &str) -> Result<(), String> {
    secrets::delete(&account(host))
}

/// Learns whose token it is, which also tells whether it works.
fn check(host: &str, token: String, source: Source) -> Result<Login, String> {
    let mut login = Login {
        host: host.to_string(),
        token: Arc::new(Mutex::new((token, Instant::now()))),
        name: String::new(),
        source,
    };
    let user = Client::new(host, Some(&login)).get("user")?;
    login.name = user["login"]
        .as_str()
        .or(user["username"].as_str())
        .unwrap_or_default()
        .to_string();
    if login.name.is_empty() {
        return Err(format!("{host} did not say whose token this is."));
    }
    Ok(login)
}

/// Percent-encodes a value of a query or one part of a path.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub struct Client {
    forge: Forge,
    base: String,
    token: Option<String>,
    agent: ureq::Agent,
}

/// The most a page of a list holds.
pub const PAGE: usize = 100;

impl Client {
    pub fn new(host: &str, login: Option<&Login>) -> Client {
        let forge = Forge::of(host);
        // NOTEPADEX_GITHUB_API, NOTEPADEX_GITLAB_API: a stand-in for the
        // API, for development
        let base = match forge {
            Forge::GitHub => std::env::var("NOTEPADEX_GITHUB_API").unwrap_or_else(|_| {
                if host == "github.com" {
                    "https://api.github.com".to_string()
                } else {
                    format!("https://{host}/api/v3")
                }
            }),
            Forge::GitLab => std::env::var("NOTEPADEX_GITLAB_API")
                .unwrap_or_else(|_| format!("https://{host}/api/v4")),
        };
        Client::at(forge, base, login.map(Login::token))
    }

    pub fn at(forge: Forge, base: String, token: Option<String>) -> Client {
        // a stand-in on this machine is not behind the network's proxy
        let proxied = !base.starts_with("http://127.0.0.1");
        Client {
            forge,
            base,
            token,
            agent: ureq::AgentBuilder::new()
                .try_proxy_from_env(proxied)
                .timeout_connect(std::time::Duration::from_secs(15))
                .timeout(std::time::Duration::from_secs(60))
                // a renamed repository answers with where it is now
                .redirect_auth_headers(ureq::RedirectAuthHeaders::SameHost)
                .build(),
        }
    }

    fn request(&self, method: &str, path: &str) -> ureq::Request {
        self.request_at(method, &format!("{}/{path}", self.base))
    }

    fn request_at(&self, method: &str, url: &str) -> ureq::Request {
        let mut r = self
            .agent
            .request(method, url)
            .set("User-Agent", "NotepadEX");
        r = match self.forge {
            Forge::GitHub => r
                .set("Accept", "application/vnd.github+json")
                .set("X-GitHub-Api-Version", "2022-11-28"),
            Forge::GitLab => r.set("Accept", "application/json"),
        };
        match &self.token {
            Some(t) => r.set("Authorization", &format!("Bearer {t}")),
            None => r,
        }
    }

    pub fn get(&self, path: &str) -> Result<Value, String> {
        self.get_page(path).map(|(v, _)| v)
    }

    /// Also whether more pages follow, when the server says it.
    fn get_page(&self, path: &str) -> Result<(Value, Option<bool>), String> {
        let answer = self.request("GET", path).call();
        let more = answer
            .as_ref()
            .ok()
            .and_then(|r| r.header("x-next-page"))
            .map(|n| !n.trim().is_empty());
        Ok((self.read(answer)?, more))
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        self.send("POST", path, body)
    }

    pub fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value, String> {
        self.read(
            self.request(method, path)
                .set("Content-Type", "application/json")
                .send_string(&body.to_string()),
        )
    }

    pub fn delete(&self, path: &str) -> Result<(), String> {
        self.read(self.request("DELETE", path).call()).map(|_| ())
    }

    /// Asks GitHub's GraphQL API, for what the other one cannot do.
    pub fn graphql(&self, query: &str, variables: &Value) -> Result<Value, String> {
        // an own server's is at /api/graphql, beside /api/v3
        let base = self.base.strip_suffix("/v3").unwrap_or(&self.base);
        let body = serde_json::json!({ "query": query, "variables": variables });
        let mut v = self.read(
            self.request_at("POST", &format!("{base}/graphql"))
                .set("Content-Type", "application/json")
                .send_string(&body.to_string()),
        )?;
        // its failures come with "200 OK"
        match v["errors"][0]["message"].as_str() {
            Some(e) => Err(format!("{}: {e}", self.forge.name())),
            None => Ok(v["data"].take()),
        }
    }

    fn read(&self, answer: Result<ureq::Response, ureq::Error>) -> Result<Value, String> {
        use std::io::Read;
        match answer {
            Ok(r) => {
                // more than `into_string` takes: a page of large diffs
                let mut text = String::new();
                r.into_reader()
                    .take(64 << 20)
                    .read_to_string(&mut text)
                    .map_err(|e| e.to_string())?;
                // "204 No Content"
                if text.trim().is_empty() {
                    return Ok(Value::Null);
                }
                serde_json::from_str(&text).map_err(|_| self.unread())
            }
            Err(ureq::Error::Status(code, r)) => {
                let limited =
                    code == 429 || (code == 403 && r.header("x-ratelimit-remaining") == Some("0"));
                let said = r.into_string().unwrap_or_default();
                Err(failure(
                    self.forge,
                    code,
                    &said,
                    limited,
                    self.token.is_some(),
                ))
            }
            Err(e) => Err(format!("{} could not be reached: {e}", self.forge.name())),
        }
    }

    /// What to say of an answer that is not what was asked for.
    pub fn unread(&self) -> String {
        format!("{}'s answer could not be read.", self.forge.name())
    }

    /// Every entry of a list, up to `pages` pages of it. `key` names the
    /// list inside the answer when it is not the answer itself.
    pub fn all(&self, path: &str, key: Option<&str>, pages: usize) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let sep = if path.contains('?') { '&' } else { '?' };
        for page in 1..=pages {
            let (mut v, more) =
                self.get_page(&format!("{path}{sep}per_page={PAGE}&page={page}"))?;
            let list = match key {
                Some(k) => v[k].take(),
                None => v,
            };
            let Value::Array(list) = list else {
                return Err(self.unread());
            };
            let n = list.len();
            out.extend(list);
            if !more.unwrap_or(n == PAGE) {
                break;
            }
        }
        Ok(out)
    }
}

/// The path of a repository's part of the API.
pub fn path(repo: &Repo, rest: &str) -> String {
    let base = match repo.forge() {
        Forge::GitHub => format!("repos/{}/{}", repo.owner, repo.name),
        Forge::GitLab => format!("projects/{}", encode(&repo.full_name())),
    };
    if rest.is_empty() {
        base
    } else {
        format!("{base}/{rest}")
    }
}

/// What to tell the user about a refused request: the server's own words,
/// and what helps.
fn failure(forge: Forge, code: u16, body: &str, limited: bool, signed_in: bool) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let site = forge.name();
    // GitLab's message can be a list, or lists by the field they are about
    let mut said = match &v["message"] {
        Value::Null => ["error_description", "error"]
            .iter()
            .find_map(|k| v[*k].as_str())
            .unwrap_or_default()
            .to_string(),
        m => words(m),
    };
    for e in v["errors"].as_array().into_iter().flatten() {
        let more = match e {
            Value::String(s) => s.clone(),
            _ => match e["message"].as_str() {
                Some(m) => m.to_string(),
                None => format!(
                    "{} {}",
                    e["field"].as_str().unwrap_or_default(),
                    e["code"].as_str().unwrap_or_default()
                )
                .replace('_', " "),
            },
        };
        if !more.trim().is_empty() {
            said.push_str(&format!("\n{}", more.trim()));
        }
    }
    let help = if limited {
        if signed_in {
            format!("{site}'s limit of requests is used up for now. Try again later.")
        } else {
            format!("{site}'s limit of requests without an account is used up. Sign in to go on.")
        }
    } else {
        match (code, signed_in) {
            (401, false) => "This needs you to sign in.",
            // GitLab says this, too, of a merge the user may not do
            (401, true) if forge == Forge::GitLab => {
                "The token is not valid any more, or your account may not do this."
            }
            (401, true) => "The token is wrong, or no longer valid. Sign in again.",
            (404, true) => {
                "The repository or page does not exist, or the token has no access to it."
            }
            (403, true) => "The token may lack the permission for this.",
            (403 | 404, false) => "A private repository needs you to sign in.",
            _ => "",
        }
        .to_string()
    };
    let mut out = format!(
        "{site}: {}",
        if said.is_empty() {
            format!("HTTP {code}")
        } else {
            said
        }
    );
    if !help.is_empty() {
        out.push_str(&format!("\n{help}"));
    }
    out
}

/// GitLab's message as text: "title: can't be blank".
fn words(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(l) => l.iter().map(words).collect::<Vec<_>>().join("\n"),
        Value::Object(m) => {
            // what is about no field comes first
            let base = m.get("base").map(words);
            let fields = m
                .iter()
                .filter(|(k, _)| *k != "base")
                .map(|(k, v)| format!("{}: {}", k.replace('_', " "), words(v)));
            base.into_iter()
                .chain(fields)
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => String::new(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    /// What a stand-in for GitHub was asked: the request's first line, its
    /// Authorization header and body.
    pub type Asked = Arc<Mutex<Vec<(String, String, String)>>>;

    /// A server on this machine that answers each request with the next of
    /// `answers` (status and body).
    pub fn server(answers: Vec<(u16, String)>) -> (String, Asked) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Asked::default();
        let log = asked.clone();
        std::thread::spawn(move || {
            for (code, answer) in answers {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let mut r = BufReader::new(stream);
                let (mut first, mut auth, mut len) = (String::new(), String::new(), 0);
                r.read_line(&mut first).unwrap();
                loop {
                    let mut l = String::new();
                    r.read_line(&mut l).unwrap();
                    let l = l.trim();
                    if l.is_empty() {
                        break;
                    }
                    let (k, v) = l.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "authorization" => auth = v.trim().into(),
                        "content-length" => len = v.trim().parse().unwrap(),
                        _ => {}
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                log.lock().unwrap().push((
                    first.trim().into(),
                    auth,
                    String::from_utf8(body).unwrap(),
                ));
                let _ = write!(
                    r.get_mut(),
                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        });
        (base, asked)
    }

    #[test]
    fn lists_are_read_to_their_last_page() {
        let full = format!("[{}]", vec!["1"; PAGE].join(","));
        let (base, asked) = server(vec![(200, full), (200, "[2,3]".into())]);
        let all = Client::at(Forge::GitHub, base, Some("t0k".into()))
            .all("x?a=b", None, 10)
            .unwrap();
        assert_eq!(all.len(), PAGE + 2);
        let asked = asked.lock().unwrap();
        assert_eq!(asked[1].0, "GET /x?a=b&per_page=100&page=2 HTTP/1.1");
        assert_eq!(asked[1].1, "Bearer t0k");
    }

    #[test]
    fn failures_say_why() {
        let (base, _) = server(vec![(
            422,
            r#"{"message":"Validation Failed","errors":[{"message":"A pull request already exists"},{"field":"head","code":"invalid"},"Line could not be resolved"]}"#.into(),
        )]);
        let e = Client::at(Forge::GitHub, base, None)
            .post("x", &serde_json::json!({}))
            .unwrap_err();
        assert_eq!(
            e,
            "GitHub: Validation Failed\nA pull request already exists\nhead invalid\nLine could not be resolved"
        );
        assert!(failure(Forge::GitHub, 404, "{}", false, false).ends_with("needs you to sign in."));
        assert!(failure(Forge::GitHub, 403, "", true, true).contains("Try again later"));
        assert!(failure(Forge::GitHub, 502, "<html>", false, true).ends_with("HTTP 502"));
    }

    #[test]
    fn gitlab_answers() {
        let e = failure(
            Forge::GitLab,
            400,
            r#"{"message":{"title":["can't be blank"],"base":["No"]}}"#,
            false,
            true,
        );
        assert_eq!(e, "GitLab: No\ntitle: can't be blank");
        assert!(failure(Forge::GitLab, 401, "{}", false, false).ends_with("sign in."));
        let said = r#"{"type":"success","instance_url":"https://gitlab.com","token":{"type":"pat","token":"t0k"}}"#;
        assert_eq!(helper_token(said, "gitlab.com").as_deref(), Some("t0k"));
        assert_eq!(helper_token(said, "gitlab.example.com"), None);
        assert_eq!(helper_token(r#"{"type":"error"}"#, "gitlab.com"), None);
        // no answer at all, as to a deletion
        let (base, _) = server(vec![(204, String::new())]);
        let c = Client::at(Forge::GitLab, base, None);
        assert_eq!(c.send("PUT", "x", &Value::Null), Ok(Value::Null));
    }

    #[test]
    fn values_are_encoded() {
        assert_eq!(encode("is:pr a/b&c"), "is%3Apr%20a%2Fb%26c");
    }
}

//! Passwords and keys inside ordinary text: what to look for before a text
//! leaves this computer (for an AI model, a gist, a chat, a shared session).
//!
//! Two ways to tell one:
//!
//! * its own form: the keys of the well-known services begin with letters of
//!   their own (`ghp_…`, `sk-ant-…`, `AKIA…`), private keys are in PEM
//!   blocks, addresses have `user:password@` in them;
//! * the name it is given: `password = "…"`, `API_KEY=…`. The value has to
//!   look like a secret then ([`random`], [`password`]), as `token = next()`
//!   and `password: "Your password"` are none.
//!
//! Something that looks like one may be left out (an example's key) or found
//! where there is none: whoever uses this hides it or asks, and refuses
//! nothing for good.

use regex::Regex;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

/// A secret in a text: its bytes, and what it is ("GitHub token").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leak {
    pub range: Range<usize>,
    pub kind: &'static str,
}

/// How the secrets of the services look. The secret is the group, if there
/// is one, else the whole match.
const FORMS: &[(&str, &str)] = &[
    // (an app's token has a JWT in it since 2026)
    (
        "GitHub token",
        r"\bgh[opsur]_[0-9A-Za-z_][0-9A-Za-z_.-]{34,}[0-9A-Za-z_]",
    ),
    ("GitHub token", r"\bgithub_pat_[0-9A-Za-z_]{50,}"),
    (
        "GitLab token",
        r"\bgl(?:pat|ptt|dt|rt|cbt|oas|soat|ft|imt|agent)-[0-9A-Za-z_.-]{20,}",
    ),
    ("Anthropic API key", r"\bsk-ant-[0-9A-Za-z_-]{20,}"),
    ("OpenRouter API key", r"\bsk-or-v1-[0-9a-f]{40,}"),
    (
        "OpenAI API key",
        r"\bsk-(?:proj|svcacct|admin|None)-[0-9A-Za-z_-]{20,}",
    ),
    ("API key", r"\bsk-[0-9A-Za-z]{32,}"),
    ("Google API key", r"\bAIza[0-9A-Za-z_-]{35}"),
    ("Google API key", r"\bAQ\.[0-9A-Za-z_-]{30,}"),
    ("Google client secret", r"\bGOCSPX-[0-9A-Za-z_-]{28}"),
    ("Google token", r"\bya29\.[0-9A-Za-z_-]{20,}"),
    ("AWS key", r"\b(?:AKIA|ASIA|ABIA|ACCA)[2-7A-Z]{16}\b"),
    (
        "Azure key",
        r"\b(?:AccountKey|SharedAccessKey)=([0-9A-Za-z+/]{40,}={0,2})",
    ),
    (
        "Slack token",
        r"\bxox[a-z](?:\.xox[a-z])?-[0-9A-Za-z-]{10,}",
    ),
    ("Slack token", r"\bxapp-[0-9]-[0-9A-Za-z-]{20,}"),
    (
        "Slack webhook",
        r"https://hooks\.slack\.com/(?:services|workflows|triggers)/[0-9A-Za-z/+_-]{20,}",
    ),
    (
        "Discord webhook",
        r"https://(?:[a-z]+\.)?discord(?:app)?\.com/api/(?:v[0-9]+/)?webhooks/[0-9]+/[0-9A-Za-z_-]{40,}",
    ),
    (
        "Google Chat webhook",
        r"https://chat\.googleapis\.com/v1/spaces/[^\s\x22']+[?&]token=[0-9A-Za-z_%-]{20,}",
    ),
    (
        "Stripe key",
        r"\b(?:sk|rk)_(?:live|test|prod)_[0-9A-Za-z]{16,}",
    ),
    ("Stripe key", r"\bwhsec_[0-9A-Za-z+/=]{24,}"),
    ("npm token", r"\bnpm_[0-9A-Za-z]{36}"),
    ("PyPI token", r"\bpypi-AgE[0-9A-Za-z_-]{50,}"),
    ("crates.io token", r"\bcio[0-9A-Za-z]{32}\b"),
    ("Hugging Face token", r"\bhf_[0-9A-Za-z]{30,}"),
    ("Groq API key", r"\bgsk_[0-9A-Za-z]{40,}"),
    ("xAI API key", r"\bxai-[0-9A-Za-z]{60,}"),
    (
        "SendGrid key",
        r"\bSG\.[0-9A-Za-z_-]{16,}\.[0-9A-Za-z_-]{16,}",
    ),
    ("Twilio key", r"\bSK[0-9a-f]{32}\b"),
    ("Telegram token", r"\b[0-9]{8,10}:AA[0-9A-Za-z_-]{33}"),
    ("DigitalOcean token", r"\bdo[opr]_v1_[0-9a-f]{64}"),
    ("Shopify token", r"\bshp(?:at|ca|pa|ss)_[0-9A-Fa-f]{32}"),
    ("Databricks token", r"\bdapi[0-9a-f]{32}"),
    ("Vault token", r"\bhv[sbr]\.[0-9A-Za-z_-]{24,}"),
    ("Linear key", r"\blin_api_[0-9A-Za-z]{32,}"),
    ("Supabase token", r"\bsb(?:p|_secret)_[0-9A-Za-z_-]{20,}"),
    ("Notion token", r"\bntn_[0-9A-Za-z]{40,}"),
    ("Figma token", r"\bfig[dopru]_[0-9A-Za-z_-]{36,}"),
    ("age key", r"\bAGE-SECRET-KEY-1[0-9A-Z]{58}"),
    (
        "access token",
        r"\beyJ[0-9A-Za-z_-]{10,}\.eyJ[0-9A-Za-z_-]{10,}\.[0-9A-Za-z_-]{16,}",
    ),
    (
        HEADER,
        r"(?i:\b(?:bearer|basic)) +([0-9A-Za-z_.~+/-]{20,}={0,2})",
    ),
    (
        "password in an address",
        r"\b[a-z][0-9a-z+.-]{1,20}://[^\s:/?#@\x22'<>]{0,100}:([^\s/@\x22'<>]{3,200})@[0-9A-Za-z\[]",
    ),
    (
        "password",
        r"(?i:<(?:password|passwd|pwd|secret|token|apikey|api_key)>)([^<\s]{6,200})</",
    ),
    // (the name says the rest, see `named`)
    (
        NAMED,
        r#"((?i-u:(?:password|passwd|pwd|passphrase|passcode|secret|token|credential|(?:api|access|private|auth|account|encryption|signing|master|secret)[_.-]?key)[0-9]*))\\?["'`]?\]?(?: ?: ?[&'0-9A-Za-z_:<>\[\]| ]{1,40}?)?[ \t]*(?:[:!=]?={1,3}|=>|:|\([ \t]*|,[ \t]*)[ \t]*(?:[bfru]|\$|@)?(?:\\?"([^"\\\r\n]{6,300})\\?"|'([^'\\\r\n]{6,300})'|`([^`\\\r\n]{6,300})`)"#,
    ),
    // a line of a settings file, without quotes (`starts_line`)
    (
        NAMED,
        r#"((?i-u:(?:password|passwd|pwd|passphrase|passcode|secret|token|credential|(?:api|access|private|auth|account|encryption|signing|master|secret)[_.-]?key)[0-9]*))[ \t]*[:=][ \t]*([^\s"'`,;(){}\[\]<>]{6,300})[ \t]*(?:\#[^\n]*)?(?:\r?\n|\z)"#,
    ),
];

const NAMED: &str = "";
/// What follows `Bearer` is a secret if it looks made by chance.
const HEADER: &str = "login";

// (one by one: each has letters of its own to look for, which is far
// faster than all of them as a set)
static RULES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    FORMS
        .iter()
        .map(|(kind, form)| {
            // word boundaries of ASCII: faster, and the keys are ASCII
            let form = form.replace(r"\b", r"(?-u:\b)");
            (*kind, Regex::new(&form).expect("the form is right"))
        })
        .collect()
});

static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----BEGIN [0-9A-Z ]*PRIVATE KEY(?: BLOCK)?-----").expect("it is right")
});

/// Longer keys than any there are.
const MAX_BLOCK: usize = 32 * 1024;

/// The secrets in `text`, in their order, none within another.
pub fn find(text: &str) -> Vec<Leak> {
    let mut out = Vec::new();
    blocks(text, &mut out);
    for (kind, re) in RULES.iter() {
        for c in re.captures_iter(text) {
            let Some(whole) = c.get(0) else { continue };
            let kind = if *kind == NAMED {
                let (Some(name), Some(value)) = (c.get(1), c.iter().skip(2).flatten().next())
                else {
                    continue;
                };
                // (without quotes: a name of the program's, or a call)
                let quoted = whole.end() > value.end()
                    && text[value.end()..].starts_with(['"', '\'', '`', '\\']);
                if !quoted && !starts_line(&text[..name.start()]) {
                    continue;
                }
                match named(name.as_str(), value.as_str(), quoted) {
                    Some(kind) => kind,
                    None => continue,
                }
            } else {
                *kind
            };
            let m = c.iter().skip(1).flatten().last().unwrap_or(whole);
            if !sample(m.as_str()) && (kind != HEADER || random(m.as_str())) {
                out.push(Leak {
                    range: m.range(),
                    kind,
                });
            }
        }
    }
    // the rules are in order: of two in one place the first one counts
    let mut kept: Vec<Leak> = Vec::with_capacity(out.len());
    for l in out {
        let over = |k: &Leak| k.range.start < l.range.end && l.range.start < k.range.end;
        if !kept.iter().any(over) {
            kept.push(l);
        }
        if kept.len() >= MAX_FOUND {
            break;
        }
    }
    kept.sort_by_key(|l| l.range.start);
    kept
}

/// More than this in one text is data that only looks like secrets.
const MAX_FOUND: usize = 5_000;

/// Whether there is any.
pub fn any(text: &str) -> bool {
    !find(text).is_empty()
}

/// Private keys: every line of a block by itself, so that the text keeps
/// its lines when they are hidden.
fn blocks(text: &str, out: &mut Vec<Leak>) {
    for m in BLOCK.find_iter(text) {
        let mut end = text.len().min(m.end() + MAX_BLOCK);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let rest = &text[m.end()..end];
        // as far as it can be one: up to its end, or to what is no key
        let of_key = |c: char| c.is_ascii_alphanumeric() || "+/=\\\"' \t\r\n:,.-".contains(c);
        let body = &rest[..rest.find("-----END").unwrap_or(rest.len())];
        let body = &body[..body.find(|c| !of_key(c)).unwrap_or(body.len())];
        let base64 = |c: &u8| c.is_ascii_alphanumeric() || b"+/=".contains(c);
        // (its name alone, in a program or a text about keys)
        if body.bytes().filter(|c| base64(c)).count() < 40 {
            continue;
        }
        let mut at = m.end();
        for line in body.split_inclusive('\n') {
            let around = |c: char| c.is_whitespace() || "\"'+".contains(c);
            let inner = line.trim_matches(around);
            if inner.len() >= 4 {
                let start = at + (line.len() - line.trim_start_matches(around).len());
                out.push(Leak {
                    range: start..start + inner.len(),
                    kind: "private key",
                });
            }
            at += line.len();
        }
    }
}

/// Whether the name that `before` leads up to is the first on its line, as
/// in a settings file (`export DB_`, `  - db.`).
fn starts_line(before: &str) -> bool {
    let line = before.rsplit('\n').next().unwrap_or_default();
    let line = line.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "_.-".contains(c));
    let line = line.trim();
    ["", "-", "export", "set", "$env:"].contains(&line)
}

/// What the value that `name` is given is, if it is a secret.
fn named(name: &str, value: &str, quoted: bool) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let says = |w: &[&str]| w.iter().any(|w| lower.contains(w));
    let is_password = says(&["passw", "pwd", "passphrase", "passcode"]);
    let found = if is_password {
        // `password: next2` in a program is a name; `DB_PASSWORD=next2` is not
        let is_name = !quoted
            && value.contains('.')
            && value
                .split('.')
                .all(|p| p.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
        !is_name && password(value)
    } else {
        random(value)
    };
    found.then_some(match () {
        _ if is_password => "password",
        _ if says(&["key"]) => "key",
        _ if says(&["token"]) => "token",
        _ => "secret",
    })
}

/// Whether this could be a password: one word that is not only letters. (A
/// label, a selector or a variable in its place is none.)
fn password(v: &str) -> bool {
    v.len() >= 6
        && !v.contains(char::is_whitespace)
        && !v.starts_with(['#', '/', '.', '$', '%', '{', '[', '(', '&', '@', '-'])
        && !v.contains("://")
        && v.chars().any(char::is_alphanumeric)
        && v.chars()
            .any(|c| c.is_ascii_digit() || "!@#$%^&*+=?~|".contains(c))
}

/// Whether this looks made by chance, as tokens and keys are.
fn random(v: &str) -> bool {
    let of_token = |c: char| c.is_ascii_alphanumeric() || "+/=_.~:-".contains(c);
    if v.len() < 16 || !v.chars().all(of_token) || v.starts_with(['/', '.', '-']) {
        return false;
    }
    if v.contains("://") || v.contains("..") {
        return false;
    }
    // some part of it mixes letters and digits: no name or path
    let mixed = v.split(['-', '_', '.', '/', ':']).any(|p| {
        p.len() >= 8
            && p.bytes().filter(u8::is_ascii_digit).count() >= 2
            && p.bytes().any(|c| c.is_ascii_alphabetic())
    });
    mixed && entropy(v) >= 3.0
}

/// Bits for each character.
fn entropy(v: &str) -> f64 {
    let mut count = [0usize; 256];
    v.bytes().for_each(|b| count[b as usize] += 1);
    let n = v.len() as f64;
    count
        .iter()
        .filter(|c| **c > 0)
        .map(|c| *c as f64 / n)
        .map(|p| -p * p.log2())
        .sum()
}

/// Stands for a secret in an example, or for one that is filled in later.
fn sample(v: &str) -> bool {
    let lower = v.to_lowercase();
    const WORDS: &[&str] = &[
        "example",
        "changeme",
        "change-me",
        "change_me",
        "placeholder",
        "dummy",
        "redacted",
        "hidden_secret",
        "your-",
        "your_",
        "xxxx",
        "****",
        "....",
        "${",
        "{{",
        "<",
        ">",
        "%s",
        "%(",
        "1234567890abcdef",
        "process.env",
        "os.environ",
    ];
    const WHOLE: &[&str] = &[
        "password",
        "passwd",
        "pass",
        "secret",
        "token",
        "user",
        "pwd",
        "postgres",
        "root",
        "admin",
        "guest",
        "test",
        "123456",
        "password1",
        "password123",
    ];
    WORDS.iter().any(|w| lower.contains(w))
        || WHOLE.contains(&lower.as_str())
        || v.starts_with(['$', '{', '%'])
        || v.bytes().all(|b| Some(b) == v.bytes().next())
}

/// `text` with `with(secret)` in the place of every one of `leaks`.
pub fn replace(text: &str, leaks: &[Leak], with: impl Fn(&str) -> String) -> String {
    replace_in(text, leaks, 0..text.len(), with)
}

/// The same for a part of the text. A secret that is only partly in it is
/// replaced too.
pub fn replace_in(
    text: &str,
    leaks: &[Leak],
    part: Range<usize>,
    with: impl Fn(&str) -> String,
) -> String {
    let mut out = String::with_capacity(part.len());
    let mut at = part.start;
    for l in leaks {
        if l.range.end <= part.start || l.range.start >= part.end {
            continue;
        }
        out.push_str(&text[at..l.range.start.max(at)]);
        out.push_str(&with(&text[l.range.clone()]));
        at = l.range.end.min(part.end).max(at);
    }
    out.push_str(&text[at..part.end]);
    out
}

/// `text` with `*` for every byte of its secrets: what else is in it stays
/// where it is.
pub fn mask(text: &str) -> Cow<'_, str> {
    let leaks = find(text);
    if leaks.is_empty() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(replace(text, &leaks, |s| "*".repeat(s.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(&str, &'static str)> {
        let leaks = find(text);
        leaks
            .iter()
            .map(|l| (&text[l.range.clone()], l.kind))
            .collect()
    }

    // (What looks like a secret is put together here and not written out, so
    // that no scanner takes this file for a leak, and says FAKE SECRET.)
    const KIND: &str = "PRIVATE KEY";

    fn github() -> String {
        format!("ghp_FAKESECRET{}", "a1B2c3D4e5F6G".repeat(2))
    }

    #[test]
    fn keys_of_services_are_known_by_their_form() {
        let key = github();
        let text = format!("let x = call(\"{key}\");");
        assert_eq!(found(&text), [(key.as_str(), "GitHub token")]);
        let claude = format!("sk-ant-api03-FAKESECRET{}", "aB3_".repeat(10));
        assert_eq!(found(&claude), [(claude.as_str(), "Anthropic API key")]);
        let aws = format!("AKIA{}", "FAKESECRET2TWPLN");
        assert_eq!(found(&aws), [(aws.as_str(), "AWS key")]);
        assert_eq!(
            found(&format!("postgres://app:{}@db.local/x", "FAKE_SECRET1")),
            [("FAKE_SECRET1", "password in an address")]
        );
    }

    #[test]
    fn values_are_secrets_by_their_name() {
        let key = &["FAKESECRET", "1Lw9XyB4"].concat();
        for (before, value, after) in [
            ("password = \"", "FAKE_SECRET1!", "\""),
            ("DB_PASSWORD=", "FAKE_SECRET1", ""),
            ("  password: ", "FAKE_SECRET2", " # old"),
            ("\"clientSecret\": \"", key, "\""),
            ("const API_KEY: &str = \"", key, "\";"),
            (r#"{\"apiKey\": \""#, key, r#"\"}"#),
        ] {
            let text = &format!("{before}{value}{after}");
            let got = found(text);
            assert_eq!(got.len(), 1, "{text}");
            assert_eq!(got[0].0, value, "{text}");
        }
    }

    #[test]
    fn ordinary_text_has_none() {
        for text in [
            "let token = lexer.next_token();",
            "password: \"Enter your password\"",
            "password = os.environ[\"DB_PASSWORD\"]",
            "API_KEY=${API_KEY}",
            &format!("api_key = \"{}\"", "your-FAKE-SECRET-goes-here-123"),
            "token_type = \"github-token-version-2\"",
            &format!("postgres://user:{}@localhost/db", "password"),
            &format!("if text.contains(\"-----BEGIN {KIND}-----\") {{"),
            &format!("AKIA{}", "DUMMYFAKESECRET2"),
            "commit 4fe83d837a1b2c3d4e5f60718293a4b5c6d7e8f9",
            "password: config.password2",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
    }

    #[test]
    fn a_private_key_keeps_its_lines() {
        let line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC".repeat(2);
        let text = format!("a\n-----BEGIN {KIND}-----\n{line}\n{line}\n-----END {KIND}-----\nb");
        let leaks = find(&text);
        assert_eq!(leaks.len(), 2);
        let hidden = replace(&text, &leaks, |_| "X".into());
        assert_eq!(
            hidden,
            format!("a\n-----BEGIN {KIND}-----\nX\nX\n-----END {KIND}-----\nb")
        );
    }

    #[test]
    fn a_part_shows_nothing_of_a_secret() {
        let key = github();
        let text = format!("ab {key} cd");
        let leaks = find(&text);
        let x = |_: &str| "X".to_string();
        assert_eq!(replace_in(&text, &leaks, 0..10, x), "ab X");
        assert_eq!(replace_in(&text, &leaks, 10..text.len(), x), "X cd");
        assert_eq!(replace_in(&text, &leaks, 10..12, x), "X");
        assert_eq!(replace_in(&text, &leaks, 0..2, x), "ab");
        assert_eq!(mask(&text).len(), text.len());
        assert!(!mask(&text).contains("ghp_"));
    }
}

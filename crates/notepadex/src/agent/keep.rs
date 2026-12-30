//! The keys in the setup of a program the agent starts (an MCP server, an
//! external agent): its environment variables, and those of its arguments that
//! look like a key. `agent.json` has `{"saved": "<name>"}` in their place, and
//! [`crate::passwords`] the value under that name.
//!
//! A value written into the file by hand is taken as it is, and moved the
//! next time the settings are read.

use crate::passwords;
use serde_json::{json, Value};

/// Which values are kept apart, and under which names: `env:GITHUB_TOKEN` or
/// `arg:2`, and the name in [`passwords`].
pub type Saved = Vec<(String, String)>;

const SAVED: &str = "saved";

fn env_field(name: &str) -> String {
    format!("env:{name}")
}

fn arg_field(i: usize) -> String {
    format!("arg:{i}")
}

fn name_of<'a>(saved: &'a Saved, field: &str) -> Option<&'a str> {
    let entry = saved.iter().find(|(f, _)| f == field);
    entry.map(|(_, name)| name.as_str())
}

/// The arguments. One whose key cannot be read is empty, so that the others
/// stay in their places.
pub fn read_args(v: &Value, saved: &mut Saved) -> Vec<String> {
    let mut out = Vec::new();
    for a in v.as_array().into_iter().flatten() {
        if let Some(text) = a.as_str() {
            out.push(text.to_string());
        } else if let Some(name) = a[SAVED].as_str() {
            saved.push((arg_field(out.len()), name.to_string()));
            out.push(passwords::get(name).unwrap_or_default());
        }
    }
    out
}

/// The environment. A variable whose value cannot be read is left out.
pub fn read_env(v: &Value, saved: &mut Saved) -> Vec<(String, String)> {
    let mut out = super::context_servers::env_of(v);
    for (var, value) in v.as_object().into_iter().flatten() {
        if let Some(name) = value[SAVED].as_str() {
            saved.push((env_field(var), name.to_string()));
            out.extend(passwords::get(name).map(|p| (var.clone(), p)));
        }
    }
    out
}

pub fn args_json(args: &[String], saved: &Saved) -> Value {
    args.iter()
        .enumerate()
        .map(|(i, a)| match name_of(saved, &arg_field(i)) {
            Some(name) => json!({ SAVED: name }),
            None => json!(a),
        })
        .collect()
}

pub fn env_json(env: &[(String, String)], saved: &Saved) -> Value {
    let mut out: serde_json::Map<String, Value> =
        env.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    // also those that could not be read: they may be the next time
    for (field, name) in saved {
        if let Some(var) = field.strip_prefix("env:") {
            out.insert(var.to_string(), json!({ SAVED: name }));
        }
    }
    Value::Object(out)
}

/// Keeps the values that are not yet kept apart; true when there were some.
/// One that cannot be kept stays where it is.
pub fn secure(args: &[String], env: &[(String, String)], saved: &mut Saved) -> bool {
    let of_env = env.iter().map(|(k, v)| (env_field(k), v));
    let of_args = (0..args.len())
        .filter(|i| is_secret_arg(args, *i))
        .map(|i| (arg_field(i), &args[i]));
    let new: Vec<(String, &String)> = of_env
        .chain(of_args)
        .filter(|(field, v)| !v.is_empty() && name_of(saved, field).is_none())
        .collect();
    let before = saved.len();
    for (field, value) in new {
        if let Some(name) = passwords::new_name().filter(|n| passwords::put(n, value)) {
            saved.push((field, name));
        }
    }
    saved.len() > before
}

/// The program was removed, and its keys with it.
pub fn forget(saved: &Saved) {
    for (_, name) in saved {
        passwords::remove(name);
    }
}

/// The values that could not be read, for a message.
pub fn missing(args: &[String], env: &[(String, String)], saved: &Saved) -> Vec<String> {
    let gone = |field: &str| match field.split_once(':') {
        Some(("env", var)) => env.iter().all(|(k, _)| k != var).then(|| var.to_string()),
        Some((_, i)) => {
            let i: usize = i.parse().ok()?;
            let empty = args.get(i).is_none_or(|a| a.is_empty());
            empty.then(|| crate::said!("argument {}", i + 1))
        }
        None => None,
    };
    saved.iter().filter_map(|(field, _)| gone(field)).collect()
}

/// The arguments as they are shown.
pub fn shown_args(args: &[String], saved: &Saved) -> Vec<String> {
    args.iter()
        .enumerate()
        .map(|(i, a)| match name_of(saved, &arg_field(i)) {
            Some(_) => "••••".to_string(),
            None => a.clone(),
        })
        .collect()
}

/// `--api-key`, `GITHUB_TOKEN`, `Authorization`.
fn secret_word(name: &str) -> bool {
    let n = name.to_ascii_lowercase().replace(['-', '_'], "");
    n == "key"
        || n == "pat"
        || [
            "token",
            "secret",
            "password",
            "passwd",
            "apikey",
            "accesskey",
            "privatekey",
            "authorization",
            "credential",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// Whether argument `i` holds a key, as far as can be told: it follows an
/// option for one, names one (`TOKEN=...`, `Authorization: ...`), is an address
/// with a password, or begins as the keys of well-known services do.
fn is_secret_arg(args: &[String], i: usize) -> bool {
    const BEGINNINGS: [&str; 12] = [
        "sk-",
        "sk_live_",
        "ghp_",
        "gho_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "AIza",
        "hf_",
        "ntn_",
    ];
    let a = args[i].as_str();
    // a variable the program puts in by itself
    if a.contains("${") {
        return false;
    }
    if BEGINNINGS.iter().any(|b| a.starts_with(b)) && a.len() >= 20 {
        return true;
    }
    if let Some((_, rest)) = a.split_once("://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let user = host.rsplit_once('@').map(|(user, _)| user);
        let query = rest.split_once('?').map_or("", |(_, q)| q);
        let mut named = query.split('&').filter_map(|p| p.split_once('='));
        if user.is_some_and(|u| u.contains(':')) || named.any(|(k, _)| secret_word(k)) {
            return true;
        }
    }
    if let Some(at) = a.find(['=', ':']) {
        let (name, value) = (a[..at].trim_start_matches('-'), &a[at + 1..]);
        let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if !value.trim().is_empty() && name.chars().all(word) && secret_word(name) {
            return true;
        }
    }
    let option = i.checked_sub(1).map(|p| args[p].as_str());
    !a.starts_with('-')
        && option.is_some_and(|o| {
            o.starts_with('-') && !o.contains('=') && secret_word(o.trim_start_matches('-'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(line: &[&str]) -> Vec<usize> {
        let args: Vec<String> = line.iter().map(|a| a.to_string()).collect();
        (0..args.len())
            .filter(|i| is_secret_arg(&args, *i))
            .collect()
    }

    #[test]
    fn keys_among_the_arguments() {
        assert_eq!(secrets(&["-y", "some-server", "--api-key", "abc"]), [3]);
        assert_eq!(secrets(&["--token=abc", "--port=80"]), [0]);
        assert_eq!(secrets(&["run", "-e", "GITHUB_TOKEN=abc"]), [2]);
        assert_eq!(secrets(&["--header", "Authorization: Bearer abc"]), [1]);
        assert_eq!(secrets(&["postgres://me:pw@host/db"]), [0]);
        assert_eq!(secrets(&["https://host/mcp?api_key=abc"]), [0]);
        assert_eq!(secrets(&[&format!("ghp_{}", "FAKESECRET012345")]), [0]);
        let none: [usize; 0] = [];
        assert_eq!(
            secrets(&["-e", "GITHUB_TOKEN", "--header", "Authorization:${AUTH}"]),
            none
        );
        assert_eq!(
            secrets(&["-y", "@scope/server@1.0", "https://host/mcp", "C:\\a"]),
            none
        );
    }

    #[test]
    fn the_file_has_names_in_place_of_keys() {
        let saved: Saved = vec![
            ("env:TOKEN".into(), "a1".into()),
            ("env:GONE".into(), "a2".into()),
            ("arg:1".into(), "a3".into()),
        ];
        let args = ["--key".to_string(), "k3y".into()];
        let env = [
            ("TOKEN".to_string(), "t0k3n".to_string()),
            ("PLAIN".into(), "x".into()),
        ];
        assert_eq!(
            env_json(&env, &saved),
            json!({ "TOKEN": { "saved": "a1" }, "GONE": { "saved": "a2" }, "PLAIN": "x" })
        );
        assert_eq!(
            args_json(&args, &saved),
            json!(["--key", { "saved": "a3" }])
        );
        assert_eq!(missing(&args, &env, &saved), ["GONE"]);
        assert_eq!(shown_args(&args, &saved), ["--key", "••••"]);
    }
}

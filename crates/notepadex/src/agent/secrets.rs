//! API keys of the hosted model providers, kept in the system's own
//! credential store: the Windows Credential Manager, the macOS Keychain,
//! or the Secret Service (GNOME Keyring, KWallet) through `secret-tool`
//! on Linux. Where there is none, a file only the user can read in the
//! settings folder. The web app encrypts them (`secrets_web.rs`). The provider's environment variable
//! (`ANTHROPIC_API_KEY`…) is used when no key is saved.
//!
//! Keys are read once and kept in memory for the session.

use super::providers::Provider;
use super::unsafe_options;
use std::collections::HashMap;
use std::sync::Mutex;

/// The service name the keys are saved under.
const SERVICE: &str = "NotepadEX";

static CACHE: Mutex<Option<HashMap<Provider, Option<String>>>> = Mutex::new(None);

/// Where a key comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    None,
    /// Saved in the system's credential store.
    Store,
    /// Saved in a file, where there is no credential store.
    File,
    /// The provider's environment variable.
    Env,
}

fn account(p: Provider) -> String {
    format!("{}-api-key", p.id())
}

/// The key to use, and where it comes from.
pub fn key(p: Provider) -> (Option<String>, Source) {
    if let Some(k) = saved(p) {
        let source = if file_only() || plain() {
            Source::File
        } else {
            Source::Store
        };
        return (Some(k), source);
    }
    match p
        .key_env()
        .and_then(|v| std::env::var(v).ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
    {
        Some(k) => (Some(k), Source::Env),
        None => (None, Source::None),
    }
}

/// The saved key (not the environment's).
fn saved(p: Provider) -> Option<String> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    map.entry(p)
        .or_insert_with(|| {
            let kept = || imp::read(&account(p));
            let key = match plain() {
                true => file::read(&account(p)).or_else(kept),
                false => kept(),
            };
            key.filter(|k| !k.is_empty())
        })
        .clone()
}

/// Saves a key; an empty one removes the saved key.
pub fn set(p: Provider, key: &str) -> Result<(), String> {
    let key = key.trim();
    let result = if key.is_empty() {
        file::delete(&account(p)).and(imp::delete(&account(p)))
    } else if plain() {
        file::write(&account(p), key)
    } else {
        imp::write(
            &account(p),
            key,
            &format!("NotepadEX {} API key", p.title()),
        )
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    match &result {
        Ok(()) => {
            map.insert(p, (!key.is_empty()).then(|| key.to_string()));
        }
        Err(_) => {
            map.remove(&p);
        }
    }
    result
}

// ----- keys as plain text --------------------------------------------------------

/// The user allowed keys in the file, though there is a credential store.
fn plain() -> bool {
    !file_only() && unsafe_options::allowed(unsafe_options::Risk::PlainKeys)
}

type Write<'a> = &'a mut dyn FnMut(&str, &str) -> Result<(), String>;

/// Moves the keys of `accounts`: all are written, and only then taken
/// away from where they were, so that a failure loses none.
fn shift(
    accounts: &[String],
    read: &dyn Fn(&str) -> Option<String>,
    write: Write,
    delete: &mut dyn FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let keys = accounts.iter().filter_map(|a| Some((a, read(a)?)));
    let keys: Vec<_> = keys.filter(|k| !k.1.is_empty()).collect();
    for (a, key) in &keys {
        write(a, key)?;
    }
    keys.iter().try_for_each(|(a, _)| delete(a))
}

/// The names the keys of the providers are saved under.
pub fn accounts() -> Vec<String> {
    Provider::ALL.into_iter().map(account).collect()
}

/// Moves the keys from the credential store to the file.
pub(super) fn to_plain() -> Result<(), String> {
    let r = shift(
        &accounts(),
        &|a| imp::read(a),
        &mut |a, k| file::write(a, k),
        &mut |a| imp::delete(a),
    );
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    r
}

/// And back.
pub(super) fn from_plain() -> Result<(), String> {
    let r = shift(
        &accounts(),
        &|a| file::read(a),
        &mut |a, k| imp::write(a, k, "NotepadEX API key"),
        &mut |a| file::delete(a),
    );
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    r
}

/// The master password was set or entered: keys in the file are encrypted
/// with it, and may be readable now.
#[cfg(not(target_arch = "wasm32"))]
pub fn master_opened() {
    file::seal_all();
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

// ----- other secrets (the passwords of crate::database) -------------------------

/// How a password is written in the store: as Base64, because the command
/// line tools of macOS and Linux trim it and show some characters as hex.
const ENCODED: &str = "b64:";

/// Saves a password under `account`, only in the system's credential store:
/// without one this fails, and never falls back to the file.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_password(account: &str, password: &str, label: &str) -> Result<(), String> {
    use base64::Engine;
    if file_only() {
        return Err("This system has no credential store to keep the password in.".into());
    }
    let text = base64::engine::general_purpose::STANDARD.encode(password);
    imp::write_hidden(account, &format!("{ENCODED}{text}"), label)?;
    if read_password(account).as_deref() == Some(password) {
        Ok(())
    } else {
        Err("The system's credential store did not keep the password.".into())
    }
}

/// The password saved under `account`. The store may ask the user first,
/// so not on the window's thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_password(account: &str) -> Option<String> {
    use base64::Engine;
    if file_only() {
        return None;
    }
    let text = imp::read(account)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text.trim().strip_prefix(ENCODED)?)
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// What [`read`] gave on another computer, kept in this one's credential
/// store. False when it could not be.
#[cfg(not(target_arch = "wasm32"))]
pub fn take_over(account: &str, secret: &str) -> bool {
    use base64::Engine;
    let password = secret.trim().strip_prefix(ENCODED).and_then(|t| {
        let bytes = base64::engine::general_purpose::STANDARD.decode(t).ok()?;
        String::from_utf8(bytes).ok()
    });
    match password {
        Some(p) => store_password(account, &p, "NotepadEX").is_ok(),
        None => write(account, secret, "NotepadEX").is_ok(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn delete_password(account: &str) {
    if !file_only() {
        let _ = imp::delete(account);
    }
}

/// Another secret kept in the same place (the GitHub panel's token), by
/// its account name. Not cached: these may start a program each time.
pub fn read(account: &str) -> Option<String> {
    imp::read(account)
}

pub fn write(account: &str, secret: &str, label: &str) -> Result<(), String> {
    imp::write(account, secret, label)
}

pub fn delete(account: &str) -> Result<(), String> {
    imp::delete(account)
}

/// No credential store: keys go to a file.
pub fn file_only() -> bool {
    imp::file_only()
}

/// A key shortened for showing: "sk-ant-…a1b2".
pub fn masked(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 12 {
        return "•".repeat(chars.len().min(8));
    }
    let head: String = chars[..7].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(target_arch = "wasm32")]
#[path = "secrets_web.rs"]
mod file;
#[cfg(target_arch = "wasm32")]
pub use file::{start, sync};

/// Whether a saved key is there at the next start.
pub fn kept() -> bool {
    #[cfg(target_arch = "wasm32")]
    return file::kept();
    #[cfg(not(target_arch = "wasm32"))]
    true
}

/// The fallback file: `apiKeys.json` in the settings folder, readable by
/// the user alone.
#[cfg(not(target_arch = "wasm32"))]
mod file {
    use serde_json::{Map, Value};

    const NAME: &str = "apiKeys.json";
    /// Begins a key that is encrypted with the master password
    /// ([`crate::vault`]).
    const SEALED: &str = "sealed:";

    /// How a key is written: encrypted when there is a master password,
    /// unless the user allowed plain keys, or the file is in a cloud folder,
    /// where other computers read it too.
    fn written(key: &str) -> Result<String, String> {
        use base64::Engine;
        let shared = crate::app::config_dir() != crate::app::local_config_dir();
        if shared || !super::file_only() {
            return Ok(key.to_owned());
        }
        let sealed = crate::vault::seal_or_refuse(key.as_bytes())
            .map_err(|e| format!("The key could not be saved: {e}."))?;
        Ok(match sealed {
            Some(s) => {
                let text = base64::engine::general_purpose::STANDARD.encode(s);
                format!("{SEALED}{text}")
            }
            None => key.to_owned(),
        })
    }

    fn opened(text: &str) -> Option<String> {
        use base64::Engine;
        let Some(sealed) = text.strip_prefix(SEALED) else {
            return Some(text.to_owned());
        };
        let sealed = base64::engine::general_purpose::STANDARD.decode(sealed);
        match crate::vault::open(sealed.ok()?) {
            crate::vault::Opened::Content(key) => String::from_utf8(key).ok(),
            _ => None,
        }
    }

    /// Encrypts the keys that are readable, now that there is a master
    /// password.
    pub fn seal_all() {
        let mut map = load();
        let mut changed = false;
        for value in map.values_mut() {
            let Some(key) = value.as_str().filter(|k| !k.starts_with(SEALED)) else {
                continue;
            };
            if let Ok(text) = written(key) {
                changed |= text != key;
                *value = Value::String(text);
            }
        }
        if changed {
            let _ = store(&map);
        }
    }

    fn load() -> Map<String, Value> {
        crate::app::read_raw(NAME)
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    fn store(map: &Map<String, Value>) -> Result<(), String> {
        let p = crate::app::config_dir().join(NAME);
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = serde_json::to_string_pretty(map).unwrap_or_default();
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&p)
                .map_err(|e| e.to_string())?;
            f.write_all(text.as_bytes()).map_err(|e| e.to_string())
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&p, text).map_err(|e| e.to_string())
        }
    }

    pub fn read(account: &str) -> Option<String> {
        load().get(account).and_then(Value::as_str).and_then(opened)
    }

    pub fn write(account: &str, key: &str) -> Result<(), String> {
        let key = written(key)?;
        let mut map = load();
        map.insert(account.to_string(), Value::String(key));
        store(&map)
    }

    pub fn delete(account: &str) -> Result<(), String> {
        let mut map = load();
        if map.remove(account).is_some() {
            store(&map)?;
        }
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    pub use super::file::{delete, read};

    pub fn file_only() -> bool {
        true
    }

    pub fn write(account: &str, key: &str, _label: &str) -> Result<(), String> {
        super::file::write(account, key)
    }
}

#[cfg(windows)]
mod imp {
    use super::SERVICE;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn target(account: &str) -> Vec<u16> {
        wide(&format!("{SERVICE}/{account}"))
    }

    pub fn file_only() -> bool {
        false
    }

    pub fn read(account: &str) -> Option<String> {
        let target = target(account);
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: the target is NUL-terminated; a credential read is freed
        // with CredFree after its blob is copied
        unsafe {
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 || cred.is_null() {
                return None;
            }
            let c = &*cred;
            let blob = if c.CredentialBlob.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(cred as *const _);
            String::from_utf8(blob).ok()
        }
    }

    pub fn write(account: &str, key: &str, label: &str) -> Result<(), String> {
        let mut target = target(account);
        let mut comment = wide(label);
        let mut user = wide(account);
        let mut blob = key.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            Comment: comment.as_mut_ptr(),
            LastWritten: FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        // SAFETY: every pointer points into a buffer that outlives the call
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            Err(format!(
                "The key could not be saved in the Windows Credential Manager ({}).",
                std::io::Error::last_os_error()
            ))
        } else {
            Ok(())
        }
    }

    pub use write as write_hidden;

    pub fn delete(account: &str) -> Result<(), String> {
        let target = target(account);
        // SAFETY: the target is NUL-terminated; a missing credential is fine
        unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::SERVICE;
    use std::process::Command;

    pub fn file_only() -> bool {
        false
    }

    pub fn read(account: &str) -> Option<String> {
        let out = Command::new("security")
            .args(["find-generic-password", "-s", SERVICE, "-a", account, "-w"])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    pub fn write(account: &str, key: &str, label: &str) -> Result<(), String> {
        let ok = Command::new("security")
            .args([
                "add-generic-password",
                "-U",
                "-s",
                SERVICE,
                "-a",
                account,
                "-l",
                label,
                "-w",
                key,
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            Ok(())
        } else {
            Err("The key could not be saved in the Keychain.".into())
        }
    }

    /// Like [`write`], but the secret is not among the arguments of the
    /// command, where other programs could see it: `security -i` reads its
    /// commands from its input. Nothing in them needs escaping: the secret is
    /// Base64, and quotes are taken out of the names.
    pub fn write_hidden(account: &str, key: &str, label: &str) -> Result<(), String> {
        use std::io::Write;
        use std::process::Stdio;
        let clean = |s: &str| s.replace(['"', '\\', '\n', '\r'], " ");
        let mut child = Command::new("security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(
                stdin,
                "add-generic-password -U -s \"{SERVICE}\" -a \"{}\" -l \"{}\" -w \"{}\"",
                clean(account),
                clean(label),
                clean(key)
            );
        }
        match child.wait() {
            Ok(s) if s.success() => Ok(()),
            _ => Err("The password could not be saved in the Keychain.".into()),
        }
    }

    pub fn delete(account: &str) -> Result<(), String> {
        let _ = Command::new("security")
            .args(["delete-generic-password", "-s", SERVICE, "-a", account])
            .output();
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use super::{file, SERVICE};
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;

    /// `secret-tool` (libsecret) is there and a Secret Service answers.
    fn has_store() -> bool {
        static HAS: OnceLock<bool> = OnceLock::new();
        *HAS.get_or_init(|| {
            Command::new("secret-tool")
                .args(["search", "service", SERVICE])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success() || s.code() == Some(1))
        })
    }

    pub fn file_only() -> bool {
        !has_store()
    }

    pub fn read(account: &str) -> Option<String> {
        if !has_store() {
            return file::read(account);
        }
        let out = Command::new("secret-tool")
            .args(["lookup", "service", SERVICE, "account", account])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    pub fn write(account: &str, key: &str, label: &str) -> Result<(), String> {
        if !has_store() {
            return file::write(account, key);
        }
        let mut child = Command::new("secret-tool")
            .args([
                "store",
                &format!("--label={label}"),
                "service",
                SERVICE,
                "account",
                account,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(key.as_bytes());
        }
        match child.wait() {
            Ok(s) if s.success() => Ok(()),
            _ => Err("The key could not be saved in the Secret Service.".into()),
        }
    }

    // secret-tool reads the secret from its input
    pub use write as write_hidden;

    pub fn delete(account: &str) -> Result<(), String> {
        if !has_store() {
            return file::delete(account);
        }
        let _ = Command::new("secret-tool")
            .args(["clear", "service", SERVICE, "account", account])
            .output();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_keys_are_never_lost() {
        use std::cell::RefCell;
        let from = RefCell::new(HashMap::from([("a", "1"), ("b", "2")]));
        let names = ["a", "b", "c"].map(String::from);
        let read = |a: &str| from.borrow().get(a).map(|k| k.to_string());
        let mut delete = |a: &str| {
            from.borrow_mut().remove(a);
            Ok(())
        };
        let mut full = |a: &str, _: &str| match a {
            "a" => Ok(()),
            _ => Err("full".to_string()),
        };
        assert!(shift(&names, &read, &mut full, &mut delete).is_err());
        assert_eq!(from.borrow().len(), 2);
        let mut to = HashMap::new();
        let mut write = |a: &str, k: &str| {
            to.insert(a.to_string(), k.to_string());
            Ok(())
        };
        shift(&names, &read, &mut write, &mut delete).unwrap();
        assert!(from.borrow().is_empty());
        assert_eq!((to["a"].as_str(), to["b"].as_str()), ("1", "2"));
    }

    #[test]
    fn keys_are_masked() {
        assert_eq!(masked("sk-ant-api03-abcdefghijkl1234"), "sk-ant-…1234");
        assert_eq!(masked("short"), "•••••");
    }
}

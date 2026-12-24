//! The Windows account the fenced programs run as: made and removed by an
//! administrator, for which NotepadEX's program is started once more with
//! administrator rights ([`run`]).
//!
//! Its password is random and nobody sees it. It is kept in the fence's own
//! folder, encrypted by Windows for the user who set the account up.

use super::{wide, Sid, SLOTS};
use serde_json::{json, Value};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::NetworkManagement::NetManagement::*;
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;

/// The arguments that make NotepadEX's program set the account up or remove
/// it.
const SET_UP: &str = "--nex-fence-set-up";
const REMOVE: &str = "--nex-fence-remove";

/// Accounts named here are not offered at the sign-in screen.
const HIDDEN: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\SpecialAccounts\UserList";

pub struct Account {
    pub name: String,
    pub password: String,
}

/// Its name: one account for each user of the computer (up to 20 letters).
fn name() -> Result<String, String> {
    let me = super::own_sid()?;
    Ok(format!("NotepadEX-{:08x}", super::hash(&me.text())[0]))
}

/// The groups that folders are opened to: number 0 for what every program
/// may open, and the slots. The account is their only member.
fn group_of(name: &str, n: usize) -> String {
    format!("{name}-{n:02}")
}

fn file(data: &Path) -> PathBuf {
    data.join("account.json")
}

/// When the account was set up here, to notice a change.
pub fn changed(data: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(file(data))
        .and_then(|m| m.modified())
        .ok()
}

/// The account, when it was set up and is still there.
pub fn load(data: &Path) -> Option<Account> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file(data)).ok()?).ok()?;
    let name = v["name"].as_str()?.to_string();
    let password = String::from_utf8(unprotect(&from_hex(v["password"].as_str()?)?)?).ok()?;
    sid_of(&name)?;
    group(&name, 0)?;
    group(&name, SLOTS)?;
    Some(Account { name, password })
}

pub fn group(name: &str, n: usize) -> Option<Sid> {
    sid_of(&group_of(name, n))
}

fn sid_of(name: &str) -> Option<Sid> {
    // (with the computer's name: no domain is asked)
    let computer = std::env::var("COMPUTERNAME").ok()?;
    let name = wide(OsStr::new(&format!(r"{computer}\{name}")));
    let mut sid = [0u32; 17];
    let mut size = size_of_val(&sid) as u32;
    let mut domain = [0u16; 256];
    let mut domain_size = domain.len() as u32;
    let mut kind = 0;
    // SAFETY: the buffers are as large as the call is told.
    unsafe {
        let ok = LookupAccountNameW(
            null(),
            name.as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut size,
            domain.as_mut_ptr(),
            &mut domain_size,
            &mut kind,
        );
        (ok != 0).then(|| Sid::copy(sid.as_mut_ptr().cast()))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// `bytes`, encrypted by Windows: for this user, or for everybody on this
/// computer, which the administrator needs who may be another user.
fn protect(bytes: &[u8], computer: bool) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let flags = if computer {
        CRYPTPROTECT_UI_FORBIDDEN | CRYPTPROTECT_LOCAL_MACHINE
    } else {
        CRYPTPROTECT_UI_FORBIDDEN
    };
    let mut to = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: the input lives through the call, which only reads it.
    let ok = unsafe { CryptProtectData(&from, null(), null(), null(), null(), flags, &mut to) };
    taken(ok, to)
}

fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut to = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: as in `protect`.
    let ok =
        unsafe { CryptUnprotectData(&from, null_mut(), null(), null(), null(), flags, &mut to) };
    taken(ok, to)
}

/// What Windows made, copied and freed.
fn taken(ok: i32, blob: CRYPT_INTEGER_BLOB) -> Option<Vec<u8>> {
    if ok == 0 || blob.pbData.is_null() {
        return None;
    }
    // SAFETY: a call that succeeded gives `cbData` bytes that are ours to free.
    unsafe {
        let v = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
        LocalFree(blob.pbData.cast());
        Some(v)
    }
}

fn new_password() -> Result<String, String> {
    let mut b = [0u8; 24];
    // SAFETY: the buffer is as long as said.
    let e = unsafe {
        BCryptGenRandom(
            null_mut(),
            b.as_mut_ptr(),
            b.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if e != 0 {
        return Err("Windows gave no random password.".into());
    }
    // (letters of both kinds, digits and a sign, for a computer's rules)
    Ok(format!("Aa1-{}", hex(&b)))
}

/// Makes the account, or gives it a new password. Windows asks for an
/// administrator, so this waits for the user.
pub fn set_up(data: &Path) -> Result<(), String> {
    let name = name()?;
    let password = new_password()?;
    let no = || "Windows could not encrypt the password.".to_string();
    let mine = protect(password.as_bytes(), false).ok_or_else(no)?;
    let shared = protect(password.as_bytes(), true).ok_or_else(no)?;
    elevated(&format!("{SET_UP} {name} {}", hex(&shared)))?;
    let text = json!({ "name": name, "password": hex(&mine) }).to_string();
    std::fs::create_dir_all(data)
        .and_then(|_| std::fs::write(file(data), text))
        .map_err(|e| format!("{}: {e}", file(data).display()))
}

/// Removes the account, its profile and its entries in the permissions of
/// folders.
pub fn remove(data: &Path) -> Result<(), String> {
    let name = name()?;
    let groups: Vec<Sid> = (0..=SLOTS).filter_map(|n| group(&name, n)).collect();
    elevated(&format!("{REMOVE} {name}"))?;
    let _ = std::fs::remove_file(file(data));
    super::close_all(data, &groups);
    Ok(())
}

/// Runs NotepadEX's program as an administrator, and waits for it.
fn elevated(args: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, args) = (wide(exe.as_os_str()), wide(OsStr::new(args)));
    let verb = wide(OsStr::new("runas"));
    // SAFETY: the structure is zeroed as documented and filled in, and what
    // it points to lives through the call; the process is closed at the end.
    let code = unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = args.as_ptr();
        if ShellExecuteExW(&mut info) == 0 {
            let e = io::Error::last_os_error();
            return Err(if e.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                "Nothing was changed: it needs an administrator's approval.".into()
            } else {
                e.to_string()
            });
        }
        let process = super::Handle(info.hProcess);
        WaitForSingleObject(process.0, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(process.0, &mut code);
        code
    };
    match code {
        0 => Ok(()),
        e if e == NERR_PasswordTooShort => {
            Err("This computer's rules for passwords do not allow the account.".into())
        }
        e => Err(format!(
            "Windows could not change the account: {}",
            io::Error::from_raw_os_error(e as i32)
        )),
    }
}

/// The administrator's part, when this process was started for it: the exit
/// code, a Windows error or 0.
pub fn run(args: &[OsString]) -> Option<u32> {
    let arg = |i: usize| args.get(i).and_then(|a| a.to_str());
    let result = match arg(0)? {
        SET_UP => arg(1)
            .zip(arg(2))
            .and_then(|(name, p)| {
                let p = unprotect(&from_hex(p)?)?;
                Some(make(name, &String::from_utf8(p).ok()?))
            })
            .unwrap_or(Err(ERROR_INVALID_PARAMETER)),
        REMOVE => arg(1).map_or(Err(ERROR_INVALID_PARAMETER), unmake),
        _ => return None,
    };
    Some(result.err().unwrap_or(0))
}

/// Only accounts of NotepadEX's own are touched.
fn is_ours(name: &str) -> bool {
    (name.strip_prefix("NotepadEX-"))
        .is_some_and(|n| n.len() == 8 && n.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn done(e: u32, fine: &[u32]) -> Result<(), u32> {
    if e == 0 || fine.contains(&e) {
        Ok(())
    } else {
        Err(e)
    }
}

fn make(name: &str, password: &str) -> Result<(), u32> {
    if !is_ours(name) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let user = wide(OsStr::new(name));
    let password = wide(OsStr::new(password));
    let what = wide(OsStr::new(
        "Runs the agents and servers that NotepadEX limits to the project",
    ));
    let mutable = |s: &[u16]| s.as_ptr().cast_mut();
    // SAFETY: the structures and the texts they point to live through the
    // calls, which only read them.
    unsafe {
        let mut u: USER_INFO_1 = std::mem::zeroed();
        u.usri1_name = mutable(&user);
        u.usri1_password = mutable(&password);
        u.usri1_priv = USER_PRIV_USER;
        u.usri1_comment = mutable(&what);
        u.usri1_flags =
            UF_SCRIPT | UF_NORMAL_ACCOUNT | UF_DONT_EXPIRE_PASSWD | UF_PASSWD_CANT_CHANGE;
        let e = NetUserAdd(null(), 1, (&raw const u).cast(), null_mut());
        if e == NERR_UserExists {
            let p = USER_INFO_1003 {
                usri1003_password: mutable(&password),
            };
            let e = NetUserSetInfo(
                null(),
                user.as_ptr(),
                1003,
                (&raw const p).cast(),
                null_mut(),
            );
            done(e, &[])?;
        } else {
            done(e, &[])?;
        }
        let sid = sid_of(name).ok_or(ERROR_NONE_MAPPED)?;
        // Users: who may sign in and read installed programs. Its name
        // depends on the language of Windows.
        let e = NetLocalGroupAddMember(null(), users_name()?.as_ptr(), sid.ptr());
        done(e, &[ERROR_MEMBER_IN_ALIAS])?;
        let what = wide(OsStr::new(
            "Folders that NotepadEX opened to its limited programs",
        ));
        for n in 0..=SLOTS {
            let group = wide(OsStr::new(&group_of(name, n)));
            let g = LOCALGROUP_INFO_1 {
                lgrpi1_name: mutable(&group),
                lgrpi1_comment: mutable(&what),
            };
            done(
                NetLocalGroupAdd(null(), 1, (&raw const g).cast(), null_mut()),
                &[ERROR_ALIAS_EXISTS, NERR_GroupExists],
            )?;
            let e = NetLocalGroupAddMember(null(), group.as_ptr(), sid.ptr());
            done(e, &[ERROR_MEMBER_IN_ALIAS])?;
        }
        let hidden = 0u32;
        let _ = RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            wide(OsStr::new(HIDDEN)).as_ptr(),
            user.as_ptr(),
            REG_DWORD,
            (&raw const hidden).cast(),
            4,
        );
    }
    Ok(())
}

fn users_name() -> Result<Vec<u16>, u32> {
    let users = Sid::users();
    let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
    let (mut n, mut d) = (256, 256);
    let mut kind = 0;
    // SAFETY: the buffers are as large as the call is told.
    unsafe {
        let ok = LookupAccountSidW(
            null(),
            users.ptr(),
            name.as_mut_ptr(),
            &mut n,
            domain.as_mut_ptr(),
            &mut d,
            &mut kind,
        );
        if ok == 0 {
            return Err(GetLastError());
        }
    }
    Ok(name[..=n as usize].to_vec())
}

fn unmake(name: &str) -> Result<(), u32> {
    if !is_ours(name) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let user = wide(OsStr::new(name));
    // SAFETY: the texts live through the calls; the one Windows makes is
    // freed after its last use.
    unsafe {
        if let Some(sid) = sid_of(name) {
            let mut text = null_mut();
            if ConvertSidToStringSidW(sid.ptr(), &mut text) != 0 {
                // (its own folder in C:\Users; fails while a program runs)
                DeleteProfileW(text, null(), null());
                LocalFree(text.cast());
            }
        }
        done(NetUserDel(null(), user.as_ptr()), &[NERR_UserNotFound])?;
        for n in 0..=SLOTS {
            let group = wide(OsStr::new(&group_of(name, n)));
            done(
                NetLocalGroupDel(null(), group.as_ptr()),
                &[ERROR_NO_SUCH_ALIAS, NERR_GroupNotFound],
            )?;
        }
        RegDeleteKeyValueW(
            HKEY_LOCAL_MACHINE,
            wide(OsStr::new(HIDDEN)).as_ptr(),
            user.as_ptr(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_accounts() {
        assert!(is_ours("NotepadEX-0123abcd"));
        assert!(!is_ours("Administrator"));
        assert!(!is_ours("NotepadEX-"));
    }

    #[test]
    fn passwords_are_kept_encrypted() {
        let p = new_password().unwrap();
        let kept = protect(p.as_bytes(), false).unwrap();
        assert_ne!(kept, p.as_bytes());
        let back = unprotect(&from_hex(&hex(&kept)).unwrap()).unwrap();
        assert_eq!(back, p.as_bytes());
    }
}

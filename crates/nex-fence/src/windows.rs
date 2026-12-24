//! Windows: a user account of its own, and a restricted token.
//!
//! The programs run as another user than NotepadEX's ([`account`]), who can
//! open nothing in the user's profile. An entry in the permissions of a
//! folder opens it to that account's group.
//!
//! That alone would leave every folder open that was ever opened, and those
//! outside of the profile that any user may change. So the programs get a
//! restricted token too: Windows looks a second time at whether they may
//! open something, for a list of identities given with the token. It has
//! the account itself, "Users" and "Everyone", who may read the system and
//! installed programs, and one made-up identity for each folder the rules
//! open. The permissions of that folder get an entry for its identity; no
//! other program has it.
//!
//! (Without the account the token would have to leave the user out, and
//! Node.js could not talk to the programs it starts: Windows opens a new
//! pipe to the user who makes it.)
//!
//! Between two projects this is no wall for a program that means harm: it
//! may find a way to a process of the account without the token. The rest
//! of the user's files stays closed to that one too.
//!
//! Only `CreateProcessWithLogonW` starts programs as another user, and only
//! `CreateProcessAsUserW` takes a token. The standard library offers
//! neither, so NotepadEX's program is started in place of the wanted one
//! ([`run_if_asked`]). This starter opens the folders and starts the same
//! program once more in the account, which starts the wanted one with the
//! token. All use the same pipes, and end together.

mod account;

use crate::{Access, Rules};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{from_mut, null, null_mut};
use std::sync::Mutex;
use std::time::SystemTime;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES,
    READ_CONTROL, SYNCHRONIZE,
};
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

/// The arguments that make NotepadEX's program the starter, and the one in
/// the account.
const OUTER: &str = "--nex-fence";
const INNER: &str = "--nex-fence-inner";
/// Tells them the rules.
const VARIABLE: &str = "NOTEPADEX_FENCE";

/// Whether the account is there, asked again when its file has changed.
pub fn is_set_up(data: &Path) -> bool {
    static LAST: Mutex<Option<(PathBuf, SystemTime, bool)>> = Mutex::new(None);
    let Some(changed) = account::changed(data) else {
        return false;
    };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((d, t, there)) = &*last {
        if d == data && *t == changed {
            return *there;
        }
    }
    let there = account::load(data).is_some();
    *last = Some((data.to_path_buf(), changed, there));
    there
}

pub use account::{remove, set_up};

pub fn command(program: &Path, rules: &Rules, data: &Path) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot fence the program in: {e}"))?;
    // (spelled like the places in the rules)
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let folders: Vec<Value> = rules
        .openings()
        .iter()
        // The fence's own folder has the account's password; only its
        // folder for temporary files is opened. The Store's programs are
        // started by links that work for the user alone.
        .filter(|(p, _)| *p != data && !p.ends_with(r"Microsoft\WindowsApps"))
        .map(|(p, a)| json!([p.to_string_lossy(), *a == Access::Write]))
        .collect();
    let mut cmd = Command::new(exe);
    cmd.arg(OUTER).arg(program).env(
        VARIABLE,
        json!({ "data": data.to_string_lossy(), "folders": folders }).to_string(),
    );
    Ok(cmd)
}

pub fn run_if_asked() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(first) = args.first() else { return };
    let result = if first == OUTER {
        outer(&args[1..])
    } else if first == INNER {
        inner()
    } else if let Some(code) = account::run(&args) {
        Ok(code)
    } else {
        return;
    };
    let code = result.unwrap_or_else(|e| {
        eprintln!("NotepadEX could not start the program with limits: {e}");
        1
    });
    std::process::exit(code as i32);
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// `what` went wrong, with Windows' reason.
fn failed(what: &str) -> String {
    format!("{what}: {}", io::Error::last_os_error())
}

fn reason(e: u32) -> String {
    io::Error::from_raw_os_error(e as i32).to_string()
}

fn check(ok: BOOL, what: &str) -> Result<(), String> {
    if ok != 0 {
        Ok(())
    } else {
        Err(failed(what))
    }
}

fn hash(text: &str) -> [u32; 8] {
    let h = Sha256::digest(text);
    std::array::from_fn(|i| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap()))
}

/// An identity, in Windows' own form.
#[derive(Clone, PartialEq)]
struct Sid(Vec<u32>);

impl Sid {
    fn new(authority: u8, parts: &[u32]) -> Sid {
        // revision, count, six bytes of authority, then the parts
        let mut v = vec![
            u32::from_le_bytes([1, parts.len() as u8, 0, 0]),
            u32::from_le_bytes([0, 0, 0, authority]),
        ];
        v.extend(parts);
        Sid(v)
    }

    /// The group of everybody with an account here.
    fn users() -> Sid {
        Sid::new(5, &[32, 545])
    }

    fn everyone() -> Sid {
        Sid::new(1, &[0])
    }

    /// The identity a folder is opened to.
    fn of(path: &Path, write: bool) -> Sid {
        let kind = if write { "write" } else { "read" };
        Sid::named(&format!(
            "{kind}\n{}",
            path.to_string_lossy().to_lowercase()
        ))
    }

    /// The one that every limited program has.
    fn any() -> Sid {
        Sid::named("any")
    }

    fn named(name: &str) -> Sid {
        let h = hash(name);
        Sid::new(5, &[21, h[0], h[1], h[2], h[3]])
    }

    /// # Safety
    /// `sid` is a valid identity.
    unsafe fn copy(sid: PSID) -> Sid {
        let words = GetLengthSid(sid) as usize / 4;
        Sid(std::slice::from_raw_parts(sid.cast::<u32>(), words).to_vec())
    }

    fn ptr(&self) -> PSID {
        self.0.as_ptr() as PSID
    }

    /// As in `S-1-5-32-545`. (The authorities here fit in a byte.)
    fn text(&self) -> String {
        let authority = self.0[1].to_le_bytes()[3];
        let parts = self.0[2..].iter().map(|p| format!("-{p}"));
        format!("S-1-{authority}{}", parts.collect::<String>())
    }
}

/// A handle that is closed in the end.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: this handle's own, closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

fn own_token() -> Result<Handle, String> {
    let mut token = null_mut();
    // SAFETY: the call fills the handle in, which is closed when dropped.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut token) };
    check(ok, "the token cannot be opened")?;
    Ok(Handle(token))
}

/// The user this process runs as.
fn own_sid() -> Result<Sid, String> {
    let user = token_information(own_token()?.0, TokenUser).ok_or("no user")?;
    // SAFETY: Windows filled the buffer with this structure.
    unsafe { Ok(Sid::copy((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid)) }
}

/// What a token says about itself, `None` when it does not.
fn token_information(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    let mut size = 0;
    // SAFETY: the first call asks for the size, the second fills a buffer
    // of it (of u64, so that the structures in it are aligned).
    unsafe {
        GetTokenInformation(token, class, null_mut(), 0, &mut size);
        let mut buffer = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(token, class, buffer.as_mut_ptr().cast(), size, &mut size);
        (ok != 0).then_some(buffer)
    }
}

/// An entry that lets `sid` do `rights`.
fn entry(sid: &Sid, rights: u32, inherited: bool) -> EXPLICIT_ACCESS_W {
    EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: if inherited {
            SUB_CONTAINERS_AND_OBJECTS_INHERIT
        } else {
            NO_INHERITANCE
        },
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.ptr().cast(),
        },
    }
}

/// Whether `acl` has an entry that lets `sid` do `rights` here.
///
/// # Safety
/// `acl` is null or a valid list.
unsafe fn holds(acl: *const ACL, sid: &Sid, rights: u32) -> bool {
    if acl.is_null() {
        return false;
    }
    for i in 0..u32::from((*acl).AceCount) {
        let mut ace = null_mut();
        if GetAce(acl, i, &mut ace) == 0 {
            continue;
        }
        let ace: *const ACCESS_ALLOWED_ACE = ace.cast();
        // ACCESS_ALLOWED_ACE_TYPE is 0
        if (*ace).Header.AceType == 0
            && u32::from((*ace).Header.AceFlags) & INHERIT_ONLY_ACE == 0
            && (*ace).Mask & rights == rights
            && EqualSid((&raw const (*ace).SidStart) as PSID, sid.ptr()) != 0
        {
            return true;
        }
    }
    false
}

/// The permissions of a file, as Windows gives them.
struct Permissions {
    acl: *mut ACL,
    descriptor: PSECURITY_DESCRIPTOR,
}

impl Permissions {
    fn of(name: &[u16]) -> Result<Permissions, String> {
        let mut p = Permissions {
            acl: null_mut(),
            descriptor: null_mut(),
        };
        // SAFETY: the name ends in 0, and Windows fills the pointers in.
        let e = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut p.acl,
                null_mut(),
                &mut p.descriptor,
            )
        };
        if e == ERROR_SUCCESS {
            Ok(p)
        } else {
            Err(reason(e))
        }
    }

    /// The same list with `entries` made in it.
    fn with(&self, entries: &[EXPLICIT_ACCESS_W]) -> Result<List, String> {
        let mut list = null_mut();
        // SAFETY: the entries and the list live through the call.
        let e = unsafe {
            SetEntriesInAclW(entries.len() as u32, entries.as_ptr(), self.acl, &mut list)
        };
        if e == ERROR_SUCCESS {
            Ok(List(list))
        } else {
            Err(reason(e))
        }
    }
}

impl Drop for Permissions {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it (or it is null, which is allowed);
        // the list is a part of it.
        unsafe { LocalFree(self.descriptor) };
    }
}

/// A list that Windows allocated.
struct List(*mut ACL);

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: as in `Permissions`.
        unsafe { LocalFree(self.0.cast()) };
    }
}

/// Gives the file or folder, and what is in it, these permissions. That
/// takes a while for a large folder.
fn set_with_contents(name: &[u16], list: &List) -> Result<(), String> {
    // SAFETY: the name ends in 0, and the list is valid.
    let e = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            list.0,
            null_mut(),
        )
    };
    if e == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(reason(e))
    }
}

/// Gives the folder alone these permissions: what is in it is not looked at,
/// which for a home folder would take minutes.
fn set_alone(name: &[u16], old: &Permissions, list: &List) -> Result<(), String> {
    // SAFETY: the descriptor is zeroed, set up by the first call and lives
    // through the others, as does the list in it.
    unsafe {
        let (mut control, mut revision) = (0, 0);
        check(
            GetSecurityDescriptorControl(old.descriptor, &mut control, &mut revision),
            "no permissions",
        )?;
        let mut new: SECURITY_DESCRIPTOR = std::mem::zeroed();
        let at: PSECURITY_DESCRIPTOR = (&raw mut new).cast();
        // (the 1 is SECURITY_DESCRIPTOR_REVISION)
        check(InitializeSecurityDescriptor(at, 1), "no permissions")?;
        check(
            SetSecurityDescriptorDacl(at, 1, list.0, 0),
            "no permissions",
        )?;
        // whether it takes entries from the folder above stays as it is
        let mut keep = control & (SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED);
        if keep & SE_DACL_AUTO_INHERITED != 0 {
            keep |= SE_DACL_AUTO_INHERIT_REQ;
        }
        let bits = SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED | SE_DACL_AUTO_INHERIT_REQ;
        check(
            SetSecurityDescriptorControl(at, bits, keep),
            "no permissions",
        )?;
        check(
            SetFileSecurityW(name.as_ptr(), DACL_SECURITY_INFORMATION, at),
            "the permissions cannot be changed",
        )
    }
}

/// What a folder is opened for.
fn rights(write: bool) -> u32 {
    let mut rights = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    if write {
        rights |= FILE_GENERIC_WRITE | DELETE;
    }
    rights
}

/// Where it is noted that a folder was opened to `sid`.
fn note(notes: &Path, sid: &Sid) -> PathBuf {
    let name: String = sid.0[3..].iter().map(|p| format!("{p:08x}")).collect();
    notes.join(name)
}

/// Opens `path`, and what is in it, to programs with `group` and `sid`. It
/// is done once: a note says that it was completed.
fn open_to(path: &Path, group: &Sid, sid: &Sid, write: bool, notes: &Path) -> Result<(), String> {
    let name = wide(path.as_os_str());
    let old = Permissions::of(&name)?;
    let note = note(notes, sid);
    // SAFETY: the list is Windows' own.
    let there = |s: &Sid, rights: u32| unsafe { holds(old.acl, s, rights) };
    let all = |r: u32| there(&Sid::users(), r) || there(&Sid::everyone(), r);
    // (no list at all: open to everybody)
    if old.acl.is_null() || (!write && all(rights(false))) {
        return Ok(());
    }
    if note.exists() && there(sid, rights(write)) && there(group, rights(write)) {
        return Ok(());
    }
    let _ = std::fs::remove_file(&note);
    // (added to what an entry of the same identity has)
    let new = [
        entry(sid, rights(write), path.is_dir()),
        entry(group, rights(write), path.is_dir()),
    ];
    set_with_contents(&name, &old.with(&new)?)?;
    let _ = std::fs::write(&note, path.to_string_lossy().as_bytes());
    Ok(())
}

/// Lets the programs ask what `folder` is, not what is in it: Node.js does
/// that for each folder above the one it works in.
fn open_way(folder: &Path, group: &Sid) -> Result<(), String> {
    let name = wide(folder.as_os_str());
    let old = Permissions::of(&name)?;
    let look = FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE;
    // SAFETY: the list is Windows' own.
    let there = |s: &Sid| unsafe { holds(old.acl, s, look) };
    if old.acl.is_null() || (there(group) && there(&Sid::any())) {
        return Ok(());
    }
    let mut new = Vec::new();
    for sid in [group, &Sid::any()] {
        if !there(sid) {
            new.push(entry(sid, look, false));
        }
    }
    set_alone(&name, &old, &old.with(&new)?)
}

/// The folders of the user's profile that hold `path`.
fn ways(path: &Path, home: &Path) -> Vec<PathBuf> {
    path.ancestors()
        .skip(1)
        .take_while(|a| a.starts_with(home))
        .map(Path::to_path_buf)
        .collect()
}

fn home() -> Option<PathBuf> {
    crate::rules::real(&crate::places::home()?)
}

/// Takes the entries out of the permissions again, when the account is gone.
fn close_all(data: &Path, group: &Sid) {
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let notes = data.join("opened");
    let _lock = lock(&notes);
    let home = home();
    let mut alone = std::collections::BTreeSet::new();
    for n in std::fs::read_dir(&notes).into_iter().flatten().flatten() {
        let Ok(path) = std::fs::read_to_string(n.path()) else {
            continue;
        };
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            continue;
        }
        if let Some(h) = &home {
            alone.extend(ways(&path, h));
        }
        let sids = [Sid::of(&path, false), Sid::of(&path, true), group.clone()];
        let _ = close_to(&path, &sids, true);
        let _ = std::fs::remove_file(n.path());
    }
    for path in alone {
        let _ = close_to(&path, &[Sid::any(), group.clone()], false);
    }
}

fn close_to(path: &Path, sids: &[Sid], contents: bool) -> Result<(), String> {
    let name = wide(path.as_os_str());
    let old = Permissions::of(&name)?;
    // SAFETY: the list is Windows' own.
    if old.acl.is_null() || !sids.iter().any(|s| unsafe { holds(old.acl, s, 0) }) {
        return Ok(());
    }
    let gone: Vec<EXPLICIT_ACCESS_W> = sids
        .iter()
        .map(|s| {
            let mut e = entry(s, 0, false);
            e.grfAccessMode = REVOKE_ACCESS;
            e
        })
        .collect();
    let list = old.with(&gone)?;
    if contents {
        set_with_contents(&name, &list)
    } else {
        set_alone(&name, &old, &list)
    }
}

/// Held while permissions change: two programs starting at once would
/// overwrite each other's entries.
fn lock(notes: &Path) -> Option<std::fs::File> {
    let file = notes.join("lock");
    for _ in 0..6000 {
        let open = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(&file);
        match open {
            Ok(f) => return Some(f),
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(_) => return None,
        }
    }
    None
}

/// The token of this process, limited to `sids`.
fn restricted(sids: &[Sid], user: &Sid) -> Result<Handle, String> {
    let token = own_token()?;
    // SAFETY: every pointer is to something that lives through its call.
    unsafe {
        let groups = token_information(token.0, TokenGroups);
        let list: Vec<SID_AND_ATTRIBUTES> = sids
            .iter()
            .map(Sid::ptr)
            // this sign-in: the desktop and its windows belong to it
            .chain(groups.iter().flat_map(|g| {
                let g: *const TOKEN_GROUPS = g.as_ptr().cast();
                let all = std::slice::from_raw_parts(
                    (&raw const (*g).Groups).cast::<SID_AND_ATTRIBUTES>(),
                    (*g).GroupCount as usize,
                );
                all.iter()
                    // (SE_GROUP_LOGON_ID)
                    .filter(|s| s.Attributes & 0xC000_0000 == 0xC000_0000)
                    .map(|s| s.Sid)
                    .collect::<Vec<_>>()
            }))
            .map(|sid| SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: 0,
            })
            .collect();
        let mut new = null_mut();
        check(
            CreateRestrictedToken(
                token.0,
                DISABLE_MAX_PRIVILEGE
                    | if std::env::var_os("NEX_FENCE_TRY").is_some() {
                        WRITE_RESTRICTED
                    } else {
                        0
                    },
                0,
                null(),
                0,
                null(),
                list.len() as u32,
                list.as_ptr(),
                &mut new,
            ),
            "no limited token",
        )?;
        let new = Handle(new);
        // The user may look at the programs and end them: File > Helper
        // Programs does.
        let default = token_information(new.0, TokenDefaultDacl).ok_or("no default permissions")?;
        let default: *const TOKEN_DEFAULT_DACL = default.as_ptr().cast();
        let add = entry(user, GENERIC_ALL, false);
        let mut acl: *mut ACL = null_mut();
        let e = SetEntriesInAclW(1, &add, (*default).DefaultDacl, &mut acl);
        if e != ERROR_SUCCESS {
            return Err(reason(e));
        }
        let acl = List(acl);
        let set = TOKEN_DEFAULT_DACL { DefaultDacl: acl.0 };
        let ok = SetTokenInformation(
            new.0,
            TokenDefaultDacl,
            (&raw const set).cast(),
            size_of::<TOKEN_DEFAULT_DACL>() as u32,
        );
        check(ok, "the default permissions cannot be set")?;
        Ok(new)
    }
}

/// This process's variables, for `CreateProcessWithLogonW`, which would give
/// the account's own, with `new` ones in place of those of the same name.
fn variables(new: Vec<(OsString, OsString)>) -> Vec<u16> {
    let mut all: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| !new.iter().any(|(n, _)| n.eq_ignore_ascii_case(k)))
        .collect();
    all.extend(new);
    all.sort_by_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (k, v) in all {
        block.extend(k.encode_wide());
        block.push(b'='.into());
        block.extend(v.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// What is different for the account.
fn changes(spec: &Value, temp: &Path) -> Vec<(OsString, OsString)> {
    let mut new: Vec<(OsString, OsString)> = vec![
        // (the command line may have 1024 letters only)
        (VARIABLE.into(), spec.to_string().into()),
        ("TEMP".into(), temp.into()),
        ("TMP".into(), temp.into()),
    ];
    // Git uses a repository of another user than the account when it is
    // told so, and here all belong to another.
    let count = std::env::var("GIT_CONFIG_COUNT").ok();
    let count = count.and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    new.extend([
        (
            format!("GIT_CONFIG_KEY_{count}").into(),
            "safe.directory".into(),
        ),
        (format!("GIT_CONFIG_VALUE_{count}").into(), "*".into()),
        ("GIT_CONFIG_COUNT".into(), (count + 1).to_string().into()),
    ]);
    // Codex asks Windows, not the variables, whose home folder it is.
    let codex = crate::places::home().map(|h| h.join(".codex"));
    if let Some(dir) = codex.filter(|d| d.is_dir() && std::env::var_os("CODEX_HOME").is_none()) {
        new.push(("CODEX_HOME".into(), dir.into()));
    }
    new
}

/// How a program is started with this process's pipes.
fn startup() -> STARTUPINFOW {
    // SAFETY: a structure of numbers and pointers, for which 0 is fine.
    let mut s: STARTUPINFOW = unsafe { std::mem::zeroed() };
    s.cb = size_of::<STARTUPINFOW>() as u32;
    s.dwFlags = STARTF_USESTDHANDLES;
    // SAFETY: plain calls; a handle that is none is left alone.
    unsafe {
        s.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        s.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        s.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        for h in [s.hStdInput, s.hStdOutput, s.hStdError] {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        }
    }
    s
}

/// Lets the program run that was started, and waits for it. It ends, with
/// all that it started, when this process does.
fn wait(process: PROCESS_INFORMATION) -> Result<u32, String> {
    let (child, thread) = (Handle(process.hProcess), Handle(process.hThread));
    // SAFETY: the handles are open, and the structure has the size told.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        let job = (!job.is_null()).then(|| Handle(job));
        let held = job.as_ref().is_some_and(|job| {
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            );
            AssignProcessToJobObject(job.0, child.0) != 0
        });
        if !held {
            let e = failed("no job for the program");
            TerminateProcess(child.0, 1);
            return Err(e);
        }
        ResumeThread(thread.0);
        WaitForSingleObject(child.0, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(child.0, &mut code);
        Ok(code)
    }
}

/// Closes the starter in the account to the limited programs, who are the
/// same user: it has no such limits itself.
fn protect(process: &PROCESS_INFORMATION, user: &Sid) -> Result<(), String> {
    // all for the system and the user, nothing for the owner (OW)
    let text = format!(
        "D:P(A;;0x1fffff;;;SY)(A;;0x1fffff;;;{})(A;;RC;;;OW)",
        user.text()
    );
    let text = wide(OsStr::new(&text));
    let mut d: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: Windows allocates the descriptor, which is freed at the end.
    unsafe {
        check(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                1,
                &mut d,
                null_mut(),
            ),
            "no permissions",
        )?;
        let done = [process.hProcess, process.hThread]
            .into_iter()
            .all(|h| SetKernelObjectSecurity(h, DACL_SECURITY_INFORMATION, d) != 0);
        let result = check(done.into(), "the starter cannot be protected");
        LocalFree(d);
        result
    }
}

/// As the user: opens the folders and starts [`inner`] in the account.
fn outer(args: &[OsString]) -> Result<u32, String> {
    let (program, args) = args.split_first().ok_or("no program")?;
    let program =
        find(program).ok_or_else(|| format!("{} was not found", Path::new(program).display()))?;
    let rules = std::env::var(VARIABLE).map_err(|e| e.to_string())?;
    let rules: Value = serde_json::from_str(&rules).map_err(|e| e.to_string())?;
    let data = PathBuf::from(rules["data"].as_str().unwrap_or_default());
    let again = "Set it up again in File > Program Access.";
    let account = account::load(&data)
        .ok_or_else(|| format!("the Windows account for it is missing. {again}"))?;
    let group = account::group(&account.name).ok_or("the account has no group")?;
    let user = own_sid()?;
    let notes = data.join("opened");
    let temp = data.join("temp");
    for d in [&notes, &temp] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = crate::rules::real(&exe).unwrap_or(exe);
    let home = home();
    let mut sids = vec![Sid::any()];
    {
        let _lock = lock(&notes);
        let folders = rules["folders"].as_array().into_iter().flatten();
        let folders = folders.filter_map(|f| Some((PathBuf::from(f[0].as_str()?), f[1] == true)));
        let folders = folders.chain([(temp.clone(), true), (exe.clone(), false)]);
        for (path, write) in folders {
            let sid = Sid::of(&path, write);
            let ways = home.iter().flat_map(|h| ways(&path, h));
            for way in ways.collect::<Vec<_>>() {
                let _ = open_way(&way, &group);
            }
            match open_to(&path, &group, &sid, write, &notes) {
                Ok(()) => sids.push(sid),
                // the program says what it misses
                Err(e) => eprintln!("NotepadEX cannot open {} to it: {e}", path.display()),
            }
        }
    }
    let args: Option<Vec<&str>> = args.iter().map(|a| a.to_str()).collect();
    let spec = json!({
        "program": program.to_str().ok_or("its path has letters that are none")?,
        "args": args.ok_or("its arguments have letters that are none")?,
        "folder": std::env::current_dir().ok().and_then(|d| d.to_str().map(str::to_string)),
        "sids": sids.iter().map(|s| &s.0).collect::<Vec<_>>(),
        "user": user.0,
    });

    let [name, password] = [&account.name, &account.password].map(|s| wide(OsStr::new(s)));
    let mut line = Vec::new();
    quote(&mut line, plain(&exe).as_os_str());
    line.extend(format!(" {INNER}\0").encode_utf16());
    let exe = wide(plain(&exe).as_os_str());
    let here = wide(OsStr::new("."));
    let variables = variables(changes(&spec, &plain(&temp)));
    // a folder that the account can open; the wanted one comes later
    let root = wide(&system_root());
    // SAFETY: the structures are zeroed as documented, and every pointer
    // lives through its call.
    let process = unsafe {
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessWithLogonW(
            name.as_ptr(),
            here.as_ptr(),
            password.as_ptr(),
            LOGON_WITH_PROFILE,
            exe.as_ptr(),
            line.as_mut_ptr(),
            CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            variables.as_ptr().cast(),
            root.as_ptr(),
            &startup(),
            from_mut(&mut process),
        );
        if ok == 0 {
            let e = failed("the Windows account for it cannot sign in");
            return Err(format!("{e} {again}"));
        }
        process
    };
    if let Err(e) = protect(&process, &user) {
        // SAFETY: the process was just started and does not run yet.
        unsafe { TerminateProcess(process.hProcess, 1) };
        return Err(e);
    }
    wait(process)
}

/// In the account: starts the program with the token.
fn inner() -> Result<u32, String> {
    let spec = std::env::var(VARIABLE).map_err(|e| e.to_string())?;
    let spec: Value = serde_json::from_str(&spec).map_err(|e| e.to_string())?;
    // SAFETY: no other thread runs yet.
    unsafe { std::env::remove_var(VARIABLE) };
    let sid = |v: &Value| {
        let parts = v.as_array().into_iter().flatten();
        Sid(parts.filter_map(|p| Some(p.as_u64()? as u32)).collect())
    };
    let mut sids: Vec<Sid> = spec["sids"]
        .as_array()
        .into_iter()
        .flatten()
        .map(sid)
        .collect();
    sids.extend([
        own_sid()?,
        Sid::everyone(),
        Sid::users(),
        // RESTRICTED: Windows lets it read the user's part of the registry
        Sid::new(5, &[12]),
    ]);
    let token = if std::env::var("NEX_FENCE_TRY").is_ok_and(|v| v == "account") {
        own_token()?
    } else {
        restricted(&sids, &sid(&spec["user"]))?
    };
    let program = PathBuf::from(spec["program"].as_str().unwrap_or_default());
    let args = spec["args"].as_array().into_iter().flatten();
    let args: Vec<OsString> = args.filter_map(|a| Some(a.as_str()?.into())).collect();
    let (exe, mut line) = command_line(&program, &args)?;
    let exe = wide(exe.as_os_str());
    let folder = spec["folder"].as_str().map(|f| wide(OsStr::new(f)));
    // SAFETY: the structures are zeroed as documented, and every pointer
    // lives through its call.
    let process = unsafe {
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        check(
            CreateProcessAsUserW(
                token.0,
                exe.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                null(),
                folder.as_ref().map_or(null(), |f| f.as_ptr()),
                &startup(),
                from_mut(&mut process),
            ),
            &format!("{} does not start", program.display()),
        )?;
        process
    };
    wait(process)
}

fn system_root() -> OsString {
    std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())
}

/// `path` as programs know it, without the `\\?\` of [`crate::rules::real`].
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// Adds `arg` to a command line as programs take it apart.
fn quote(line: &mut Vec<u16>, arg: &OsStr) {
    let arg: Vec<u16> = arg.encode_wide().collect();
    let plain = !arg.is_empty() && !arg.iter().any(|c| b" \t\"\n".map(u16::from).contains(c));
    if plain {
        line.extend(arg);
        return;
    }
    line.push(b'"'.into());
    let mut slashes = 0;
    for c in arg {
        if c == u16::from(b'\\') {
            slashes += 1;
        } else {
            if c == u16::from(b'"') {
                line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes + 1));
            }
            slashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
    line.push(b'"'.into());
}

/// The same for a batch file, whose arguments cmd.exe reads first: the
/// standard library's way.
fn quote_for_batch(line: &mut Vec<u16>, arg: &OsStr) -> Result<(), String> {
    let arg: Vec<u16> = arg.encode_wide().collect();
    if arg.iter().any(|c| [0, 10, 13].contains(c)) {
        return Err("a batch file takes no line breaks in its arguments".into());
    }
    let safe = |c: &u16| {
        u8::try_from(*c).is_ok_and(|c| c.is_ascii_alphanumeric() || b"#$*+-./:?@\\_".contains(&c))
    };
    let quoted = arg.is_empty() || arg.last() == Some(&b'\\'.into()) || !arg.iter().all(safe);
    if !quoted {
        line.extend(arg);
        return Ok(());
    }
    line.push(b'"'.into());
    let mut slashes = 0;
    for c in arg {
        if c == u16::from(b'\\') {
            slashes += 1;
        } else {
            if c == u16::from(b'"') {
                line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
                line.push(b'"'.into());
            } else if c == u16::from(b'%') {
                // no variable's name can come before this one's
                line.extend("%%cd:~,".encode_utf16());
            }
            slashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
    line.push(b'"'.into());
    Ok(())
}

/// `program` as a file: one given without a folder is looked for on `PATH`.
fn find(program: &OsStr) -> Option<PathBuf> {
    let given = Path::new(program);
    let ends = ["", "exe", "cmd", "bat"];
    let with = |p: &Path| {
        ends.iter().find_map(|e| {
            let p = if e.is_empty() {
                p.to_path_buf()
            } else {
                let mut s = p.as_os_str().to_owned();
                s.push(".");
                s.push(e);
                s.into()
            };
            (p.extension().is_some() && p.is_file()).then_some(p)
        })
    };
    if given.components().count() > 1 {
        return with(given);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|d| with(&d.join(given)))
}

fn command_line(program: &Path, args: &[OsString]) -> Result<(PathBuf, Vec<u16>), String> {
    let mut line = Vec::new();
    let batch = program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if !batch {
        // (always quoted: its name may have spaces)
        line.push(b'"'.into());
        line.extend(program.as_os_str().encode_wide());
        line.push(b'"'.into());
        for a in args {
            line.push(b' '.into());
            quote(&mut line, a);
        }
        line.push(0);
        return Ok((program.to_path_buf(), line));
    }
    let cmd = PathBuf::from(system_root()).join(r"System32\cmd.exe");
    line.extend("cmd.exe /e:ON /v:OFF /d /c \"\"".encode_utf16());
    line.extend(program.as_os_str().encode_wide());
    line.push(b'"'.into());
    for a in args {
        line.push(b' '.into());
        quote_for_batch(&mut line, a)?;
    }
    line.push(b'"'.into());
    line.push(0);
    Ok((cmd, line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;

    fn text(line: &[u16]) -> String {
        let line = line.strip_suffix(&[0]).unwrap_or(line);
        OsString::from_wide(line).into_string().unwrap()
    }

    #[test]
    fn identities_as_text() {
        assert_eq!(Sid::users().text(), "S-1-5-32-545");
        assert_eq!(Sid::everyone().text(), "S-1-1-0");
    }

    #[test]
    fn plain_paths() {
        assert_eq!(plain(Path::new(r"\\?\C:\a")), Path::new(r"C:\a"));
        assert_eq!(plain(Path::new(r"\\?\UNC\a\b")), Path::new(r"\\?\UNC\a\b"));
    }

    #[test]
    fn folders_on_the_way() {
        let found = ways(Path::new(r"C:\Users\me\a\b"), Path::new(r"C:\Users\me"));
        assert_eq!(
            found,
            [Path::new(r"C:\Users\me\a"), Path::new(r"C:\Users\me")]
        );
        assert!(ways(Path::new(r"D:\a\b"), Path::new(r"C:\Users\me")).is_empty());
    }

    #[test]
    fn command_lines() {
        let args = ["a b".into(), r#"say "x\""#.into(), "".into(), "c".into()];
        let (_, line) = command_line(Path::new(r"C:\x y\p.exe"), &args).unwrap();
        assert_eq!(text(&line), r#""C:\x y\p.exe" "a b" "say \"x\\\"" "" c"#);
        let args = ["a&b".into(), "%PATH%".into()];
        let (_, line) = command_line(Path::new(r"C:\x\p.cmd"), &args).unwrap();
        assert_eq!(
            text(&line),
            r#"cmd.exe /e:ON /v:OFF /d /c ""C:\x\p.cmd" "a&b" "%%cd:~,%PATH%%cd:~,%"""#
        );
    }
}

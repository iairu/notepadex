//! Windows: a user account of its own, and groups for what is open.
//!
//! The programs run as another user than NotepadEX's ([`account`]), who can
//! open nothing in the user's profile. An entry in the permissions of a
//! folder opens it to that account's group.
//!
//! That alone would leave every folder open that was ever opened, and those
//! outside of the profile that any user may change. So what only some of
//! the programs may open is opened to another group of the account's, one
//! of [`SLOTS`] ([`Slot`]). Each program gets a token in which the groups
//! that are not for it do not count, nor does the one of all signed-in users
//! ("Users" still does, who may read the system and installed programs).
//!
//! (A token with a list of restricting identities would need no groups. But
//! under one Windows' own TLS does not work, which git, cargo and .NET use,
//! and unless the list has the user, Node.js cannot talk to the programs it
//! starts.)
//!
//! Between two projects this is no wall for a program that means harm: it
//! may find a way to a process of the account with other groups. The rest
//! of the user's files stays closed to that one too.
//!
//! Only `CreateProcessWithLogonW` starts programs as another user, and only
//! `CreateProcessAsUserW` takes a token. The standard library offers
//! neither, so NotepadEX's program is started in place of the wanted one
//! ([`run_if_asked`]). This starter opens the folders and starts the same
//! program once more in the account, which starts the wanted one with the
//! token. All use the same pipes, and end together.

mod account;
mod terminal;
pub mod token;

use crate::{Access, Rules};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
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
    FILE_SHARE_READ, READ_CONTROL, SYNCHRONIZE,
};
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

/// The arguments that make NotepadEX's program the starter, and the one in
/// the account.
const OUTER: &str = "--nex-fence";
const INNER: &str = "--nex-fence-inner";
/// How many places can be open to some of the programs and not to others. A
/// program has about five: its project, its own files. When all are taken,
/// the one that was not used for the longest time is closed.
const SLOTS: usize = 40;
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

pub use account::{random, remove, set_up};

/// Whether programs can be limited to some sites.
pub fn sites_support(data: &Path) -> Result<(), String> {
    let account = account::load(data).ok_or("The Windows account for it is missing.")?;
    account::net_closed(&account.name)
}

/// `only_here`: it may connect to this computer only, where the proxy is.
pub fn command(
    program: &Path,
    rules: &Rules,
    only_here: bool,
    data: &Path,
) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot fence the program in: {e}"))?;
    // (spelled like the places in the rules)
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let mut cmd = Command::new(exe);
    cmd.arg(OUTER).arg(program).env(
        VARIABLE,
        json!({
            "data": data.to_string_lossy(), "places": places(rules, &data), "only_here": only_here,
        })
        .to_string(),
    );
    Ok(cmd)
}

/// What a starter is told of the places that `rules` open.
fn places(rules: &Rules, data: &Path) -> Vec<Value> {
    rules
        .openings()
        .into_iter()
        // The fence's own folder has the account's password; only its
        // folder for temporary files is opened. The Store's programs are
        // started by links that work for the user alone.
        .filter(|o| o.place != *data && !o.place.ends_with(r"Microsoft\WindowsApps"))
        .map(|o| {
            let write = o.trees.iter().any(|(_, a)| *a == Access::Write);
            let trees: Vec<_> = o.trees.iter().map(|(p, _)| p.to_string_lossy()).collect();
            json!({
                "place": o.place.to_string_lossy(), "own": o.own, "write": write, "trees": trees,
            })
        })
        .collect()
}

pub fn run_if_asked() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(first) = args.first() else { return };
    let result = if first == OUTER {
        outer(&args[1..])
    } else if first == INNER {
        inner()
    } else if let Some(result) = token::run(first, &args[1..]) {
        result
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

    /// Everybody who signed in. Folders outside of the profile are often open
    /// to them.
    fn signed_in() -> Sid {
        Sid::new(5, &[11])
    }

    fn everyone() -> Sid {
        Sid::new(1, &[0])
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
        let mut ace = MaybeUninit::uninit();
        if GetAce(acl, i, ace.as_mut_ptr()) == 0 {
            continue;
        }
        // (Windows has written it: the call went well)
        let ace: *const ACCESS_ALLOWED_ACE = ace.assume_init().cast();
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

/// What was opened to one of the account's groups, kept in a file.
struct Slot {
    file: PathBuf,
    group: Sid,
    /// The place it is for.
    key: String,
    /// What was opened for it, and whether that was completed.
    trees: BTreeMap<String, bool>,
}

impl Slot {
    /// Number `n`; 0 is the group of what every program may open.
    fn load(notes: &Path, groups: &[Sid], n: usize) -> Slot {
        Slot::read(notes.join(format!("{n:02}.json")), groups[n].clone())
    }

    fn read(file: PathBuf, group: Sid) -> Slot {
        let v: Value = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let trees = v["trees"].as_object().into_iter().flatten();
        Slot {
            file,
            group,
            key: v["key"].as_str().unwrap_or_default().to_string(),
            trees: trees.map(|(k, v)| (k.clone(), *v == true)).collect(),
        }
    }

    fn save(&self) -> Result<(), String> {
        let text = json!({ "key": self.key, "trees": self.trees }).to_string();
        std::fs::write(&self.file, text).map_err(|e| format!("{}: {e}", self.file.display()))
    }

    /// The one for `key`, held as long as the file is open: it is not given
    /// to another place then.
    fn of(notes: &Path, groups: &[Sid], key: &str) -> Result<(usize, Slot, File), String> {
        let mut all = Vec::new();
        for n in 1..=SLOTS {
            let slot = Slot::load(notes, groups, n);
            if slot.key == key {
                let hold = hold(&slot.file, true).ok_or("a file of the fence cannot be opened")?;
                return Ok((n, slot, hold));
            }
            let used = std::fs::metadata(&slot.file).and_then(|m| m.modified());
            all.push((used.ok(), n, slot));
        }
        // (free ones have no file, and are first)
        all.sort_by_key(|(used, n, _)| (*used, *n));
        for (_, n, mut slot) in all {
            if hold(&slot.file, false).is_none() {
                continue;
            }
            for t in slot.trees.keys() {
                let _ = close_to(Path::new(t), std::slice::from_ref(&slot.group), true);
            }
            slot.key = key.to_string();
            slot.trees.clear();
            slot.save()?;
            let hold = hold(&slot.file, true).ok_or("a file of the fence cannot be opened")?;
            return Ok((n, slot, hold));
        }
        Err("too many programs run at once".into())
    }

    /// Opens `path`, and what is in it. It is done once, and not for reading
    /// what one of `readers` reads already.
    fn open(&mut self, path: &Path, write: bool, readers: &[Sid]) -> Result<(), String> {
        let name = wide(path.as_os_str());
        let old = Permissions::of(&name)?;
        // SAFETY: the list is Windows' own.
        let there = |s: &Sid| unsafe { holds(old.acl, s, rights(write)) };
        // (no list at all: open to everybody)
        if old.acl.is_null() || (!write && readers.iter().any(there)) {
            return Ok(());
        }
        let key = path.to_string_lossy().into_owned();
        if self.trees.get(&key) == Some(&true) && there(&self.group) {
            return Ok(());
        }
        self.trees.insert(key.clone(), false);
        self.save()?;
        let new = entry(&self.group, rights(write), path.is_dir());
        set_with_contents(&name, &old.with(&[new])?)?;
        self.trees.insert(key, true);
        self.save()
    }
}

/// Opens the file beside `file` that says it is in use: together with others
/// who use it, or alone, which fails when there are any.
fn hold(file: &Path, together: bool) -> Option<File> {
    let file = file.with_extension("use");
    if !file.exists() {
        std::fs::write(&file, "").ok()?;
    }
    let share = if together { FILE_SHARE_READ } else { 0 };
    let mut options = std::fs::OpenOptions::new();
    options.read(true).share_mode(share).open(file).ok()
}

/// Lets the programs ask what `folder` is, not what is in it: Node.js does
/// that for each folder above the one it works in.
fn open_way(folder: &Path, group: &Sid) -> Result<(), String> {
    let name = wide(folder.as_os_str());
    let old = Permissions::of(&name)?;
    let look = FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE;
    // SAFETY: the list is Windows' own.
    let there = |s: &Sid| unsafe { holds(old.acl, s, look) };
    if old.acl.is_null() || there(group) {
        return Ok(());
    }
    set_alone(&name, &old, &old.with(&[entry(group, look, false)])?)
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

/// Takes the entries of `groups` out of the permissions again, when the
/// account is gone.
fn close_all(data: &Path, groups: &[Sid]) {
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let notes = data.join("opened");
    let _lock = lock(&notes);
    let home = home();
    let (mut trees, mut alone) = (BTreeSet::new(), BTreeSet::new());
    for n in std::fs::read_dir(&notes).into_iter().flatten().flatten() {
        let v = std::fs::read_to_string(n.path()).unwrap_or_default();
        let v: Value = serde_json::from_str(&v).unwrap_or_default();
        let paths = v["trees"].as_object().into_iter().flatten();
        trees.extend(paths.map(|(p, _)| PathBuf::from(p)));
        let _ = std::fs::remove_file(n.path());
    }
    for t in trees {
        if let Some(h) = &home {
            alone.extend(ways(&t, h));
        }
        let _ = close_to(&t, groups, true);
    }
    for path in alone {
        let _ = close_to(&path, groups, false);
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
fn lock(notes: &Path) -> Option<File> {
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

/// The token of this process, in which the groups `off` do not count.
fn limited(off: &[Sid], user: &Sid) -> Result<Handle, String> {
    let token = own_token()?;
    let off: Vec<SID_AND_ATTRIBUTES> = off
        .iter()
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.ptr(),
            Attributes: 0,
        })
        .collect();
    // SAFETY: every pointer is to something that lives through its call.
    unsafe {
        let mut new = null_mut();
        check(
            CreateRestrictedToken(
                token.0,
                DISABLE_MAX_PRIVILEGE,
                off.len() as u32,
                off.as_ptr(),
                0,
                null(),
                0,
                null(),
                &mut new,
            ),
            "no limited token",
        )?;
        let new = Handle(new);
        // The user may look at the programs and end them: File > Helper
        // Programs does.
        open_default(&new, std::slice::from_ref(user))?;
        Ok(new)
    }
}

/// Has what the programs with `token` make be open to `sids` too.
fn open_default(token: &Handle, sids: &[Sid]) -> Result<(), String> {
    let default = token_information(token.0, TokenDefaultDacl).ok_or("no default permissions")?;
    let default: *const TOKEN_DEFAULT_DACL = default.as_ptr().cast();
    let add: Vec<_> = sids.iter().map(|s| entry(s, GENERIC_ALL, false)).collect();
    // SAFETY: Windows filled the buffer with that structure, and every
    // pointer is to something that lives through its call.
    unsafe {
        let mut acl: *mut ACL = null_mut();
        let old = (*default).DefaultDacl;
        let e = SetEntriesInAclW(add.len() as u32, add.as_ptr(), old, &mut acl);
        if e != ERROR_SUCCESS {
            return Err(reason(e));
        }
        let acl = List(acl);
        let set = TOKEN_DEFAULT_DACL { DefaultDacl: acl.0 };
        let ok = SetTokenInformation(
            token.0,
            TokenDefaultDacl,
            (&raw const set).cast(),
            size_of::<TOKEN_DEFAULT_DACL>() as u32,
        );
        check(ok, "the default permissions cannot be set")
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
    // SAFETY: plain calls.
    let own =
        [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|n| unsafe { GetStdHandle(n) });
    startup_with(own)
}

/// How a program is started with these as its input, output and errors.
fn startup_with([input, output, errors]: [HANDLE; 3]) -> STARTUPINFOW {
    // SAFETY: a structure of numbers and pointers, for which 0 is fine.
    let mut s: STARTUPINFOW = unsafe { std::mem::zeroed() };
    s.cb = size_of::<STARTUPINFOW>() as u32;
    s.dwFlags = STARTF_USESTDHANDLES;
    // SAFETY: plain calls; a handle that is none is left alone.
    unsafe {
        s.hStdInput = input;
        s.hStdOutput = output;
        s.hStdError = errors;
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
    let groups: Option<Vec<Sid>> = (0..=SLOTS)
        .map(|n| account::group(&account.name, n))
        .collect();
    let groups = groups.ok_or_else(|| format!("a group of the account is missing. {again}"))?;
    let user = own_sid()?;
    let notes = data.join("opened");
    let temp = data.join("temp");
    for d in [&notes, &temp] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = crate::rules::real(&exe).unwrap_or(exe);
    let home = home();
    // (the files are open as long as this process runs)
    let mut held = Vec::new();
    let mut on = Vec::new();
    {
        let _lock = lock(&notes).ok_or("folders are still being opened for another program")?;
        let mut common = Slot::load(&notes, &groups, 0);
        let way = common.group.clone();
        let readers = [Sid::users(), Sid::everyone()];
        let open = |slot: &mut Slot, path: &Path, write: bool| {
            for w in home.iter().flat_map(|h| ways(path, h)).collect::<Vec<_>>() {
                let _ = open_way(&w, &way);
            }
            if let Err(e) = slot.open(path, write, &readers) {
                // the program says what it misses
                eprintln!("NotepadEX cannot open {} to it: {e}", path.display());
            }
        };
        open(&mut common, &temp, true);
        open(&mut common, &exe, false);
        for p in rules["places"].as_array().into_iter().flatten() {
            let write = p["write"] == true;
            let trees = p["trees"].as_array().into_iter().flatten();
            let trees: Vec<PathBuf> = trees.filter_map(|t| Some(t.as_str()?.into())).collect();
            let place = p["place"].as_str().unwrap_or_default();
            if p["own"] != true {
                for t in &trees {
                    open(&mut common, t, write);
                }
                continue;
            }
            // (one with something closed in it is opened in parts)
            let whole = trees.first().is_some_and(|t| t.as_os_str() == place);
            let key = format!("{place}|{write}|{whole}");
            let (n, mut slot, hold) = Slot::of(&notes, &groups, &key)?;
            for t in &trees {
                open(&mut slot, t, write);
            }
            // (its time says when it was used)
            slot.save()?;
            held.push(hold);
            on.push(n);
        }
    }
    let net = account::net(&account.name);
    let only_here = rules["only_here"] == true;
    if only_here {
        account::net_closed(&account.name)?;
    }
    let off: Vec<&Sid> = (1..=SLOTS)
        .filter(|n| !on.contains(n))
        .map(|n| &groups[n])
        .chain(net.as_ref().filter(|_| !only_here))
        .collect();
    let args: Option<Vec<&str>> = args.iter().map(|a| a.to_str()).collect();
    // a program of another user cannot use this one's console
    let terminal = terminal::Outer::new()?;
    let spec = json!({
        "terminal": terminal.as_ref().map(|t| t.size()),
        "program": program.to_str().ok_or("its path has letters that are none")?,
        "args": args.ok_or("its arguments have letters that are none")?,
        "folder": std::env::current_dir().ok().and_then(|d| d.to_str().map(str::to_string)),
        "off": off.iter().map(|s| &s.0).collect::<Vec<_>>(),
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
    let startup = match &terminal {
        Some(t) => startup_with(t.handles()),
        None => startup(),
    };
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
            &startup,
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
    let relay = terminal.map(terminal::Outer::start);
    let code = wait(process);
    if let Some(relay) = relay {
        // the last of what it wrote
        let _ = relay.join();
    }
    drop(held);
    code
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
    let mut off: Vec<Sid> = spec["off"]
        .as_array()
        .into_iter()
        .flatten()
        .map(sid)
        .collect();
    off.push(Sid::signed_in());
    let token = limited(&off, &sid(&spec["user"]))?;
    let program = PathBuf::from(spec["program"].as_str().unwrap_or_default());
    let args = spec["args"].as_array().into_iter().flatten();
    let args: Vec<OsString> = args.filter_map(|a| Some(a.as_str()?.into())).collect();
    let (exe, mut line) = command_line(&program, &args)?;
    let exe = wide(exe.as_os_str());
    let folder = spec["folder"].as_str().map(|f| wide(OsStr::new(f)));
    if let Some(size) = terminal::given_size(&spec["terminal"]) {
        return terminal::run(size, &token, &exe, &mut line, folder.as_deref())
            .map_err(|e| format!("{}: {e}", program.display()));
    }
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

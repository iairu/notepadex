//! Windows: a restricted token. Windows looks twice at whether such a
//! program may open something: once for the user, as always, and once for a
//! list of identities given with the token. The list has "Users" and
//! "Everyone", who may read the system and installed programs but nothing in
//! a user's profile, and one made-up identity for each folder the rules
//! open. The permissions of that folder get an entry for its identity; no
//! other program has it, so the entry changes nothing for them.
//!
//! Only `CreateProcessAsUserW` takes a token, and the standard library does
//! not offer it: NotepadEX's program is started in place of the wanted one,
//! which it starts with its own pipes and waits for ([`run_if_asked`]).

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
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
};
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

/// The argument that makes NotepadEX's program the starter.
const FLAG: &str = "--nex-fence";
/// Tells it the rules.
const VARIABLE: &str = "NOTEPADEX_FENCE";

pub fn command(program: &Path, rules: &Rules, data: &Path) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot fence the program in: {e}"))?;
    let folders: Vec<Value> = rules
        .openings()
        .iter()
        .map(|(p, a)| json!([p.to_string_lossy(), *a == Access::Write]))
        .collect();
    // (spelled like the places in the rules)
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let mut cmd = Command::new(exe);
    cmd.arg(FLAG).arg(program).env(
        VARIABLE,
        json!({ "data": data.to_string_lossy(), "folders": folders }).to_string(),
    );
    Ok(cmd)
}

pub fn run_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != FLAG) {
        return;
    }
    let args: Vec<OsString> = args.collect();
    let code = match start(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("The fence around the program could not be set up: {e}");
            1
        }
    };
    std::process::exit(code);
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// `what` went wrong, with Windows' reason.
fn failed(what: &str) -> String {
    format!("{what}: {}", io::Error::last_os_error())
}

fn check(ok: BOOL, what: &str) -> Result<(), String> {
    if ok != 0 {
        Ok(())
    } else {
        Err(failed(what))
    }
}

/// An identity, in Windows' own form.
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

    /// The identity a folder is opened to.
    fn of(path: &Path, write: bool) -> Sid {
        let mut h = Sha256::new();
        h.update(if write { "write\n" } else { "read\n" });
        h.update(path.to_string_lossy().to_lowercase());
        Sid::named(&h.finalize())
    }

    fn named(hash: &[u8]) -> Sid {
        let part = |i: usize| u32::from_le_bytes(hash[i * 4..i * 4 + 4].try_into().unwrap());
        Sid::new(5, &[21, part(0), part(1), part(2), part(3)])
    }

    fn ptr(&self) -> PSID {
        self.0.as_ptr() as PSID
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

/// Whether `acl` has an entry for `sid`.
///
/// # Safety
/// `acl` is null or a valid list.
unsafe fn holds(acl: *const ACL, sid: &Sid) -> bool {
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
            && EqualSid((&raw const (*ace).SidStart) as PSID, sid.ptr()) != 0
        {
            return true;
        }
    }
    false
}

/// Gives `path`, and what is in it, an entry for `sid`. That takes a while
/// for a large folder, and is done once: `notes` remembers that it was
/// completed.
fn open_to(path: &Path, sid: &Sid, write: bool, notes: &Path) -> Result<(), String> {
    let name = wide(path.as_os_str());
    let note = notes.join(
        sid.0[3..]
            .iter()
            .map(|p| format!("{p:08x}"))
            .collect::<String>(),
    );
    let mut acl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: Windows allocates the description of the file, in which the
    // list is, and the new list; both are freed after their last use.
    unsafe {
        let e = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        );
        if e != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(e as i32).to_string());
        }
        // (no list at all: open to everyone already)
        let done = acl.is_null() || (note.exists() && holds(acl, sid));
        let mut result = ERROR_SUCCESS;
        if !done {
            let _ = std::fs::remove_file(&note);
            let mut rights = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
            if write {
                rights |= FILE_GENERIC_WRITE | DELETE;
            }
            let new = entry(sid, rights, path.is_dir());
            let mut list: *mut ACL = null_mut();
            result = SetEntriesInAclW(1, &new, acl, &mut list);
            if result == ERROR_SUCCESS {
                result = SetNamedSecurityInfoW(
                    name.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    list,
                    null_mut(),
                );
                LocalFree(list.cast());
            }
        }
        LocalFree(descriptor);
        if result != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(result as i32).to_string());
        }
        if !done {
            let _ = std::fs::write(&note, path.to_string_lossy().as_bytes());
        }
    }
    Ok(())
}

/// Held while permissions change: two programs starting at once would
/// overwrite each other's entries.
fn lock(notes: &Path) -> Option<std::fs::File> {
    let file = notes.join("lock");
    for _ in 0..1200 {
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
fn restricted(sids: &[Sid], own: &Sid) -> Result<Handle, String> {
    // SAFETY: every pointer is to something that lives through its call.
    unsafe {
        let mut token = null_mut();
        check(
            OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut token),
            "the token cannot be opened",
        )?;
        let token = Handle(token);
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
                    | if std::env::var("NEX_FENCE_TRY").is_ok_and(|t| t == "write") {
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
        // What the program makes that has no folder to take permissions
        // from (pipes, processes) must be open to one of its identities.
        let default = token_information(new.0, TokenDefaultDacl).ok_or("no default permissions")?;
        let default: *const TOKEN_DEFAULT_DACL = default.as_ptr().cast();
        let add = entry(own, GENERIC_ALL, false);
        let mut acl: *mut ACL = null_mut();
        let e = SetEntriesInAclW(1, &add, (*default).DefaultDacl, &mut acl);
        if e != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(e as i32).to_string());
        }
        let set = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
        let ok = SetTokenInformation(
            new.0,
            TokenDefaultDacl,
            (&raw const set).cast(),
            size_of::<TOKEN_DEFAULT_DACL>() as u32,
        );
        let ok = check(ok, "the default permissions cannot be set");
        LocalFree(acl.cast());
        ok?;
        Ok(new)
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
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let cmd = PathBuf::from(root).join(r"System32\cmd.exe");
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

fn start(args: &[OsString]) -> Result<i32, String> {
    let (program, args) = args.split_first().ok_or("no program")?;
    let program =
        find(program).ok_or_else(|| format!("{} was not found", Path::new(program).display()))?;
    let rules = std::env::var(VARIABLE).map_err(|e| e.to_string())?;
    let rules: Value = serde_json::from_str(&rules).map_err(|e| e.to_string())?;
    let data = PathBuf::from(rules["data"].as_str().unwrap_or_default());
    let notes = data.join("opened");
    let temp = data.join("temp");
    for d in [&notes, &temp] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }

    let own = Sid::named(&Sha256::digest(format!(
        "{} {:?}",
        std::process::id(),
        std::time::SystemTime::now()
    )));
    let mut sids = vec![
        Sid::new(1, &[0]),       // Everyone
        Sid::new(5, &[32, 545]), // Users
        // RESTRICTED: Windows lets it read the user's part of the registry
        Sid::new(5, &[12]),
    ];
    let trial = std::env::var("NEX_FENCE_TRY").unwrap_or_default();
    if trial == "wider" {
        sids.push(Sid::new(5, &[4]));
        sids.push(Sid::new(5, &[11]));
    }
    {
        let _lock = lock(&notes);
        let folders = rules["folders"].as_array().into_iter().flatten();
        let folders = folders.filter_map(|f| Some((PathBuf::from(f[0].as_str()?), f[1] == true)));
        // (the fence's own folder is open for its temporary files only:
        // the notes in it are not the program's to change)
        let folders = folders
            .filter(|(p, _)| *p != data)
            .chain([(temp.clone(), true)]);
        for (path, write) in folders {
            let sid = Sid::of(&path, write);
            match open_to(&path, &sid, write, &notes) {
                Ok(()) => sids.push(sid),
                // often open to everyone anyway; else the program says what
                // it misses
                Err(e) => eprintln!("NotepadEX cannot open {} to it: {e}", path.display()),
            }
        }
    }
    let token = restricted(
        &sids
            .into_iter()
            .chain([Sid(own.0.clone())])
            .collect::<Vec<_>>(),
        &own,
    )?;
    // SAFETY: no other thread runs yet.
    unsafe {
        std::env::remove_var(VARIABLE);
        std::env::set_var("TEMP", &temp);
        std::env::set_var("TMP", &temp);
    }

    let (exe, mut line) = command_line(&program, args)?;
    let exe = wide(exe.as_os_str());
    // SAFETY: the structures are zeroed as documented and filled in, every
    // pointer lives through its call, and the handles are closed at the end.
    unsafe {
        // ends the program, and what it started, with this process
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(failed("no job"));
        }
        let job = Handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        );
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = size_of::<STARTUPINFOW>() as u32;
        startup.dwFlags = STARTF_USESTDHANDLES;
        startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        for h in [startup.hStdInput, startup.hStdOutput, startup.hStdError] {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        }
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
                null(),
                &startup,
                from_mut(&mut process),
            ),
            &format!("{} does not start", program.display()),
        )?;
        let (child, thread) = (Handle(process.hProcess), Handle(process.hThread));
        if AssignProcessToJobObject(job.0, child.0) == 0 {
            let e = failed("no job for the program");
            TerminateProcess(child.0, 1);
            return Err(e);
        }
        ResumeThread(thread.0);
        WaitForSingleObject(child.0, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(child.0, &mut code);
        Ok(code as i32)
    }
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

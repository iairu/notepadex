//! Without the account: an AppContainer for each program
//! (<https://learn.microsoft.com/windows/win32/secauthz/appcontainer-isolation>),
//! which needs no administrator. The program runs as the user, but opens
//! only what an entry in the permissions opens to its container.
//!
//! The entries are for capabilities, which are identities that a process is
//! started with: one for what every program may open and one for each place
//! that is a program's own ([`capability`]). So there is no limit to their
//! number, and a program has only those that it was started with.
//!
//! NotepadEX's program is the starter, as with the account: as the user it
//! opens the places and starts itself in the container ([`outer`]), and that
//! one starts the wanted program ([`inner`]). It is there for two things:
//! Windows gives the first process of a container other folders than the
//! user's in its variables, and no container reaches this computer's own
//! ports, where the proxy is. It listens on one inside the container, and
//! has the starter outside connect ([`relay`]).

use super::*;
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::OnceLock;
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};

const OUTER: &str = "--nex-fence-box";
const INNER: &str = "--nex-fence-box-inner";
/// The variables that Windows changes for a container's first process.
const CHANGED: [&str; 3] = ["LOCALAPPDATA", "TEMP", "TMP"];
/// What says that a container is registered already.
const REGISTERED: i32 = 0x8007_00B7_u32 as i32;
/// The capabilities to connect: to the internet, to be reached from there,
/// and in the local network.
const NETWORK: [u32; 3] = [1, 2, 3];

/// `SE_GROUP_ENABLED`
const ENABLED: u32 = 4;

/// The name of the container of a program ([`crate::key`]): two programs
/// cannot reach each other's processes.
fn name(key: &str) -> String {
    let h = hash(key);
    format!("NotepadEX.Helper.{:08x}{:08x}", h[0], h[1])
}

/// The identity that `what` is opened to.
fn capability(what: &str) -> Sid {
    let mut parts = vec![3, 1024];
    parts.extend(hash(&format!("NotepadEX {what}")));
    Sid::new(15, &parts)
}

/// The container's identity. It is registered the first time: a key and an
/// empty folder of the user.
fn register(key: &str) -> Result<Sid, String> {
    let name = wide(OsStr::new(&name(key)));
    let about = wide(OsStr::new("A program that NotepadEX limits to the project"));
    let mut sid: PSID = null_mut();
    // SAFETY: the texts are C strings, there are no capabilities, and
    // Windows allocates the identity, which is freed after it was copied.
    unsafe {
        let mut r = CreateAppContainerProfile(
            name.as_ptr(),
            name.as_ptr(),
            about.as_ptr(),
            null(),
            0,
            &mut sid,
        );
        if r == REGISTERED {
            r = DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid);
        }
        if r < 0 {
            return Err(io::Error::from_raw_os_error(r).to_string());
        }
        let copy = Sid::copy(sid);
        FreeSid(sid);
        Ok(copy)
    }
}

/// Whether this Windows has containers, or why not.
pub fn support() -> Result<(), String> {
    static KNOWN: OnceLock<Result<(), String>> = OnceLock::new();
    KNOWN
        .get_or_init(|| {
            register("").map_err(|e| format!("Windows cannot limit programs here: {e}"))?;
            Ok(())
        })
        .clone()
}

/// How `program` ([`crate::key`]) runs in its container. `door` is the port
/// of the proxy, and `only`: it connects nowhere else.
pub fn command(
    key: &str,
    program: &Path,
    rules: &Rules,
    door: Option<u16>,
    only: bool,
    data: &Path,
) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot fence the program in: {e}"))?;
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let spec = json!({
        "key": key, "data": data.to_string_lossy(), "places": places(rules, &data),
        "door": door, "only": only,
    });
    let mut cmd = Command::new(exe);
    cmd.arg(OUTER).arg(program).env(VARIABLE, spec.to_string());
    Ok(cmd)
}

/// The part of [`super::run_if_asked`] that is about containers.
pub fn run(first: &OsStr, args: &[OsString]) -> Option<Result<u32, String>> {
    if first == OUTER {
        Some(outer(args))
    } else if first == INNER {
        Some(inner())
    } else {
        None
    }
}

/// What was opened for `what`, kept in a file of `notes`.
fn note(notes: &Path, what: &str) -> Slot {
    let sid = capability(what);
    let file = notes.join(format!("{:08x}{:08x}.json", sid.0[4], sid.0[5]));
    let mut slot = Slot::read(file, sid);
    slot.key = what.to_string();
    slot
}

const COMMON: &str = "common";

fn notes(data: &Path) -> PathBuf {
    data.join("boxed")
}

/// Takes the entries for containers out of the permissions again.
pub fn close_all(data: &Path) {
    let data = crate::rules::real(data).unwrap_or_else(|| data.to_path_buf());
    let notes = notes(&data);
    if !notes.is_dir() {
        return;
    }
    let _lock = lock(&notes);
    let home = home();
    let common = [capability(COMMON)];
    let mut ways = BTreeSet::new();
    for n in std::fs::read_dir(&notes).into_iter().flatten().flatten() {
        if n.path().extension().is_none_or(|e| e != "json") {
            continue;
        }
        let v = std::fs::read_to_string(n.path()).unwrap_or_default();
        let v: Value = serde_json::from_str(&v).unwrap_or_default();
        let sid = [capability(v["key"].as_str().unwrap_or_default())];
        for (t, _) in v["trees"].as_object().into_iter().flatten() {
            let t = Path::new(t);
            ways.extend(home.iter().flat_map(|h| super::ways(t, h)));
            let _ = close_to(t, &sid, true);
        }
        let _ = std::fs::remove_file(n.path());
    }
    for w in ways {
        let _ = close_to(&w, &common, false);
    }
}

/// Forgets the container of a program that is gone.
#[allow(dead_code)]
pub fn unregister(key: &str) {
    let name = wide(OsStr::new(&name(key)));
    // SAFETY: the name is a C string.
    unsafe { DeleteAppContainerProfile(name.as_ptr()) };
}

/// The list of what a process is started with besides the usual.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> Result<Self, String> {
        let mut size = 0;
        // SAFETY: the first call only tells the size, the second one gets
        // that much, aligned.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
            let mut list = Self(vec![0; size.div_ceil(size_of::<usize>())]);
            let ok = InitializeProcThreadAttributeList(list.get(), count, 0, &mut size);
            check(ok, "no list of attributes")?;
            Ok(list)
        }
    }

    fn get(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// `value` has to live until the process was started.
    fn set<T>(&mut self, what: u32, value: &[T]) -> Result<(), String> {
        // SAFETY: the pointer and the size belong together.
        let ok = unsafe {
            UpdateProcThreadAttribute(
                self.get(),
                0,
                what as usize,
                value.as_ptr().cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        };
        check(ok, "an attribute is not taken")
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: it was initialized.
        unsafe { DeleteProcThreadAttributeList(self.get()) };
    }
}

/// As the user: opens the places and starts [`inner`] in the container.
fn outer(args: &[OsString]) -> Result<u32, String> {
    let (program, args) = args.split_first().ok_or("no program")?;
    let program =
        find(program).ok_or_else(|| format!("{} was not found", Path::new(program).display()))?;
    let spec = std::env::var(VARIABLE).map_err(|e| e.to_string())?;
    let spec: Value = serde_json::from_str(&spec).map_err(|e| e.to_string())?;
    let container = register(spec["key"].as_str().unwrap_or_default())?;
    let data = PathBuf::from(spec["data"].as_str().unwrap_or_default());
    let (notes, temp) = (notes(&data), data.join("temp"));
    for d in [&notes, &temp] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = crate::rules::real(&exe).unwrap_or(exe);
    let mut capabilities = vec![capability(COMMON)];
    {
        let _lock = lock(&notes).ok_or("folders are still being opened for another program")?;
        let mut common = note(&notes, COMMON);
        let home = home();
        let open = |slot: &mut Slot, path: &Path, write: bool| {
            for w in home.iter().flat_map(|h| ways(path, h)) {
                let _ = open_way(&w, &capabilities[0]);
            }
            if let Err(e) = slot.open(path, write, &[Sid::packages()]) {
                // the program says what it misses
                eprintln!("NotepadEX cannot open {} to it: {e}", path.display());
            }
        };
        open(&mut common, &temp, true);
        open(&mut common, &exe, false);
        let mut own = Vec::new();
        for p in spec["places"].as_array().into_iter().flatten() {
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
            let mut slot = note(&notes, &format!("{place}|{write}|{whole}"));
            for t in &trees {
                open(&mut slot, t, write);
            }
            own.push(slot.group);
        }
        capabilities.extend(own);
    }
    if spec["only"] != true {
        capabilities.extend(NETWORK.map(|n| Sid::new(15, &[3, n])));
    }

    let args: Option<Vec<&str>> = args.iter().map(|a| a.to_str()).collect();
    let door = spec["door"].as_u64().and_then(|p| u16::try_from(p).ok());
    // asked for connections there, and told their pipes
    let pipes = || io::pipe().map_err(|e| format!("no pipe: {e}"));
    let ((asked, asks), (told, tells)) = (pipes()?, pipes()?);
    let number = |h: HANDLE| h as usize as u64;
    let old = CHANGED.map(|n| (n, std::env::var(n).ok()));
    let temp = plain(&temp);
    let old: BTreeMap<&str, Option<String>> = (old.into_iter())
        .map(|(n, v)| match n {
            "LOCALAPPDATA" => (n, v),
            _ => (n, Some(temp.to_string_lossy().into_owned())),
        })
        .collect();
    let inner = json!({
        "program": program.to_str().ok_or("its path has letters that are none")?,
        "args": args.ok_or("its arguments have letters that are none")?,
        "folder": std::env::current_dir().ok().and_then(|d| d.to_str().map(str::to_string)),
        "variables": old,
        "door": door,
        "asks": number(asks.as_raw_handle()),
        "told": number(told.as_raw_handle()),
    });
    let mut line = Vec::new();
    quote(&mut line, plain(&exe).as_os_str());
    line.extend(format!(" {INNER}\0").encode_utf16());
    let exe = wide(plain(&exe).as_os_str());
    let block = variables(vec![(VARIABLE.into(), inner.to_string().into())]);
    let root = wide(&system_root());

    let list: Vec<SID_AND_ATTRIBUTES> = (capabilities.iter())
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.ptr(),
            Attributes: ENABLED,
        })
        .collect();
    let security = [SECURITY_CAPABILITIES {
        AppContainerSid: container.ptr(),
        Capabilities: list.as_ptr().cast_mut(),
        CapabilityCount: list.len() as u32,
        Reserved: 0,
    }];
    let mut own = startup();
    // these and no others of this process, each once
    let mut handles: Vec<HANDLE> = Vec::new();
    for h in [
        own.hStdInput,
        own.hStdOutput,
        own.hStdError,
        asks.as_raw_handle(),
        told.as_raw_handle(),
    ] {
        if !h.is_null() && h != INVALID_HANDLE_VALUE && !handles.contains(&h) {
            // SAFETY: the handle is open.
            unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
            handles.push(h);
        }
    }
    let mut attributes = Attributes::new(2)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &security)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
    own.cb = size_of::<STARTUPINFOEXW>() as u32;
    let startup = STARTUPINFOEXW {
        StartupInfo: own,
        lpAttributeList: attributes.get(),
    };
    // SAFETY: every pointer lives through the call.
    let process = unsafe {
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            exe.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            block.as_ptr().cast(),
            root.as_ptr(),
            &raw const startup.StartupInfo,
            from_mut(&mut process),
        );
        check(ok, "the container does not start")?;
        process
    };
    drop((asks, told));
    if let Some(port) = door {
        let target = process.hProcess as usize;
        std::thread::spawn(move || connect(asked, tells, port, target));
    }
    wait(process)
}

/// Outside: for each byte that comes, connects to the proxy and gives the
/// process `target` two pipes to it.
fn connect(mut asked: PipeReader, mut tells: PipeWriter, port: u16, target: usize) {
    let mut one = [0];
    while asked.read_exact(&mut one).is_ok() {
        let new = || -> Option<[u64; 2]> {
            let to = TcpStream::connect(("127.0.0.1", port)).ok()?;
            let from = to.try_clone().ok()?;
            let ((mut up, theirs_up), (theirs_down, mut down)) =
                (io::pipe().ok()?, io::pipe().ok()?);
            let ends = [
                give(theirs_down.into(), target)?,
                give(theirs_up.into(), target)?,
            ];
            std::thread::spawn(move || {
                let _ = io::copy(&mut up, &mut &to);
                let _ = to.shutdown(Shutdown::Write);
            });
            std::thread::spawn(move || {
                let _ = io::copy(&mut &from, &mut down);
            });
            Some(ends)
        };
        let ends = new().unwrap_or_default();
        let bytes: Vec<u8> = ends.iter().flat_map(|e| e.to_le_bytes()).collect();
        if tells.write_all(&bytes).is_err() {
            return;
        }
    }
}

/// Moves a handle into process `target`: its number there.
fn give(handle: OwnedHandle, target: usize) -> Option<u64> {
    let mut there = null_mut();
    // SAFETY: both processes and the handle are open.
    let ok = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            handle.as_raw_handle(),
            target as HANDLE,
            &mut there,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    (ok != 0).then_some(there as usize as u64)
}

/// Takes over handle `number`, which others gave this process.
///
/// # Safety
/// It is open, and nothing else closes it.
unsafe fn take(number: u64) -> OwnedHandle {
    let h = number as usize as HANDLE;
    // (not for the programs that are started from here)
    SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
    OwnedHandle::from_raw_handle(h)
}

/// Inside: a port of the container's own, which leads to the proxy.
fn relay(mut asks: PipeWriter, mut told: PipeReader) -> io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for from in listener.incoming().flatten() {
            let mut ends = [0; 16];
            if asks.write_all(&[1]).is_err() || told.read_exact(&mut ends).is_err() {
                return;
            }
            let [down, up] =
                [0, 8].map(|i| u64::from_le_bytes(ends[i..i + 8].try_into().expect("eight bytes")));
            let Ok(to) = from.try_clone() else { return };
            if down == 0 || up == 0 {
                continue;
            }
            // SAFETY: the starter made both for this process alone.
            let (mut down, mut up) =
                unsafe { (PipeReader::from(take(down)), PipeWriter::from(take(up))) };
            std::thread::spawn(move || {
                let _ = io::copy(&mut &from, &mut up);
            });
            std::thread::spawn(move || {
                let _ = io::copy(&mut down, &mut &to);
                let _ = to.shutdown(Shutdown::Write);
            });
        }
    });
    Ok(port)
}

/// In the container: starts the program.
fn inner() -> Result<u32, String> {
    let spec = std::env::var(VARIABLE).map_err(|e| e.to_string())?;
    let spec: Value = serde_json::from_str(&spec).map_err(|e| e.to_string())?;
    // SAFETY: no other thread runs yet, and the handles are from the
    // starter, for this alone.
    let (asks, told) = unsafe {
        std::env::remove_var(VARIABLE);
        for (name, value) in spec["variables"].as_object().into_iter().flatten() {
            match value.as_str() {
                Some(v) => std::env::set_var(name, v),
                None => std::env::remove_var(name),
            }
        }
        let at = |k: &str| spec[k].as_u64().unwrap_or_default();
        (
            PipeWriter::from(take(at("asks"))),
            PipeReader::from(take(at("told"))),
        )
    };
    if let Some(door) = spec["door"].as_u64() {
        let port = relay(asks, told).map_err(|e| format!("no way to its sites: {e}"))?;
        let (old, new) = (format!("127.0.0.1:{door}"), format!("127.0.0.1:{port}"));
        for (name, value) in std::env::vars_os() {
            if let Some(v) = value.to_str().filter(|v| v.contains(&old)) {
                // SAFETY: the threads of `relay` use no variables.
                unsafe { std::env::set_var(name, v.replace(&old, &new)) };
            }
        }
    }
    let program = PathBuf::from(spec["program"].as_str().unwrap_or_default());
    let args = spec["args"].as_array().into_iter().flatten();
    let args: Vec<OsString> = args.filter_map(|a| Some(a.as_str()?.into())).collect();
    let (exe, mut line) = command_line(&program, &args)?;
    let exe = wide(exe.as_os_str());
    let folder = spec["folder"].as_str().map(|f| wide(OsStr::new(f)));
    // SAFETY: every pointer lives through the call.
    let process = unsafe {
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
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
        );
        check(ok, &format!("{} does not start", program.display()))?;
        process
    };
    wait(process)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_program_has_a_container() {
        assert_ne!(name("agents:a"), name("agents:b"));
        // (Windows takes 64 letters)
        assert!(name("languageServers:x").len() <= 64);
        let c = capability("x").text();
        assert!(c.starts_with("S-1-15-3-1024-"), "{c}");
        assert_ne!(c, capability("y").text());
    }
}

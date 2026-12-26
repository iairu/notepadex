//! An AppContainer (<https://learn.microsoft.com/windows/win32/secauthz/appcontainer-isolation>)
//! without capabilities: no files but those every container may read, no
//! network. The process is in a job that keeps it from starting others and
//! ends it with NotepadEX.

use std::ffi::{c_void, OsStr, OsString};
use std::io::{self, PipeReader, PipeWriter};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{
    LocalFree, SetHandleInformation, ERROR_SUCCESS, HANDLE, HANDLE_FLAG_INHERIT,
};
use windows_sys::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W,
    GRANT_ACCESS, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
    TRUSTEE_W,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenIsAppContainer, ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_CAPABILITIES, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicUIRestrictions,
    JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_BASIC_UI_RESTRICTIONS,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_UILIMIT_DESKTOP,
    JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess,
    InitializeProcThreadAttributeList, OpenProcessToken, ResumeThread, TerminateProcess,
    UpdateProcThreadAttribute, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

/// The container's name. Its identity follows from it, but Windows starts a
/// process only in a container the user has registered ("the system cannot
/// find the file specified").
const NAME: &str = "NotepadEX.Reader";

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// What [`CreateAppContainerProfile`] says when the container is there.
const REGISTERED: i32 = 0x8007_00B7_u32 as i32;

/// The container's identity. It is registered the first time, which needs no
/// administrator: a key and an empty folder of the user. It is kept as long as the program runs.
fn container() -> io::Result<PSID> {
    static SID: OnceLock<Result<usize, i32>> = OnceLock::new();
    let sid = SID.get_or_init(|| {
        let mut sid: PSID = null_mut();
        let name = wide(OsStr::new(NAME));
        let about = wide(OsStr::new(
            "Reads pictures, PDFs and Office files for NotepadEX",
        ));
        // SAFETY: the texts are C strings, there are no capabilities, and
        // Windows allocates the identity.
        let r = unsafe {
            let r = CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                about.as_ptr(),
                null(),
                0,
                &mut sid,
            );
            match r {
                REGISTERED => DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid),
                r => r,
            }
        };
        if r >= 0 {
            Ok(sid as usize)
        } else {
            Err(r)
        }
    });
    match sid {
        Ok(sid) => Ok(*sid as PSID),
        Err(e) => Err(io::Error::from_raw_os_error(*e)),
    }
}

pub struct Process {
    process: OwnedHandle,
    /// Ends the process when it is closed.
    _job: OwnedHandle,
}

impl Process {
    pub fn kill(&mut self) {
        // SAFETY: the handle is open.
        unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
    }
}

fn check(ok: i32) -> io::Result<()> {
    match ok {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// The list of what a process is started with besides the usual.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: the first call only tells the size, the second one gets
        // that much, aligned.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
            let mut list = Self(vec![0; size.div_ceil(size_of::<usize>())]);
            check(InitializeProcThreadAttributeList(
                list.get(),
                count,
                0,
                &mut size,
            ))?;
            Ok(list)
        }
    }

    fn get(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// `value` has to live until the process was started.
    fn set<T>(&mut self, what: u32, value: &[T]) -> io::Result<()> {
        // SAFETY: the pointer and the size belong together.
        check(unsafe {
            UpdateProcThreadAttribute(
                self.get(),
                0,
                what as usize,
                value.as_ptr().cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: it was initialized.
        unsafe { DeleteProcThreadAttributeList(self.get()) };
    }
}

fn job(memory: u64) -> io::Result<OwnedHandle> {
    // SAFETY: plain calls; the structures are zeroed as documented and have
    // the sizes told.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.ProcessMemoryLimit = usize::try_from(memory).unwrap_or(usize::MAX);
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_GLOBALATOMS
                | JOB_OBJECT_UILIMIT_HANDLES
                | JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        };
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicUIRestrictions,
            (&raw const ui).cast(),
            size_of_val(&ui) as u32,
        ))?;
        Ok(job)
    }
}

/// Variables as `CreateProcessW` takes them: sorted, one after another.
fn block(mut variables: Vec<(OsString, OsString)>) -> Vec<u16> {
    variables.sort_by_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut out = Vec::new();
    for (k, v) in variables {
        out.extend(k.encode_wide());
        out.push(u16::from(b'='));
        out.extend(v.encode_wide());
        out.push(0);
    }
    out.extend([0, 0]);
    out
}

/// `args` are NotepadEX's own: they have no spaces or quotes.
pub fn start(
    program: &Path,
    args: &[&str],
    memory: u64,
    input: PipeReader,
    output: PipeWriter,
) -> io::Result<Process> {
    let mut line: Vec<u16> = vec![u16::from(b'"')];
    line.extend(program.as_os_str().encode_wide());
    line.extend(format!("\" {}\0", args.join(" ")).encode_utf16());
    let program = wide(program.as_os_str());
    let variables = block(crate::variables());
    // a folder that it can open
    let folder = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let folder = wide(&folder);
    let handles: [HANDLE; 2] = [input.as_raw_handle(), output.as_raw_handle()];
    let capabilities = [SECURITY_CAPABILITIES {
        AppContainerSid: container()?,
        Capabilities: null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    }];
    let job = job(memory)?;
    let mut attributes = Attributes::new(2)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities)?;
    // these and no others of this process
    attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
    // SAFETY: the structures are zeroed as documented, and every pointer
    // lives through its call. The handles of the process are new.
    unsafe {
        for h in handles {
            check(SetHandleInformation(
                h,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            ))?;
        }
        let mut startup: STARTUPINFOEXW = std::mem::zeroed();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.lpAttributeList = attributes.get();
        let mut new: PROCESS_INFORMATION = std::mem::zeroed();
        check(CreateProcessW(
            program.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            variables.as_ptr().cast::<c_void>(),
            folder.as_ptr(),
            &raw const startup.StartupInfo,
            &mut new,
        ))?;
        let thread = OwnedHandle::from_raw_handle(new.hThread);
        let mut process = Process {
            process: OwnedHandle::from_raw_handle(new.hProcess),
            _job: job,
        };
        let held = AssignProcessToJobObject(
            process._job.as_raw_handle(),
            process.process.as_raw_handle(),
        );
        if let Err(e) = check(held) {
            process.kill();
            return Err(e);
        }
        ResumeThread(thread.as_raw_handle());
        Ok(process)
    }
}

/// Lets the container read and run the file `program`, as it already may
/// under `C:\Program Files`. Once for each start of NotepadEX: whoever comes
/// later, or waited here meanwhile, learns whether it can by now.
pub fn open_program(program: &Path) -> io::Result<()> {
    static TRIED: Mutex<Option<bool>> = Mutex::new(None);
    let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
    match *tried {
        Some(true) => Ok(()),
        Some(false) => Err(io::ErrorKind::PermissionDenied.into()),
        None => {
            let done = let_in(program);
            *tried = Some(done.is_ok());
            done
        }
    }
}

fn let_in(program: &Path) -> io::Result<()> {
    let sid = container()?;
    let name = wide(program.as_os_str());
    let code = |c: u32| match c {
        ERROR_SUCCESS => Ok(()),
        c => Err(io::Error::from_raw_os_error(c as i32)),
    };
    // SAFETY: Windows allocates the descriptor, which holds the old list,
    // and the new list; both are freed at the end.
    unsafe {
        let mut old: *mut ACL = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        code(GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old,
            null_mut(),
            &mut descriptor,
        ))?;
        let more = EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: NO_INHERITANCE,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: sid.cast(),
            },
        };
        let mut new: *mut ACL = null_mut();
        let done = code(SetEntriesInAclW(1, &more, old, &mut new)).and_then(|()| {
            code(SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                new,
                null(),
            ))
        });
        LocalFree(new.cast());
        LocalFree(descriptor);
        done
    }
}

/// The process is in the container from the start, and its job limits the
/// memory: this makes sure of the container. No other code gets into it
/// from here on, where Windows can do that.
pub fn shut(_memory: u64) -> Result<(), String> {
    // SAFETY: the token is open for the second call, which gets the size of
    // a number.
    unsafe {
        let mut token: HANDLE = null_mut();
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))
        .map_err(|e| e.to_string())?;
        let token = OwnedHandle::from_raw_handle(token);
        let (mut inside, mut size) = (0u32, 0);
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenIsAppContainer,
            (&raw mut inside).cast(),
            size_of::<u32>() as u32,
            &mut size,
        ))
        .map_err(|e| e.to_string())?;
        match inside {
            0 => Err("Windows did not put it into its container".into()),
            _ => {
                nex_foreign::lock();
                Ok(())
            }
        }
    }
}

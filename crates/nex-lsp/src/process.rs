//! A server's process together with everything it starts.
//!
//! Many servers are not one process: npm's `.cmd` files run node inside
//! cmd.exe, vtsls runs tsserver, biome a daemon. Killing only the process
//! that was started leaves the others running, so on Windows a server lives
//! in a job object (which also ends it when NotepadEX itself dies) and
//! elsewhere in a process group of its own.

use nex_helpers::{Ending, EndingOf, Helper, Kind};
use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};

pub struct Tree {
    child: Child,
    #[cfg(windows)]
    job: Option<job::Job>,
    /// While it is watched for what it uses.
    helper: Option<Helper>,
    ending: Option<EndingOf>,
}

impl Tree {
    pub fn spawn(cmd: &mut Command) -> io::Result<Tree> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let child = cmd.spawn()?;
        yield_to_the_editor(&child);
        #[cfg(windows)]
        let job = job::Job::of(&child);
        Ok(Tree {
            child,
            #[cfg(windows)]
            job,
            helper: None,
            ending: None,
        })
    }

    /// Has it stopped when it uses too much memory, and listed as `name`
    /// in Helper Programs.
    pub fn watch(&mut self, kind: Kind, name: &str, folder: Option<&Path>) {
        let folder = folder.map(Path::to_path_buf);
        let helper = Helper::watch(kind, name, folder, self.child.id());
        self.ending = Some(helper.ending());
        self.helper = Some(helper);
    }

    /// Why it was ended for what it used or by the user, if it was.
    pub fn ending(&self) -> Option<Ending> {
        self.ending.as_ref()?.get()
    }

    /// What it uses, as last measured.
    pub fn usage(&self) -> Option<nex_helpers::Usage> {
        self.helper.as_ref()?.usage()
    }

    /// Ends it for the user, as in Helper Programs.
    pub fn stop(&self, restart: bool) {
        if let Some(h) = &self.helper {
            h.stop(restart);
        }
    }

    pub fn child(&mut self) -> &mut Child {
        &mut self.child
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.helper = None;
        }
        Ok(status)
    }

    /// Ends whatever still runs, and waits for the process itself.
    pub fn kill(&mut self) {
        self.helper = None;
        #[cfg(unix)]
        {
            // The group's number is the process id of its first process.
            // It stays taken while any process of the group is alive.
            if let Ok(group) = libc::pid_t::try_from(self.child.id()) {
                // SAFETY: a plain system call, no memory is involved.
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
        }
        #[cfg(windows)]
        drop(self.job.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Lets the editor go first where a server (which may use every core for
/// seconds) and the window want the same one. What the server starts later
/// is treated the same.
fn yield_to_the_editor(child: &Child) {
    // SAFETY: plain system calls about a process that was not waited for,
    // so its number and its handle are its own.
    #[cfg(unix)]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, child.id() as _, 10);
    }
    #[cfg(windows)]
    unsafe {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{
            SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
        };
        SetPriorityClass(child.as_raw_handle(), BELOW_NORMAL_PRIORITY_CLASS);
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// A job whose processes end when the last handle to it closes.
    pub struct Job(HANDLE);

    // SAFETY: a job handle can be used and closed from any thread.
    unsafe impl Send for Job {}

    impl Job {
        /// Puts `child`, and what it starts from now on, in a job of its own.
        pub fn of(child: &Child) -> Option<Job> {
            // SAFETY: the calls get valid handles and a structure of the
            // size they are told; the job is closed when it is dropped.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let job = Job(handle);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&info).cast(),
                    std::mem::size_of_val(&info) as u32,
                );
                let assigned = AssignProcessToJobObject(handle, child.as_raw_handle());
                (set != 0 && assigned != 0).then_some(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is this job's own and closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Read;
    use std::process::Stdio;

    #[test]
    fn the_editor_goes_first() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "read x; nice"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        // SAFETY: a plain system call.
        let own = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        let mut tree = Tree::spawn(&mut cmd).unwrap();
        drop(tree.child().stdin.take());
        let mut out = String::new();
        let mut pipe = tree.child().stdout.take().unwrap();
        pipe.read_to_string(&mut out).unwrap();
        assert!(out.trim().parse::<i32>().unwrap() > own.min(18), "{out}");
    }

    #[test]
    fn kills_what_the_process_started() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 60 & echo $!; wait"])
            .stdout(Stdio::piped());
        let mut tree = Tree::spawn(&mut cmd).unwrap();
        let mut out = tree.child().stdout.take().unwrap();
        let mut pid = [0; 1];
        out.read_exact(&mut pid).unwrap();
        tree.kill();
        // the pipe closes once the sleep that inherited it is gone too
        let mut rest = String::new();
        out.read_to_string(&mut rest).unwrap();
    }
}

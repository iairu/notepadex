//! Landlock (<https://docs.kernel.org/userspace-api/landlock.html>): a
//! process gives up what is not opened by a rule, for itself and all it
//! starts, without special rights.

use crate::{Access, Rules};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

const VERSION: u32 = 1;
const RULE_PATH_BENEATH: libc::c_int = 1;

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
/// Making, removing and renaming, of every kind (bits 4 to 12).
const CHANGE_DIR: u64 = 0x1ff0;
/// Renaming from one folder to another, from version 2 on. Earlier ones
/// always refuse it.
const REFER: u64 = 1 << 13;
/// From version 3 on.
const TRUNCATE: u64 = 1 << 14;
/// Of the rights, those a rule about a file may have.
const FOR_FILES: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE;

/// From version 6 on: no abstract sockets of, and no signals to, programs
/// outside.
const SCOPES: u64 = 3;

#[repr(C)]
struct RulesetAttr {
    fs: u64,
    net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneathAttr {
    allowed: u64,
    parent: i32,
}

/// Landlock's version here, 0 without it.
fn version() -> i64 {
    static V: OnceLock<i64> = OnceLock::new();
    *V.get_or_init(|| {
        // SAFETY: asks for the version; no memory is involved.
        let v = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<RulesetAttr>(),
                0usize,
                VERSION,
            )
        };
        v.max(0)
    })
}

pub fn support() -> Result<(), String> {
    if version() > 0 {
        Ok(())
    } else {
        Err("This needs Linux 5.13 or later with Landlock turned on.".into())
    }
}

/// The rules as Landlock keeps them.
fn ruleset(rules: &Rules) -> io::Result<OwnedFd> {
    let v = version();
    let mut handled = EXECUTE | WRITE_FILE | READ_FILE | READ_DIR | CHANGE_DIR;
    if v >= 2 {
        handled |= REFER;
    }
    if v >= 3 {
        handled |= TRUNCATE;
    }
    let attr = RulesetAttr {
        fs: handled,
        net: 0,
        scoped: SCOPES,
    };
    let size: usize = match v {
        ..=3 => 8,
        4..=5 => 16,
        _ => 24,
    };
    // SAFETY: the structure is at least `size` bytes; the answer is a new
    // file descriptor (closed when a program starts) or an error.
    let set = unsafe {
        let fd = libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const attr,
            size,
            0u32,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd as i32)
    };
    for (path, access) in rules.openings().into_iter().flat_map(|o| o.trees) {
        // what cannot be opened for a rule stays closed
        let Ok(place) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
            .open(&path)
        else {
            continue;
        };
        let mut allowed = EXECUTE | READ_FILE | READ_DIR;
        if access == Access::Write {
            allowed = handled;
        }
        allowed &= handled;
        if !place.metadata()?.is_dir() {
            allowed &= FOR_FILES;
        }
        let rule = PathBeneathAttr {
            allowed,
            parent: place.as_raw_fd(),
        };
        // SAFETY: both descriptors are open, and the kernel only reads the
        // structure.
        let r = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                set.as_raw_fd(),
                RULE_PATH_BENEATH,
                &raw const rule,
                0u32,
            )
        };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(set)
}

pub fn command(program: &Path, rules: &Rules) -> Result<Command, String> {
    let set = ruleset(rules).map_err(|e| format!("Cannot fence the program in: {e}"))?;
    let mut cmd = Command::new(program);
    // SAFETY: between fork and exec only plain system calls are made.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(libc::SYS_landlock_restrict_self, set.as_raw_fd(), 0u32) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd)
}

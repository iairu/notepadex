//! A seccomp filter (<https://docs.kernel.org/userspace-api/seccomp_filter.html>):
//! a list of the system calls that computing with threads and answering on a
//! pipe need. All others fail as if the user had no right to them, above all
//! those that open files, connect, start programs or look into others.

pub use crate::unix::{start, Process};

use libc::{sock_filter, sock_fprog};
use std::io;

#[cfg(target_arch = "x86_64")]
const ARCH: Option<u32> = Some(0xC000_003E);
#[cfg(target_arch = "aarch64")]
const ARCH: Option<u32> = Some(0xC000_00B7);
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const ARCH: Option<u32> = None;

const ALLOW: u32 = 0x7fff_0000;
const KILL: u32 = 0x8000_0000;
const fn refuse(error: i32) -> u32 {
    0x0005_0000 | error as u32
}

/// Allowed whatever they are given.
const PLAIN: &[libc::c_long] = &[
    // the pipes
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_readv,
    libc::SYS_writev,
    libc::SYS_close,
    libc::SYS_fstat,
    libc::SYS_lseek,
    libc::SYS_ppoll,
    // memory
    libc::SYS_brk,
    libc::SYS_munmap,
    libc::SYS_mremap,
    libc::SYS_madvise,
    // threads
    libc::SYS_futex,
    libc::SYS_membarrier,
    libc::SYS_rseq,
    libc::SYS_sched_getaffinity,
    libc::SYS_sched_yield,
    libc::SYS_set_robust_list,
    libc::SYS_gettid,
    libc::SYS_getpid,
    libc::SYS_exit,
    libc::SYS_exit_group,
    // signals to itself: a stack that overflows
    libc::SYS_rt_sigaction,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigreturn,
    libc::SYS_sigaltstack,
    libc::SYS_restart_syscall,
    // time and chance
    libc::SYS_clock_getres,
    libc::SYS_clock_gettime,
    libc::SYS_clock_nanosleep,
    libc::SYS_gettimeofday,
    libc::SYS_nanosleep,
    libc::SYS_getrandom,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_poll,
];

/// A condition on one argument (its lower half).
#[derive(Clone, Copy)]
enum If {
    Is(u32),
    Has(u32),
    HasNot(u32),
}

/// Allowed when all conditions hold: argument, condition.
fn careful() -> Vec<(libc::c_long, Vec<(u32, If)>)> {
    let exec = If::HasNot(libc::PROT_EXEC as u32);
    vec![
        // memory that holds no new code
        (libc::SYS_mmap, vec![(2, exec)]),
        (libc::SYS_mprotect, vec![(2, exec)]),
        // threads, not processes
        (
            libc::SYS_clone,
            vec![(0, If::Has(libc::CLONE_THREAD as u32))],
        ),
        // ending itself, not others
        (libc::SYS_tgkill, vec![(0, If::Is(std::process::id()))]),
        // names of threads and of memory
        (libc::SYS_prctl, vec![(0, If::Is(libc::PR_SET_NAME as u32))]),
        (libc::SYS_prctl, vec![(0, If::Is(0x5356_4d41))]),
        // whether a file is open
        (libc::SYS_fcntl, vec![(1, If::Is(libc::F_GETFD as u32))]),
        (libc::SYS_fcntl, vec![(1, If::Is(libc::F_GETFL as u32))]),
    ]
}

const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
const EQUAL: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
const ANY_BIT: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
const RETURN: u16 = (libc::BPF_RET | libc::BPF_K) as u16;

fn step(code: u16, k: u32) -> sock_filter {
    sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

/// Goes on when it holds, else skips `over` more steps.
fn unless(code: u16, k: u32, over: usize) -> sock_filter {
    sock_filter {
        code,
        jt: 0,
        jf: over as u8,
        k,
    }
}

fn filter(arch: u32) -> Vec<sock_filter> {
    // where `struct seccomp_data` has the number, the architecture and the
    // lower half of an argument (both architectures are little-endian)
    const NUMBER: u32 = 0;
    const ARCHITECTURE: u32 = 4;
    let argument = |n: u32| 16 + 8 * n;

    let mut f = vec![
        step(LOAD, ARCHITECTURE),
        sock_filter {
            code: EQUAL,
            jt: 1,
            jf: 0,
            k: arch,
        },
        step(RETURN, KILL),
        step(LOAD, NUMBER),
    ];
    for n in PLAIN {
        f.push(unless(EQUAL, *n as u32, 1));
        f.push(step(RETURN, ALLOW));
    }
    // the C library then uses clone, whose flags can be looked at
    f.push(unless(EQUAL, libc::SYS_clone3 as u32, 1));
    f.push(step(RETURN, refuse(libc::ENOSYS)));
    for (n, conditions) in careful() {
        // each condition takes two steps; after them come the answer and
        // the number again
        let all = 2 * conditions.len() + 2;
        f.push(unless(EQUAL, n as u32, all));
        for (i, (arg, condition)) in conditions.iter().enumerate() {
            let over = all - 2 * i - 3;
            f.push(step(LOAD, argument(*arg)));
            f.push(match *condition {
                If::Is(v) => unless(EQUAL, v, over),
                If::Has(v) => unless(ANY_BIT, v, over),
                If::HasNot(v) => sock_filter {
                    code: ANY_BIT,
                    jt: over as u8,
                    jf: 0,
                    k: v,
                },
            });
        }
        f.push(step(RETURN, ALLOW));
        f.push(step(LOAD, NUMBER));
    }
    f.push(step(RETURN, refuse(libc::EPERM)));
    f
}

pub fn shut(memory: u64) -> Result<(), String> {
    let arch = ARCH.ok_or("NotepadEX has no filter for this kind of processor")?;
    crate::unix::close_others();
    crate::unix::limit(memory);
    let mut steps = filter(arch);
    let program = sock_fprog {
        len: steps.len() as u16,
        filter: steps.as_mut_ptr(),
    };
    const SECCOMP_SET_MODE_FILTER: libc::c_uint = 1;
    // for all threads there are
    const SECCOMP_FILTER_FLAG_TSYNC: libc::c_ulong = 1;
    // SAFETY: plain system calls; the kernel copies the program.
    let done = unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            -1
        } else {
            libc::syscall(
                libc::SYS_seccomp,
                SECCOMP_SET_MODE_FILTER,
                SECCOMP_FILTER_FLAG_TSYNC,
                &raw const program,
            )
        }
    };
    match done {
        0 => Ok(()),
        -1 => Err(format!(
            "Linux refused the filter: {}",
            io::Error::last_os_error()
        )),
        // the number of a thread that has a filter of its own
        _ => Err("Linux refused the filter for a thread".into()),
    }
}

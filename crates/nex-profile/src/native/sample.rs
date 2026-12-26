//! macOS: the text of the system's `sample`.

use super::symbols::tidy_name;
use crate::profile::{Clock, Raw, RawFrame};

/// The milliseconds between two looks.
pub const EVERY: u32 = 1;

/// System calls that wait: a thread in one of them does nothing.
const WAITS: &[&str] = &[
    "__psynch_cvwait",
    "__psynch_mutexwait",
    "__semwait_signal",
    "__workq_kernreturn",
    "__ulock_wait",
    "__ulock_wait2",
    "__select",
    "__wait4",
    "__accept",
    "__recvfrom",
    "kevent",
    "kevent64",
    "mach_msg_trap",
    "mach_msg2_trap",
    "poll",
    "read",
    "semaphore_wait_trap",
    "swtch_pri",
];

/// `slow  (in app) + 40,52  [0x100003f38,0x...]  a.c:5`
fn frame(text: &str) -> RawFrame {
    let (name, rest) = text.split_once("  (in ").unwrap_or((text, ""));
    let place = rest
        .rsplit_once("]  ")
        .and_then(|(_, p)| p.rsplit_once(':'));
    let (file, line) = match place {
        Some((f, l)) => (f.trim().to_string(), l.trim().parse().unwrap_or(0)),
        None => (String::new(), 0),
    };
    RawFrame {
        name: tidy_name(name.trim()),
        file,
        line,
        start: 0,
    }
}

/// Reads the call graph: each call is further to the right than the one
/// it is in, after a number of samples.
pub fn read(text: &str) -> Raw {
    let mut raw = Raw::new(Clock::Cpu);
    let mut above: Vec<(usize, u64, RawFrame)> = Vec::new();
    let calls = text.lines().skip_while(|l| !l.starts_with("Call graph:"));
    // a line's own samples are those its calls do not have
    let mut rows: Vec<(usize, u64, RawFrame)> = Vec::new();
    for line in calls.skip(1) {
        if line.trim().is_empty() || !line.starts_with(' ') {
            break;
        }
        let Some(at) = line.find(|c: char| c.is_ascii_digit()) else {
            continue;
        };
        let Some((n, name)) = line[at..].split_once(' ') else {
            continue;
        };
        rows.push((at, n.parse().unwrap_or(0), frame(name)));
    }
    for (i, (at, n, f)) in rows.iter().enumerate() {
        above.retain(|(a, ..)| a < at);
        above.push((*at, *n, f.clone()));
        let inside = rows[i + 1..].iter().take_while(|r| r.0 > *at);
        let next = inside.clone().map(|r| r.0).min();
        let called: u64 = inside.filter(|r| Some(r.0) == next).map(|r| r.1).sum();
        let own = n.saturating_sub(called);
        if own == 0 || WAITS.contains(&f.name.as_str()) {
            continue;
        }
        // the first is the thread
        let stack: Vec<u32> = above[1..]
            .iter()
            .map(|(.., f)| raw.frame(f.clone()))
            .collect();
        raw.add(stack, own as f64 * f64::from(EVERY) / 1000.0, own);
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_graph() {
        let text = "\
Analysis of sampling app (pid 7) every 1 millisecond
Call graph:
    100 Thread_1   DispatchQueue_1: com.apple.main-thread  (serial)
    + 100 start  (in dyld) + 1903  [0x18]
    +   100 main  (in app) + 24  [0x100003f38]  a.c:12
    +     60 slow  (in app) + 40,52  [0x1,0x2]  a.c:5
    +     ! 20 sin  (in libsystem_m.dylib) + 4  [0x3]
    +     30 slow  (in app) + 60  [0x4]  a.c:6
    50 Thread_2
      50 __psynch_cvwait  (in libsystem_kernel.dylib) + 8  [0x5]

Total number in stack (recursive counted multiple, when >=5):
";
        let raw = read(text);
        let mut own: Vec<(String, u32, u64)> = raw
            .stacks
            .iter()
            .map(|(s, w)| {
                let f = &raw.frames[*s.last().unwrap() as usize];
                (f.name.clone(), f.line, (w * 1000.0).round() as u64)
            })
            .collect();
        own.sort();
        let want = [
            ("main", 12, 10),
            ("sin", 0, 20),
            ("slow", 5, 40),
            ("slow", 6, 30),
        ];
        let want: Vec<_> = want
            .iter()
            .map(|(n, l, w)| (n.to_string(), *l, *w))
            .collect();
        assert_eq!(own, want);
        assert_eq!(raw.samples, 100);
    }
}

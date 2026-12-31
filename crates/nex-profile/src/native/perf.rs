//! Linux: `perf record`, and the text of `perf script`.

use super::symbols::{self, At, Kind};
use crate::profile::{Clock, Raw, RawFrame};
use std::collections::HashMap;
use std::path::PathBuf;

/// How `perf` looks at a program: its processor time, so that it works in
/// virtual machines too, with a part of the stack, as few programs keep
/// frame pointers.
pub const RECORD: &[&str] = &[
    "record",
    "--quiet",
    "-F",
    "499",
    "-e",
    "cpu-clock:u",
    "--call-graph",
    "dwarf,16384",
    // without the kernel's part of the stack, which newer versions ask for and
    // the system refuses (kernel.perf_event_paranoid=2)
    "--user-callchains",
    "-o",
];

/// What [`read`] takes: followed by the name of the file.
pub const SCRIPT: &[&str] = &[
    "script",
    "--show-mmap-events",
    "--no-inline",
    "-F",
    "comm,pid,tid,time,period,ip,sym,symoff,dso",
    "-i",
];

/// A part of a file in a process's memory.
struct Mapped {
    start: u64,
    end: u64,
    offset: u64,
    program: usize,
}

/// `[0x55d0(0x1000) @ 0x1000 fe:00 7 0]: r-xp /p/a` of an event.
fn mapped(line: &str, programs: &mut Vec<PathBuf>) -> Option<(u32, Mapped)> {
    let (_, rest) = line.split_once("PERF_RECORD_MMAP")?;
    let (head, rest) = rest.split_once(": [")?;
    let pid = head
        .split_once(' ')?
        .1
        .split('/')
        .next()?
        .trim()
        .parse()
        .ok()?;
    let (range, rest) = rest.split_once("]: ")?;
    let (_, path) = rest.split_once(' ')?;
    if !path.starts_with('/') || path.starts_with("//") {
        return None;
    }
    let hex = |s: &str| u64::from_str_radix(s.strip_prefix("0x").unwrap_or(s), 16).ok();
    let (start, rest) = range.split_once('(')?;
    let (size, rest) = rest.split_once(") @ ")?;
    let start = hex(start)?;
    let path = PathBuf::from(path);
    let program = programs.iter().position(|p| *p == path).unwrap_or_else(|| {
        programs.push(path);
        programs.len() - 1
    });
    let map = Mapped {
        start,
        end: start.checked_add(hex(size)?)?,
        offset: hex(rest.split(' ').next()?)?,
        program,
    };
    Some((pid, map))
}

/// Reads what `perf script` prints. Tools ([`super::is_tool`]) are left
/// out.
pub fn read(text: &str) -> Raw {
    let mut programs: Vec<PathBuf> = Vec::new();
    let mut maps: HashMap<u32, Vec<Mapped>> = HashMap::new();
    let mut names: HashMap<At, String> = HashMap::new();
    let mut plain = Raw::new(Clock::Cpu);
    let mut stacks: Vec<(Vec<Option<At>>, f64, u64)> = Vec::new();
    // the sample being read: its process, seconds, and calls (the
    // innermost first)
    let mut sample: Option<(u32, f64)> = None;
    let mut calls: Vec<(u64, String, String)> = Vec::new();
    let mut has_maps = false;
    // what each process runs: a thread may have any name
    let mut runs: HashMap<u32, String> = HashMap::new();
    for line in text.lines().chain([""]) {
        if line.trim().is_empty() {
            if let Some((pid, seconds)) = sample.take() {
                let calls = std::mem::take(&mut calls);
                if has_maps {
                    let own = maps.get(&pid);
                    let stack = calls.iter().enumerate().rev().map(|(i, (ip, name, dso))| {
                        // a caller goes on after its call
                        let ip = ip.saturating_sub((i > 0) as u64);
                        let inside = |m: &&Mapped| (m.start..m.end).contains(&ip);
                        // the last one that was put there; a process that
                        // was forked has its parent's
                        let map = own.and_then(|m| m.iter().rev().find(inside)).or_else(|| {
                            let all = maps.values().flatten();
                            all.filter(inside)
                                .find(|m| programs[m.program].as_os_str() == dso.as_str())
                        })?;
                        let at = (map.program, ip - map.start + map.offset);
                        if name != "[unknown]" {
                            names.entry(at).or_insert_with(|| name.clone());
                        }
                        Some(at)
                    });
                    stacks.push((stack.collect(), seconds, 1));
                } else {
                    let stack = calls.iter().rev().map(|(_, name, dso)| {
                        let name = match name.as_str() {
                            "[unknown]" => format!("({})", dso.rsplit('/').next().unwrap_or("")),
                            n => n.to_string(),
                        };
                        plain.frame(RawFrame {
                            name,
                            ..Default::default()
                        })
                    });
                    let stack = stack.collect();
                    plain.add(stack, seconds, 1);
                }
            }
            continue;
        }
        if line.contains("PERF_RECORD_") {
            if let Some((pid, map)) = mapped(line, &mut programs) {
                has_maps = true;
                let thread = format!(" {pid}/{pid} ");
                let leader = line.split_once(&thread).map(|(comm, _)| comm.trim());
                let file = programs[map.program].file_name().unwrap_or_default();
                let file = file.to_string_lossy();
                if let Some(comm) = leader.filter(|c| !c.is_empty()) {
                    // (15 letters of a program's name are kept)
                    if file.starts_with(comm) {
                        runs.insert(pid, file.into_owned());
                    } else {
                        runs.entry(pid).or_insert_with(|| comm.to_string());
                    }
                }
                maps.entry(pid).or_default().push(map);
            }
            continue;
        }
        if line.starts_with([' ', '\t']) && sample.is_some() {
            // `ip name+0x2a (/p/a)`
            let Some((ip, rest)) = line.trim().split_once(' ') else {
                continue;
            };
            let Ok(ip) = u64::from_str_radix(ip, 16) else {
                continue;
            };
            let (name, dso) = rest.rsplit_once(" (").unwrap_or((rest, ""));
            let name = match name.rsplit_once("+0x") {
                Some((n, _)) => n,
                None => name,
            };
            let name = symbols::tidy_name(name.trim());
            calls.push((ip, name, dso.trim_end_matches(')').to_string()));
            continue;
        }
        // `comm  pid/tid  149.617690:    2004008 cpu-clock:u:`
        sample = None;
        calls.clear();
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(time) = words.iter().rposition(|w| {
            w.strip_suffix(':')
                .is_some_and(|w| w.contains('.') && w.parse::<f64>().is_ok())
        }) else {
            continue;
        };
        let thread = words[..time]
            .iter()
            .rposition(|w| w.split('/').all(|n| n.parse::<u32>().is_ok()));
        let Some(thread) = thread else { continue };
        let pid: Option<u32> = words[thread].split('/').next().and_then(|p| p.parse().ok());
        let comm = words[..thread].join(" ");
        let of = pid.and_then(|p| runs.get(&p)).unwrap_or(&comm);
        if super::is_tool(of) {
            continue;
        }
        // nanoseconds, for the clocks; cycles are taken for a sample each
        let period = words.get(time + 1).and_then(|p| p.parse::<f64>().ok());
        let clock = !line.contains("cycles");
        let seconds = match period {
            Some(p) if clock => p / 1e9,
            _ => 0.001,
        };
        sample = pid.map(|p| (p, seconds));
    }
    if !has_maps {
        return plain;
    }
    let mut raw = Raw::new(Clock::Cpu);
    symbols::resolve(&mut raw, &programs, Kind::File, &stacks, &names);
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_of_perf_script() {
        let text = "\
my app 7/8   149.617690:    2000000 cpu-clock:u:
\t    7f5fe3c8b827 __sin_fma+0x557 (/usr/lib/libm.so.6)
\t    556945d04193 app::slow::h0123456789abcdef+0x2a (/p/a)
\t    556945d041d0 main+0x11 (/p/a)

rustc 9/9   149.7:    2000000 cpu-clock:u:
\t    7f5fe3c8b827 x (/p/rustc)

";
        let raw = read(text);
        assert_eq!(raw.stacks.len(), 1);
        let (stack, seconds) = raw.stacks.iter().next().unwrap();
        let names: Vec<&str> = stack
            .iter()
            .map(|i| raw.frames[*i as usize].name.as_str())
            .collect();
        assert_eq!(names, ["main", "app::slow", "__sin_fma"]);
        assert_eq!((*seconds, raw.samples), (0.002, 1));
    }

    #[test]
    fn where_files_are_in_memory() {
        let mut programs = Vec::new();
        let line = "a 26695/26695 149.615218: PERF_RECORD_MMAP2 26695/26695: [0x556945d04000(0x1000) @ 0x1000 fe:00 707193 3528838295]: r-xp /tmp/p/c a/a";
        let (pid, m) = mapped(line, &mut programs).unwrap();
        assert_eq!(
            (pid, m.start, m.end, m.offset),
            (26695, 0x556945d04000, 0x556945d05000, 0x1000)
        );
        assert_eq!(programs, [PathBuf::from("/tmp/p/c a/a")]);
        assert!(mapped(
            "a 1/1 1.0: PERF_RECORD_MMAP2 1/1: [0x7(0x2) @ 0 0:0 0 0]: r-xp [vdso]",
            &mut programs
        )
        .is_none());
    }
}

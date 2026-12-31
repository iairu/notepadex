//! Recording a program and what it starts.

use crate::native;
use crate::profile::Raw;
use crate::read;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Something the system needs first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub text: String,
    /// A command that helps.
    pub command: Option<String>,
}

/// The variables, and what belongs between two values of one.
const SETS: &[(&str, char)] = &[
    ("NODE_OPTIONS", ' '),
    ("RUBYOPT", ' '),
    ("JAVA_TOOL_OPTIONS", ' '),
    ("GRADLE_OPTS", ' '),
    ("PYTHONPATH", if cfg!(windows) { ';' } else { ':' }),
];

/// A recording: its folder is removed with it.
pub struct Recording {
    dir: PathBuf,
    /// Compiled programs are recorded too.
    native: bool,
    /// How many commands `perf` was put before.
    wrapped: Cell<usize>,
    #[cfg(any(windows, target_os = "macos"))]
    watches: Vec<outside::Watch>,
}

/// Whether a command line only runs programs that are recorded from the
/// inside, so that what the system needs for others is not asked for.
pub fn is_inside(line: &str) -> bool {
    const RUNTIMES: &[&str] = &[
        "node", "npm", "npx", "pnpm", "yarn", "vitest", "jest", "tsx", "ts-node", "python",
        "python3", "py", "pytest", "uv", "poetry", "ruby", "rspec", "rake", "bundle", "rails",
        "java", "mvn", "mvnw", "gradle", "gradlew", "kotlin",
    ];
    let line = line.trim().trim_start_matches("& ");
    let first = match line.strip_prefix(['"', '\'']) {
        Some(rest) => rest.split(['"', '\'']).next(),
        None => line.split_whitespace().next(),
    };
    let name = first.unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("");
    let name = name.to_ascii_lowercase();
    let name = [".exe", ".cmd", ".bat"]
        .iter()
        .find_map(|e| name.strip_suffix(e))
        .unwrap_or(&name);
    // python3.13
    RUNTIMES.contains(&name) || name.starts_with("python3.")
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Has Cargo keep frame pointers, where `perf` needs them. Since version 7 it
/// mostly comes without libunwind, and what it has instead (libdw) looks at the
/// wrong place in programs that LLD linked, as Rust does: it leaves out all
/// callers without a frame pointer. (Flags that a project has for itself go
/// before this variable.)
const FRAME_POINTERS: &str = "perf version --build-options 2>&1 | grep -q 'libunwind: *\\[ on' || \
     export CARGO_BUILD_RUSTFLAGS=\"$CARGO_BUILD_RUSTFLAGS -Cforce-frame-pointers=yes\"";

impl Recording {
    /// `native`: compiled programs are recorded too, which needs a tool on
    /// Linux.
    pub fn new(native: bool) -> Result<Recording, Missing> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        if native {
            can_record()?;
        }
        let failed = |e: std::io::Error| Missing {
            text: format!("The recording could not start: {e}"),
            command: None,
        };
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("notepadex-profile-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        // what is in it runs in other programs: nobody else may have made it
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(failed)?;
        }
        make_dir(&dir).map_err(failed)?;
        let recording = Recording {
            dir,
            native,
            wrapped: Cell::new(0),
            #[cfg(any(windows, target_os = "macos"))]
            watches: Vec::new(),
        };
        let write = |name: &str, text: &str| std::fs::write(recording.dir.join(name), text);
        std::fs::create_dir(recording.dir.join("python"))
            .and_then(|()| {
                write(
                    "python/sitecustomize.py",
                    include_str!("agents/sitecustomize.py"),
                )
            })
            .and_then(|()| write("profile.cjs", include_str!("agents/profile.cjs")))
            .and_then(|()| write("profile.rb", include_str!("agents/profile.rb")))
            .map_err(failed)?;
        Ok(recording)
    }

    /// Adds the variables that have runtimes record themselves to `env`,
    /// in front of what they are there or in this program.
    pub fn env(&self, env: &mut Vec<(String, String)>) {
        // these take options apart at spaces, and `\` is special to Node.js
        let slashes = |p: PathBuf| p.display().to_string().replace('\\', "/");
        let dir = slashes(self.dir.clone());
        let ours = [
            format!("--require \"{dir}/profile.cjs\""),
            ruby_option(&dir),
            // (a file for each process)
            format!("-XX:StartFlightRecording=filename=\"{dir}/java-%p.jfr\",settings=profile"),
            // its daemon would go on recording after this
            "-Dorg.gradle.daemon=false".to_string(),
            self.dir.join("python").display().to_string(),
        ];
        for ((name, between), ours) in SETS.iter().zip(ours) {
            let same = |k: &str| k == *name || cfg!(windows) && k.eq_ignore_ascii_case(name);
            let at = env.iter().rposition(|(k, _)| same(k));
            let old = match at {
                Some(i) => env.remove(i).1,
                None => std::env::var(name).unwrap_or_default(),
            };
            let value = match old.is_empty() || ours.is_empty() {
                true => format!("{ours}{old}"),
                false => format!("{ours}{between}{old}"),
            };
            if !value.is_empty() {
                env.push((name.to_string(), value));
            }
        }
        env.push((
            "NOTEPADEX_PROFILE_DIR".into(),
            self.dir.display().to_string(),
        ));
        // the lines of optimised Rust; Ruby lets another thread look
        // every 10 ms, not every 100
        for (k, v) in [
            ("CARGO_PROFILE_RELEASE_DEBUG", "line-tables-only"),
            ("CARGO_PROFILE_BENCH_DEBUG", "line-tables-only"),
            ("RUBY_THREAD_TIMESLICE", "10"),
        ] {
            if self.native || k.starts_with("RUBY") {
                env.push((k.into(), v.into()));
            }
        }
    }

    /// Puts the profiler of the system in front of `argv`, where it has one
    /// that starts programs. `words` are the command itself, when `argv`
    /// has a shell run it: what Cargo has to build is built before, as
    /// everything a compiler does would be recorded too.
    pub fn wrap(&self, argv: &mut Vec<String>, words: &[String]) {
        if !self.native || !cfg!(target_os = "linux") {
            return;
        }
        let n = self.wrapped.replace(self.wrapped.get() + 1);
        let mut all: Vec<String> = Vec::new();
        if let Some(build) = build_first(words) {
            let build: Vec<String> = build.iter().map(|w| quote(w)).collect();
            all.extend(["/bin/sh".into(), "-c".into()]);
            all.push(format!(
                "{FRAME_POINTERS}; {} && exec \"$@\"",
                build.join(" ")
            ));
            all.push("sh".into());
        }
        all.push("perf".into());
        all.extend(native::perf::RECORD.iter().map(|a| a.to_string()));
        all.push(
            self.dir
                .join(format!("perf-{n}.data"))
                .display()
                .to_string(),
        );
        all.push("--".into());
        all.append(argv);
        *argv = all;
    }

    /// Whether [`Recording::stop`] ends what it is recording.
    pub fn stops(&self) -> bool {
        self.native && cfg!(target_os = "linux")
    }

    /// Has the profiler end the command it started, `pid`, and write what
    /// it has.
    pub fn stop(&self, pid: u32) {
        let _ = Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .status();
    }

    /// Looks at process `pid` and those it starts, until they end. For the
    /// systems where [`Recording::wrap`] does nothing.
    pub fn attach(&mut self, pid: u32) {
        #[cfg(any(windows, target_os = "macos"))]
        if self.native {
            self.watches.push(outside::Watch::start(pid, &self.dir));
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = pid;
    }

    /// Reads what was recorded, once the program has ended.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    pub fn finish(mut self) -> Result<Raw, String> {
        let mut raw = Raw::default();
        let mut problems = Vec::new();
        #[cfg(any(windows, target_os = "macos"))]
        for w in std::mem::take(&mut self.watches) {
            match w.finish() {
                Ok(r) => raw.merge(r),
                Err(e) => problems.push(e),
            }
        }
        let entries = std::fs::read_dir(&self.dir).map_err(|e| e.to_string())?;
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        let mut tools = Raw::default();
        for path in files {
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let text = || std::fs::read_to_string(&path).map_err(|e| e.to_string());
            let read = match extension {
                "cpuprofile" => text().and_then(|t| read::cpuprofile(&t)),
                "nexprof" => text().and_then(|t| crate::own::read(&t)),
                "pprof" => std::fs::read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| read::pprof(&b)),
                "jfr" => jfr_text(&path).map(|t| {
                    let raw = read::jfr(&t);
                    if read::is_java_tool(&t) {
                        tools.merge(raw);
                        return Raw::default();
                    }
                    raw
                }),
                "data" => perf_text(&path).map(|t| native::perf::read(&t)),
                _ => continue,
            };
            match read {
                Ok(r) if !r.is_empty() => raw.merge(r),
                Ok(_) => {}
                Err(e) => problems.push(e),
            }
        }
        if raw.is_empty() {
            raw = tools;
        }
        match problems.into_iter().next() {
            Some(p) if raw.is_empty() => Err(p),
            _ => Ok(raw),
        }
    }

    /// Where a tool can write a profile of Go: read by [`Recording::finish`].
    pub fn go_profile(&self, n: usize) -> PathBuf {
        self.dir.join(format!("go-{n}.pprof"))
    }

    /// A file for what a tool leaves behind.
    pub fn scratch(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Makes a folder that only this user can use (as the temporary folder of
/// Windows is).
fn make_dir(dir: &Path) -> std::io::Result<()> {
    let make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let make = {
        let mut make = make;
        std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
        make
    };
    make.create(dir)
}

/// `-r` takes a path up to the next space, whatever is around it.
fn ruby_option(dir: &str) -> String {
    match dir.contains(' ') {
        true => String::new(),
        false => format!("-r{dir}/profile.rb"),
    }
}

fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The command that builds what a command of Cargo runs.
fn build_first(words: &[String]) -> Option<Vec<String>> {
    // options whose value is the next word
    const VALUES: &[&str] = &[
        "-p",
        "--package",
        "--bin",
        "--example",
        "--test",
        "--bench",
        "--exclude",
        "-F",
        "--features",
        "--profile",
        "--target",
        "--target-dir",
        "--manifest-path",
        "--color",
        "-j",
        "--jobs",
        "--config",
        "-Z",
        "--message-format",
    ];
    let (cargo, rest) = words.split_first()?;
    let name = cargo.rsplit('/').next()?;
    let (verb, rest) = rest.split_first()?;
    if name != "cargo" {
        return None;
    }
    let mut out = vec![cargo.clone()];
    match verb.as_str() {
        "run" | "r" => out.push("build".into()),
        "test" | "t" | "bench" => out.extend([verb.clone(), "--no-run".into()]),
        _ => return None,
    }
    let mut rest = rest.iter();
    while let Some(w) = rest.next() {
        // what comes now is for the program, or the name of a test
        if w == "--" || !w.starts_with('-') {
            break;
        }
        out.push(w.clone());
        if VALUES.contains(&w.as_str()) {
            out.extend(rest.next().cloned());
        }
    }
    Some(out)
}

/// The tool of the JDK beside the Java that ran.
fn jfr_text(path: &Path) -> Result<String, String> {
    let home = std::env::var_os("JAVA_HOME").map(|h| Path::new(&h).join("bin").join("jfr"));
    let program = home.filter(|p| p.is_file() || p.with_extension("exe").is_file());
    let mut c = Command::new(program.unwrap_or_else(|| "jfr".into()));
    c.args([
        "print",
        "--stack-depth",
        "128",
        "--events",
        "jdk.ExecutionSample",
    ]);
    c.arg(path).env_remove("JAVA_TOOL_OPTIONS");
    output(c, "Java's jfr")
}

fn perf_text(path: &Path) -> Result<String, String> {
    let mut c = Command::new("perf");
    c.args(native::perf::SCRIPT).arg(path);
    output(c, "perf")
}

fn output(mut c: Command, name: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        c.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let out = c
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{name} could not start: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() && text.is_empty() {
        let said = String::from_utf8_lossy(&out.stderr);
        let said = said
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no reason");
        return Err(format!("{name}: {said}"));
    }
    Ok(text)
}

/// Whether compiled programs can be recorded here.
fn can_record() -> Result<(), Missing> {
    if !cfg!(target_os = "linux") {
        return Ok(());
    }
    if which("perf").is_none() {
        let system = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let command = if system.contains("ID=ubuntu") {
            "sudo apt install linux-tools-generic"
        } else if which("apt").is_some() {
            "sudo apt install linux-perf"
        } else if which("dnf").is_some() {
            "sudo dnf install perf"
        } else if which("pacman").is_some() {
            "sudo pacman -S perf"
        } else if which("zypper").is_some() {
            "sudo zypper install perf"
        } else {
            ""
        };
        return Err(Missing {
            text: "Compiled programs are recorded with perf, which is not installed.".into(),
            command: (!command.is_empty()).then(|| command.to_string()),
        });
    }
    let level = std::fs::read_to_string("/proc/sys/kernel/perf_event_paranoid").unwrap_or_default();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let root = status.lines().any(|l| l.starts_with("Uid:\t0\t"));
    if level.trim().parse::<i32>().is_ok_and(|l| l > 2) && !root {
        return Err(Missing {
            text: "This system does not let perf look at your own programs until it is allowed, once after each start.".into(),
            command: Some("sudo sysctl kernel.perf_event_paranoid=2".into()),
        });
    }
    Ok(())
}

/// The systems whose programs are looked at from another thread.
#[cfg(any(windows, target_os = "macos"))]
mod outside {
    use crate::Raw;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;

    pub struct Watch {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<Result<Raw, String>>>,
    }

    impl Watch {
        pub fn start(pid: u32, dir: &Path) -> Watch {
            let stop = Arc::new(AtomicBool::new(false));
            let (over, dir) = (stop.clone(), dir.to_path_buf());
            let thread = std::thread::spawn(move || watch(pid, &dir, &over));
            Watch {
                stop,
                thread: Some(thread),
            }
        }

        pub fn finish(mut self) -> Result<Raw, String> {
            self.stop.store(true, Ordering::Relaxed);
            let thread = self.thread.take().ok_or("nothing was recorded")?;
            thread.join().map_err(|_| "the profiler failed")?
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    #[cfg(windows)]
    fn watch(pid: u32, _dir: &Path, stop: &AtomicBool) -> Result<Raw, String> {
        crate::native::windows::watch(pid, stop)
    }

    /// Has `sample` look at each process that is no tool.
    #[cfg(target_os = "macos")]
    fn watch(pid: u32, dir: &Path, stop: &AtomicBool) -> Result<Raw, String> {
        use crate::native::{is_tool, sample};
        use std::process::{Child, Command, Stdio};
        let mut looking: Vec<(u32, Child)> = Vec::new();
        let file = |pid: u32| dir.join(format!("sample-{pid}.txt"));
        while !stop.load(Ordering::Relaxed) {
            let list = Command::new("ps")
                .args(["-axo", "pid=,ppid=,comm="])
                .output();
            let list = list.map_err(|e| e.to_string())?;
            let list = String::from_utf8_lossy(&list.stdout).into_owned();
            let all: Vec<(u32, u32, &str)> = list
                .lines()
                .filter_map(|l| {
                    let (own, rest) = l.trim().split_once(' ')?;
                    let (parent, name) = rest.trim().split_once(' ')?;
                    Some((own.parse().ok()?, parent.trim().parse().ok()?, name.trim()))
                })
                .collect();
            let mut known = vec![pid];
            let mut i = 0;
            while i < known.len() {
                let of = known[i];
                known.extend(all.iter().filter(|p| p.1 == of).map(|p| p.0));
                i += 1;
            }
            for (p, _, name) in all.iter().filter(|p| known.contains(&p.0)) {
                if is_tool(name) || looking.iter().any(|l| l.0 == *p) {
                    continue;
                }
                let child = Command::new("/usr/bin/sample")
                    .args([
                        &p.to_string(),
                        "36000",
                        &sample::EVERY.to_string(),
                        "-mayDie",
                        "-file",
                    ])
                    .arg(file(*p))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| format!("sample could not start: {e}"))?;
                looking.push((*p, child));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut raw = Raw::default();
        for (p, mut child) in looking {
            // it ends with its program; what goes on without the command
            // is not waited for
            for i in 0..100 {
                if !matches!(child.try_wait(), Ok(None)) {
                    break;
                }
                if i == 20 {
                    let id = child.id().to_string();
                    let _ = Command::new("kill").args(["-INT", &id]).status();
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
            let text = std::fs::read(file(p)).unwrap_or_default();
            raw.merge(sample::read(&String::from_utf8_lossy(&text)));
        }
        Ok(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_needs_no_other_profiler() {
        for l in [
            "npm run build",
            "/usr/bin/python3.13 a.py",
            "\"C:\\Py\\python.exe\" a.py",
            "& 'C:\\node.exe' x",
            "gradlew.bat test",
        ] {
            assert!(is_inside(l), "{l}");
        }
        for l in ["cargo test", "./a.out", "go run .", ""] {
            assert!(!is_inside(l), "{l}");
        }
    }

    #[test]
    fn cargo_builds_before_it_is_recorded() {
        let build = |line: &str| {
            let words: Vec<String> = line.split(' ').map(str::to_string).collect();
            build_first(&words).map(|w| w.join(" "))
        };
        let is = |line: &str, want: &str| assert_eq!(build(line).as_deref(), Some(want));
        is(
            "cargo run -p a --release -- -p x",
            "cargo build -p a --release",
        );
        is("cargo run --bin a b --c", "cargo build --bin a");
        is(
            "/x/cargo test --lib some::test",
            "/x/cargo test --no-run --lib",
        );
        assert_eq!(build("cargo clean"), None);
        assert_eq!(build("go run ."), None);
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn variables_go_before_those_there() {
        let r = Recording::new(false).unwrap();
        let mut env = vec![
            ("PYTHONPATH".to_string(), "/p".to_string()),
            ("X".to_string(), "1".to_string()),
        ];
        r.env(&mut env);
        let python: Vec<&String> = env
            .iter()
            .filter(|(k, _)| k == "PYTHONPATH")
            .map(|(_, v)| v)
            .collect();
        assert_eq!(python.len(), 1);
        let parts: Vec<PathBuf> = std::env::split_paths(python[0]).collect();
        assert_eq!(parts, [r.dir.join("python"), PathBuf::from("/p")]);
        assert!(env
            .iter()
            .any(|(k, v)| k == "NODE_OPTIONS" && v.starts_with("--require ")));
        let dir = r.dir.clone();
        assert!(dir.join("python/sitecustomize.py").is_file());
        drop(r);
        assert!(!dir.exists());
    }
}

//! Records small programs with each profiler that is there. What is not
//! installed is left out, and says so.

use nex_profile::{Profile, Recording};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Records a program in `dir`; None when it cannot be done here.
fn record(dir: &Path, native: bool, argv: &[&str]) -> Option<Profile> {
    let mut recording = match Recording::new(native) {
        Ok(r) => r,
        Err(m) => {
            println!("left out: {}", m.text);
            return None;
        }
    };
    let mut argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    let mut env = Vec::new();
    recording.env(&mut env);
    let words = argv.clone();
    recording.wrap(&mut argv, &words);
    let started = Command::new(&argv[0])
        .args(&argv[1..])
        .envs(env)
        .current_dir(dir)
        .spawn();
    let Ok(mut child) = started else {
        println!("left out: {} is not installed", argv[0]);
        return None;
    };
    recording.attach(child.id());
    assert!(child.wait().unwrap().success());
    Some(Profile::new(&recording.finish().unwrap(), dir))
}

/// A folder with a program in it.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, text: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("nex-profile-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // (/tmp is a link on macOS)
        let dir = match cfg!(windows) {
            true => dir,
            false => dir.canonicalize().unwrap(),
        };
        std::fs::write(dir.join(name), text).unwrap();
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The slowest line is `line`, in the function `name`.
#[track_caller]
fn is_slowest(p: &Profile, name: &str, line: usize) {
    let slow = p.slowest_lines();
    let (_, l, t) = slow.first().expect("no line of the program");
    assert_eq!(l + 1, line, "{slow:?}");
    assert!(t.own > p.seconds * 0.4, "{t:?} of {}", p.seconds);
    let f = p.funcs.iter().find(|f| f.name == name);
    let f = f.unwrap_or_else(|| panic!("no {name} in {:?}", p.funcs));
    assert!(f.mine && f.time.total > p.seconds * 0.4, "{f:?}");
    assert!(p.mine.is_some());
}

#[test]
fn python() {
    let text = "import math\n\ndef slow(n):\n    return sum([math.sqrt(i) for i in range(n)])\n\nfor _ in range(6):\n    slow(700_000)\n";
    let dir = Folder::new("a.py", text);
    let program = if cfg!(windows) { "python" } else { "python3" };
    if let Some(p) = record(&dir.0, false, &[program, "a.py"]) {
        is_slowest(&p, "slow", 4);
    }
}

/// The user's own `sitecustomize` runs too, and programs can import it.
#[test]
fn python_with_a_sitecustomize_of_its_own() {
    let text = "import sitecustomize\nassert sitecustomize.VALUE == 7\n";
    let dir = Folder::new("b.py", text);
    std::fs::write(dir.0.join("sitecustomize.py"), "VALUE = 7\n").unwrap();
    let mut recording = Recording::new(false).unwrap();
    let own = dir.0.display().to_string();
    let mut env = vec![("PYTHONPATH".to_string(), own)];
    recording.env(&mut env);
    let program = if cfg!(windows) { "python" } else { "python3" };
    let mut command = Command::new(program);
    let ran = command.arg("b.py").envs(env).current_dir(&dir.0).status();
    match ran {
        Ok(status) => assert!(status.success()),
        Err(_) => println!("left out: {program} is not installed"),
    }
}

#[test]
fn javascript() {
    let text = "function slow(n) {\n  let s = 0;\n  for (let i = 0; i < n; i++) {\n    s += Math.sqrt(i) * Math.sin(i);\n  }\n  return s;\n}\nfor (let i = 0; i < 10; i++) slow(2e6);\n";
    let dir = Folder::new("a.js", text);
    if let Some(p) = record(&dir.0, false, &["node", "a.js"]) {
        is_slowest(&p, "slow", 4);
    }
}

/// The program that [`compiled`] records: this one, asked to do nothing
/// else.
#[test]
#[ignore = "run by the test beside it"]
fn busy() {
    let started = std::time::Instant::now();
    let mut s = 0.0;
    while started.elapsed().as_millis() < 800 {
        s += work(100_000);
    }
    assert!(s != 0.0);
}

#[inline(never)]
fn work(n: u64) -> f64 {
    let mut s = 0.0;
    for i in 0..n {
        s += (i as f64).sqrt(); // here
    }
    std::hint::black_box(s)
}

#[test]
fn compiled() {
    let program = std::env::current_exe().unwrap().display().to_string();
    // the workspace: the names of files in this program start there
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let argv = [program.as_str(), "--ignored", "--exact", "busy"];
    let Some(p) = record(root, true, &argv) else {
        return;
    };
    let of = |f: &&nex_profile::Func| f.name.ends_with("work");
    let f = p.funcs.iter().find(of);
    let f = f.unwrap_or_else(|| panic!("no `work` in {:?}", p.funcs));
    assert!(f.time.total > p.seconds * 0.5, "{f:?} of {}", p.seconds);
    assert!(f.mine, "{f:?}");
    // (0.8 seconds, less what a busy computer gave to others)
    assert!((0.02..2.0).contains(&p.seconds), "{}", p.seconds);
    let here = include_str!("record.rs")
        .lines()
        .position(|l| l.ends_with("// here"));
    let here = here.unwrap();
    let lines = p.slowest_lines();
    // that line, or the one that counts
    let found = lines[..2].iter().any(|l| [here - 1, here].contains(&l.1));
    assert!(found, "{:?}", &lines[..3]);
}

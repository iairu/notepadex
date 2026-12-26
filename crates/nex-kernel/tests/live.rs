//! Notebooks against real Jupyter kernels: what they show, `input()`,
//! widgets, interrupting, crashes, and that nothing is left behind.
//!
//! `NEX_TEST_KERNELS` names where, with spaces between; without it these
//! tests pass without doing anything:
//!
//! * `here`: this computer's kernel for Python;
//! * `ssh=root@127.0.0.1:2222`, `ssh=docker-container:name`: a server's;
//! * `web=http://127.0.0.1:8888/?token=abc`: a Jupyter server's.
//!
//! The kernels need ipykernel and ipywidgets. The leak tests count this
//! process's threads and files, so run with `--test-threads=1`.

#![cfg(target_os = "linux")]

use nex_core::ssh::Server;
use nex_kernel::kernel::{self, Event, Kernel};
use nex_kernel::kernelspec::{self, Place, WebServer};
use nex_kernel::widgets::Widgets;
use nex_kernel::Output;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

type Start = Box<dyn Fn() -> Kernel>;

/// The kernels to test, by what they are called in `NEX_TEST_KERNELS`.
fn places() -> Vec<(String, Start)> {
    let wanted = std::env::var("NEX_TEST_KERNELS").unwrap_or_default();
    let wake = || Arc::new(|| {});
    let mut out: Vec<(String, Start)> = Vec::new();
    for w in wanted.split_whitespace() {
        let start: Start = if w == "here" {
            let specs = kernelspec::discover();
            let spec = specs.into_iter().find(|k| k.name == "python3").unwrap();
            Box::new(move || Kernel::start(&spec, None, wake()))
        } else if let Some(s) = w.strip_prefix("ssh=") {
            let server = Server::parse(s).unwrap();
            nex_core::container::allow_start(&server);
            Box::new(move || Kernel::find(&server, "python", Some("python3"), None, None, wake()))
        } else if let Some(u) = w.strip_prefix("web=") {
            let specs = WebServer::parse(u).unwrap().kernels().unwrap();
            let spec = specs.into_iter().find(|k| k.name == "python3").unwrap();
            assert!(matches!(spec.place, Place::Web(_)));
            Box::new(move || Kernel::start(&spec, None, wake()))
        } else {
            panic!("NEX_TEST_KERNELS: {w}?");
        };
        out.push((w.to_string(), start));
    }
    out
}

/// A document with a kernel, as the program keeps it.
struct Doc {
    k: Kernel,
    widgets: Widgets,
    outs: Vec<(u64, Output)>,
    done: Vec<(u64, bool, Option<u64>)>,
    /// What to answer `input()` with.
    answers: Vec<&'static str>,
    asked: Vec<(String, bool)>,
    clears: usize,
    updates: Vec<Output>,
    died: Option<String>,
    /// What the widgets told the kernel, and what it has handled.
    told: (usize, usize),
}

impl Doc {
    fn new(k: Kernel) -> Doc {
        Doc {
            k,
            widgets: Widgets::default(),
            outs: Vec::new(),
            done: Vec::new(),
            answers: Vec::new(),
            asked: Vec::new(),
            clears: 0,
            updates: Vec::new(),
            died: None,
            told: (0, 0),
        }
    }

    fn pump(&mut self) {
        for e in self.k.poll() {
            match e {
                Event::Output {
                    exec,
                    output,
                    parent,
                    ..
                } => {
                    if !self.widgets.catch(&parent, &output) {
                        self.outs.push((exec, output));
                    }
                }
                Event::Clear { parent, wait, .. } => {
                    if !self.widgets.catch_clear(&parent, wait) {
                        self.clears += 1;
                    }
                }
                Event::Update { output, .. } => self.updates.push(output),
                Event::Input {
                    prompt, password, ..
                } => {
                    self.asked.push((prompt, password));
                    if !self.answers.is_empty() {
                        self.k.input(self.answers.remove(0));
                    }
                }
                Event::Comm(c) => self.widgets.apply(c),
                Event::CommDone => {
                    self.told.1 += 1;
                    self.widgets.told();
                }
                Event::Done {
                    exec, ok, count, ..
                } => self.done.push((exec, ok, count)),
                Event::Died { message } => self.died = Some(message),
                _ => {}
            }
        }
        while let Some(o) = self.widgets.to_tell() {
            self.told.0 += 1;
            self.k.comm(o.exec, &o.id, o.data, o.buffers);
        }
    }

    fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Doc) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            self.pump();
            if ok(self) {
                return;
            }
            assert!(
                Instant::now() < end && self.died.is_none(),
                "{what}: died {:?}, outputs {:?}",
                self.died,
                self.outs.iter().rev().take(5).collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Runs `code` to its end: its text, and whether it was ok.
    fn run(&mut self, code: &str) -> (String, bool) {
        let x = self.k.execute(code);
        self.end(x)
    }

    fn end(&mut self, x: u64) -> (String, bool) {
        self.until("run", |d| d.done.iter().any(|r| r.0 == x));
        let ok = self.done.iter().find(|r| r.0 == x).unwrap().1;
        (self.text(x), ok)
    }

    fn text(&self, x: u64) -> String {
        let mut outs = Vec::new();
        for (_, o) in self.outs.iter().filter(|o| o.0 == x) {
            nex_kernel::output::push(&mut outs, o.clone());
        }
        let rows = outs.iter().flat_map(|o| o.rows());
        rows.map(|r| r.text).collect::<Vec<_>>().join("\n")
    }

    fn last(&self) -> &Output {
        &self.outs.last().unwrap().1
    }
}

#[test]
fn everything_a_notebook_does() {
    for (name, start) in places() {
        eprintln!("== {name}");
        let mut d = Doc::new(start());

        // text, results, order of the streams, a lot of it
        assert_eq!(
            d.run("x = 20\nprint('h\u{e9}llo')\nx + 22").0,
            "h\u{e9}llo\n42"
        );
        let (t, ok) = d.run("for i in range(20000): print(i)");
        assert!(ok);
        assert_eq!(t.lines().count(), 20000);
        assert_eq!(t.lines().last(), Some("19999"));
        let (t, _) = d.run("len('z' * 1) and 'a' * 3_000_000");
        assert_eq!(t.len(), 3_000_002);

        // tables, Markdown, formulas, pictures
        d.run("from IPython.display import *\nHTML('<table><tr><td>1</td></tr></table>')");
        assert!(d.last().text_of("text/html").unwrap().contains("<td>1"));
        d.run("Markdown('# Title')");
        assert_eq!(d.last().text_of("text/markdown"), Some("# Title"));
        d.run("Math('x^2')");
        assert!(d.last().text_of("text/latex").unwrap().contains("x^2"));
        d.run("SVG('<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"/>')");
        assert_eq!(d.last().image().unwrap().0, "image/svg+xml");

        // changed and cleared outputs
        d.run("h = display('one', display_id=True)\nh.update('two')");
        assert_eq!(d.updates.len(), 1);
        d.run("clear_output(wait=True); print(1)");
        assert_eq!(d.clears, 1);

        // a thread prints on after its cell: still its cell's
        let x = d.k.execute(
            "import threading, time\ndef late():\n    time.sleep(.5); print('late')\nthreading.Thread(target=late).start()",
        );
        d.end(x);
        d.until("late", |d| d.text(x).contains("late"));

        // input
        d.answers = vec!["Ann \u{17e}", "secret"];
        let (t, ok) =
            d.run("import getpass\na = input('Name? ')\nb = getpass.getpass('P? ')\na, b");
        assert!(ok);
        assert!(t.contains("('Ann \u{17e}', 'secret')"), "{t}");
        assert_eq!(d.asked, [("Name? ".into(), false), ("P? ".into(), true)]);

        // an error stops the runs after it, and those end too
        let a = d.k.execute("import time; time.sleep(.5); 1/0");
        let b = d.k.execute("print('must not run')");
        let (t, ok) = d.end(a);
        assert!(!ok && t.contains("ZeroDivisionError"));
        let (t, ok) = d.end(b);
        assert!(!ok && t.is_empty(), "{t}");
        // (runs are refused until the kernel has emptied its queue)
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(d.run("7").0, "7");

        // interrupted: a loop, and code that waits for input
        let x = d.k.execute("print('go')\nwhile True: time.sleep(.05)");
        d.until("go", |d| d.text(x).contains("go"));
        d.k.interrupt();
        let (t, ok) = d.end(x);
        assert!(!ok && t.contains("KeyboardInterrupt"), "{t}");
        let x =
            d.k.execute("import subprocess\nprint('on')\nsubprocess.run(['sleep', '100'])");
        d.until("on", |d| d.text(x).contains("on"));
        d.k.interrupt();
        assert!(!d.end(x).1);
        d.asked.clear();
        let x = d.k.execute("input('?')");
        d.until("asked", |d| !d.asked.is_empty());
        d.k.interrupt();
        let (_, ok) = d.end(x);
        assert!(!ok);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(d.run("8").0, "8");

        widgets(&mut d);

        // it crashes: said, with how
        d.k.execute("import os; os._exit(3)");
        let end = Instant::now() + Duration::from_secs(40);
        // (a Jupyter server starts it again under the same name)
        while d.died.is_none() && Instant::now() < end {
            d.pump();
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("crash: {:?}", d.died);
        assert!(d.died.is_some(), "{name}: the crash was not noticed");
        ended(&name, d);
    }
}

/// Its kernel ends, also on a Jupyter server that has started a crashed one
/// again.
fn ended(name: &str, d: Doc) {
    let web = match &d.k.spec.place {
        Place::Web(s) => Some(s.clone()),
        _ => None,
    };
    drop(d);
    assert!(kernel::wait_all(Duration::from_secs(15)), "{name}");
    if let Some(s) = web {
        assert_eq!(s.running().unwrap(), 0, "{name}");
    }
}

fn id_of(d: &mut Doc, code: &str) -> String {
    let (t, ok) = d.run(code);
    assert!(ok, "{t}");
    d.last().widget().expect("a widget").to_string()
}

fn widgets(d: &mut Doc) {
    // a slider: its value goes to the kernel, and comes from it
    let s = id_of(d, "import ipywidgets as w\ns = w.IntSlider(3); s");
    assert_eq!(d.widgets.get(&s).unwrap().number("value"), Some(3.0));
    d.widgets.set(&s, "value", json!(7));
    d.pump();
    assert_eq!(d.run("s.value").0, "7");
    d.run("s.value = 9");
    assert_eq!(d.widgets.get(&s).unwrap().number("value"), Some(9.0));
    // interact: the function runs again, its output replaces the last
    d.run("w.interact(lambda n: print('n is', n), n=(0, 10));");
    let find = |d: &Doc, name: &str| {
        let shown = d.outs.iter().rev().find_map(|o| o.1.widget()).unwrap();
        let kids = d.widgets.get(shown).unwrap().refs("children");
        let named = |k: &&String| d.widgets.get(k).unwrap().name() == name;
        kids.iter().find(named).unwrap().clone()
    };
    let (n, out) = (find(d, "IntSliderModel"), find(d, "OutputModel"));
    for v in [1, 2, 8] {
        d.widgets.set(&n, "value", json!(v));
        let want = format!("n is {v}");
        d.until(&want, |d| {
            let outs = &d.widgets.get(&out).unwrap().outputs;
            outs.len() == 1 && outs[0].rows()[0].text == want
        });
    }
    // a button
    let b = id_of(
        d,
        "b = w.Button(description='Go')\nhits = []\nb.on_click(lambda _: hits.append(1)); b",
    );
    d.widgets.event(&b, "click");
    d.widgets.event(&b, "click");
    d.until("clicks", |d| d.told.0 == d.told.1);
    assert_eq!(d.run("len(hits)").0, "2");
    // bytes both ways, a link, and a widget that closes
    let i = id_of(d, "i = w.Image(value=b'\\x00\\xffpng'); i");
    let bytes = &d.widgets.get(&i).unwrap().bytes["value"];
    assert_eq!(bytes, b"\x00\xffpng");
    d.widgets.set_with(
        &i,
        "value",
        json!(null),
        vec![json!(["value"])],
        vec![vec![1, 2]],
    );
    d.pump();
    assert_eq!(d.run("bytes(i.value)").0, "b'\\x01\\x02'");
    d.run("s2 = w.IntSlider(); l = w.jslink((s, 'value'), (s2, 'value'))");
    d.widgets.set(&s, "value", json!(42));
    d.pump();
    d.until("told", |d| d.told.0 == d.told.1);
    assert_eq!(d.run("s2.value").0, "42");
    d.run("s.close()");
    assert!(d.widgets.is_closed(&s));
}

/// What [`held`] and [`kernels`] count.
type Held = ((usize, usize, usize), (usize, usize));

/// This process's threads, files and children.
fn held() -> (usize, usize, usize) {
    let count = |p: &str| std::fs::read_dir(p).unwrap().count();
    let children: usize = std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok())
        .map(|c| c.split_whitespace().count())
        .sum();
    (count("/proc/self/task"), count("/proc/self/fd"), children)
}

/// The kernels' processes on this computer (also those a server or a
/// container here runs), and the connection files.
fn kernels() -> (usize, usize) {
    let run = std::fs::read_dir("/proc").unwrap().flatten().filter(|p| {
        let line = std::fs::read(p.path().join("cmdline")).unwrap_or_default();
        String::from_utf8_lossy(&line).contains("ipykernel_launcher")
    });
    let files = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    let files = files.filter(|f| f.file_name().to_string_lossy().starts_with("nex-kernel-"));
    (run.count(), files.count())
}

fn rss_kb() -> usize {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = s.lines().find(|l| l.starts_with("VmRSS")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// Kernels that are shut down in every state leave no threads, files,
/// sockets or processes.
#[test]
fn nothing_is_left() {
    for (name, start) in places() {
        let settle = |before: Option<Held>| {
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                let now = (held(), kernels());
                match before {
                    None => return now,
                    Some(b)
                        if now.0 .0 <= b.0 .0
                            && now.0 .1 <= b.0 .1
                            && now.0 .2 <= b.0 .2
                            && now.1 <= b.1 =>
                    {
                        return now
                    }
                    Some(b) => assert!(Instant::now() < end, "{name}: {b:?} became {now:?}"),
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        // (the first one opens what is kept: the pool of the REST API)
        Doc::new(start()).run("1");
        std::thread::sleep(Duration::from_secs(6));
        let before = settle(None);
        for round in 0..3 {
            // idle; while it runs; while it waits for input; at once; dead;
            // with a program of its own
            let mut all: Vec<Doc> = (0..6).map(|_| Doc::new(start())).collect();
            all[0].run("1");
            let x = all[1]
                .k
                .execute("print('go')\nimport time\nwhile True: time.sleep(1)");
            all[1].until("go", |d| d.text(x).contains("go"));
            all[2].k.execute("input()");
            all[2].until("asked", |d| !d.asked.is_empty());
            all[5].run("import subprocess\np = subprocess.Popen(['sh', '-c', 'exec sleep 7654'])");
            all[4].run("1");
            all[4].k.execute("import os; os.kill(os.getpid(), 9)");
            drop(all);
            let now = settle(Some(before));
            eprintln!("{name} round {round}: {before:?} {now:?}");
        }
    }
}

/// Memory does not grow with what is used and thrown away.
#[test]
fn memory_stays() {
    for (name, start) in places() {
        let mut d = Doc::new(start());
        let s = id_of(&mut d, "import ipywidgets as w\ns = w.IntSlider(3); s");
        let mut at = Vec::new();
        // (Jupyter's server takes 40 ms for a message, and limits the output)
        let (uses, print) = match name.starts_with("web=") {
            true => (60, 200_000),
            false => (500, 5_000_000),
        };
        for round in 0..6 {
            for i in 0..uses {
                d.widgets.set(&s, "value", json!((i + round) % 100));
                d.until("told", |d| d.told.0 == d.told.1);
            }
            d.run(&format!("print('x' * {print})"));
            d.outs.clear();
            d.done.clear();
            at.push(rss_kb());
        }
        eprintln!("{name}: {at:?} kB");
        ended(&name, d);
        assert!(at[5] < at[1] + 12_000, "{name}: {at:?} kB");
    }
}

/// The limits of project `dir` on `server` in Restricted Mode, once the
/// program for it is there. `None` when this build has none
/// (`NOTEPADEX_FENCE`).
fn limited(server: &Server, dir: &str) -> Option<nex_fence::Limits> {
    use nex_core::there::{run, sh};
    use nex_fence::there;
    let said = run(server, &there::look()).unwrap();
    let system = said.lines().find_map(|l| l.strip_prefix("NEX:system="))?;
    let program = there::program(system).filter(|p| !p.is_empty())?;
    let script = nex_core::ssh::login_shell(server, &sh(&there::install()));
    nex_core::ssh::run_input(server, &script, Some(program)).unwrap();
    Some(nex_fence::Limits {
        projects: vec![dir.into()],
        server: Some(there::OnServer {
            must: true,
            not_at_home: false,
        }),
        ..Default::default()
    })
}

/// The project's virtual environment is what its files on a server run in,
/// by any name and also without ipykernel.
#[test]
fn a_servers_environment_is_used() {
    let wanted = std::env::var("NEX_TEST_KERNELS").unwrap_or_default();
    for s in wanted.split_whitespace() {
        let Some(server) = s.strip_prefix("ssh=").and_then(Server::parse) else {
            continue;
        };
        nex_core::container::allow_start(&server);
        let dir = format!("/tmp/nex-live-{}", std::process::id());
        let sub = format!("{dir}/a/b");
        let make = format!("mkdir -p {sub} && python3 -m venv --without-pip {dir}/my-env");
        nex_core::ssh::run(&server, &make).unwrap();
        let at = std::path::Path::new(&sub);
        let mut all = vec![None];
        all.extend(limited(&server, &dir).map(Some));
        for limits in all {
            let closed = limits.is_some();
            let wake = Arc::new(|| {});
            let mut d = Doc::new(Kernel::find(
                &server,
                "python",
                Some("python3"),
                Some(at),
                limits.clone(),
                wake,
            ));
            let (t, _) = d.run("import sys, os; sys.prefix, os.getcwd()");
            assert_eq!(t, format!("('{dir}/my-env', '{sub}')"));
            let look = "try: print(len(os.listdir(os.path.expanduser('~'))) > 0)\nexcept OSError as e: print('closed')";
            let (t, _) = d.run(look);
            assert_eq!(t.trim() == "closed", closed, "{t}");
            drop(d);
            // and so are those installed there
            let specs = nex_kernel::remote::discover(&server, None, None).unwrap();
            for spec in specs.iter().filter(|k| k.language == "python") {
                let mut limits = limits.clone();
                if let Some(l) = &mut limits {
                    l.tools.extend(spec.tools());
                }
                let k = Kernel::start_within(spec, Some(at), limits, Arc::new(|| {}));
                let mut d = Doc::new(k);
                let (t, _) = d.run(&format!("import os\n{look}"));
                assert_eq!(t.trim() == "closed", closed, "{}: {t}", spec.display_name);
            }
        }
        nex_core::ssh::run(&server, &format!("rm -r {dir}")).unwrap();
    }
}

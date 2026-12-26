//! Runs code in real kernels: the built-in Python and Node.js REPLs, and
//! a Jupyter kernel (ipykernel) when one is installed. Each test passes
//! without doing anything when its interpreter is missing; set
//! `NEX_TEST_IPYKERNEL_PYTHON` to a Python with ipykernel to test that.

use nex_kernel::kernel::{Event, Kernel};
use nex_kernel::kernelspec::{self, KernelSpec, Launch};
use nex_kernel::output::RowKind;
use nex_kernel::Output;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Waits for run `exec` to finish: its outputs and whether it was ok.
fn wait_done(k: &Kernel, exec: u64) -> (Vec<Output>, bool) {
    let until = Instant::now() + Duration::from_secs(60);
    let mut outs = Vec::new();
    while Instant::now() < until {
        for e in k.poll() {
            match e {
                Event::Output {
                    exec: x, output, ..
                } if x == exec => nex_kernel::output::push(&mut outs, output),
                Event::Done {
                    exec: x,
                    ok,
                    seconds,
                    ..
                } if x == exec => {
                    assert!(seconds.is_some_and(|s| s >= 0.0));
                    return (outs, ok);
                }
                Event::Died { message } => panic!("kernel died: {message}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("run {exec} did not finish; outputs so far: {outs:?}");
}

fn text(outs: &[Output]) -> String {
    outs.iter()
        .flat_map(|o| o.rows())
        .map(|r| r.text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// `interruptible`: the built-in REPL is interrupted with SIGINT, which
/// Windows does not have; there it says so instead.
fn check_python(spec: &KernelSpec, interruptible: bool, limits: Option<nex_fence::Limits>) {
    let mut k = Kernel::start_within(spec, None, limits, Arc::new(|| {}));
    let a = k.execute("x = 20\nprint('hello')\nx + 22");
    let (outs, ok) = wait_done(&k, a);
    assert!(ok);
    assert_eq!(text(&outs), "hello\n42");
    // the scope is kept between runs; errors are reported
    let b = k.execute("y = x * 2\n1/0");
    let (outs, ok) = wait_done(&k, b);
    assert!(!ok);
    let rows: Vec<_> = outs.iter().flat_map(|o| o.rows()).collect();
    assert!(rows.iter().all(|r| r.kind == RowKind::Error));
    assert!(text(&outs).contains("ZeroDivisionError"), "{outs:?}");
    let c = k.execute("import sys\nprint('err', file=sys.stderr)\ny");
    let (outs, ok) = wait_done(&k, c);
    assert!(ok);
    assert_eq!(text(&outs), "err\n40");
    if !interruptible {
        let d = k.execute("import time\ntime.sleep(0.5)\n1");
        std::thread::sleep(Duration::from_millis(100));
        k.interrupt();
        let (outs, ok) = wait_done(&k, d);
        assert!(ok);
        assert!(text(&outs).contains("cannot be interrupted"), "{outs:?}");
        return;
    }
    // a long run is interrupted
    let d = k.execute("import time\nwhile True: time.sleep(0.05)");
    std::thread::sleep(Duration::from_millis(1500));
    k.interrupt();
    let (outs, ok) = wait_done(&k, d);
    assert!(!ok);
    assert!(text(&outs).contains("KeyboardInterrupt"), "{outs:?}");
}

/// Limits for a kernel, as Restricted Mode has them, where the system can
/// keep to them.
#[cfg(unix)]
fn limits() -> Option<nex_fence::Limits> {
    nex_fence::configure(nex_fence::Setup {
        data: std::env::temp_dir().join(format!("nex-kernels-{}", std::process::id())),
        ..Default::default()
    });
    nex_fence::code_sites_support().ok()?;
    Some(nex_fence::Limits {
        sites: Some(nex_fence::Sites::default()),
        ..Default::default()
    })
}

#[test]
fn builtin_python() {
    let Some(spec) = kernelspec::builtins()
        .into_iter()
        .find(|k| k.language == "python")
    else {
        return;
    };
    check_python(&spec, cfg!(unix), None);
    #[cfg(unix)]
    check_python(&spec, true, limits());
    // a restarted kernel's runs are not taken for those of the one before
    let run = || Kernel::start(&spec, None, Arc::new(|| {})).execute("1");
    assert_ne!(run(), run());
}

#[test]
fn builtin_node() {
    let Some(spec) = kernelspec::builtins()
        .into_iter()
        .find(|k| k.language == "javascript")
    else {
        return;
    };
    let mut k = Kernel::start(&spec, None, Arc::new(|| {}));
    let a = k.execute("var n = 40;\nconsole.log('hi', {a: 1});\nn + 2");
    let (outs, ok) = wait_done(&k, a);
    assert!(ok);
    assert_eq!(text(&outs), "hi { a: 1 }\n42");
    let b = k.execute("Promise.resolve(n * 2)");
    assert_eq!(text(&wait_done(&k, b).0), "80");
    let c = k.execute("nope()");
    let (outs, ok) = wait_done(&k, c);
    assert!(!ok);
    assert!(text(&outs).contains("ReferenceError"));
}

#[test]
fn jupyter_ipykernel() {
    let python = std::env::var("NEX_TEST_IPYKERNEL_PYTHON").ok();
    let Some(python) = python.filter(|p| !p.is_empty()) else {
        return;
    };
    let spec = KernelSpec {
        name: "python3".into(),
        display_name: "Python 3".into(),
        language: "python".into(),
        launch: Launch::Jupyter {
            argv: vec![
                python,
                "-m".into(),
                "ipykernel_launcher".into(),
                "-f".into(),
                "{connection_file}".into(),
            ],
            env: Default::default(),
            interrupt_message: false,
        },
        dir: None,
        place: Default::default(),
    };
    check_python(&spec, true, None);
    #[cfg(unix)]
    check_python(&spec, true, limits());
    // rich output: a display_data with a picture
    let mut k = Kernel::start(&spec, None, Arc::new(|| {}));
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let a = k.execute(&format!(
        "from IPython.display import display, Image\nimport base64\ndisplay(Image(data=base64.b64decode('{png}')))"
    ));
    let (outs, ok) = wait_done(&k, a);
    assert!(ok);
    assert_eq!(outs[0].image(), Some(("image/png", Some((1, 1)))));
}

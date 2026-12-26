//! The toolchain selector: the versions of the machine in the status bar's
//! list, the one a project asks for, the one picked, and what runs with it.

use super::driver::{Seen, Ui};
use super::{isolated, work_dir};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::{Duration, Instant};

/// An installation of Node.js that only says its version: one that the
/// machine the test runs on cannot have too.
fn node(version: &str) -> PathBuf {
    let home = std::env::current_dir().unwrap();
    let dir = home.join(".nvm/versions/node").join(version);
    program(&dir.join("bin"), "node", &format!("echo {version}"));
    dir
}

fn program(dir: &Path, name: &str, script: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn is(s: &Seen, text: &str) -> bool {
    s.label == text || s.value == text
}

fn field(ui: &Ui, text: &str) -> Seen {
    let found = ui.seen().into_iter().find(|s| is(s, text));
    found.unwrap_or_else(|| {
        let all: Vec<String> = ui.seen().into_iter().map(|s| s.label).collect();
        panic!("no {text:?} in the window: {all:?}")
    })
}

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen().iter().any(|s| is(s, text))
}

fn click(ui: &mut Ui, text: &str) {
    let at = field(ui, text).rect.center();
    ui.click_at(at);
    ui.settle();
}

#[test]
fn a_version_is_picked_for_a_project() {
    isolated("toolchains::a_version_is_picked_for_a_project", || {
        // the version managers of the machine that runs the test stay out
        for v in ["NVM_DIR", "FNM_DIR", "VOLTA_HOME", "N_PREFIX", "SDKMAN_DIR"] {
            std::env::remove_var(v);
        }
        let old = node("v98.11.1");
        node("v99.13.0");
        let work = work_dir();
        std::fs::create_dir_all(work.join(".git")).unwrap();
        std::fs::create_dir_all(work.join("src")).unwrap();
        std::fs::write(work.join("package.json"), "{}\n").unwrap();
        std::fs::write(work.join(".nvmrc"), "v99\n").unwrap();
        let file = work.join("src").join("a.js");
        std::fs::write(&file, "console.log(process.version);\n").unwrap();
        let mut ui = Ui::sized(true, &[file], egui::vec2(1100.0, 700.0));
        ui.settle();
        // what .nvmrc asks for, without a click
        click(&mut ui, "Node.js 99.13");
        assert!(shows(&ui, "Automatic: Node.js 99.13.0 (nvm) from .nvmrc"));
        assert!(shows(&ui, "Node.js 99.13.0 (nvm)"));
        ui.shot("toolchains-node");
        click(&mut ui, "Node.js 98.11.1 (nvm)");
        assert!(shows(&ui, "Node.js 98.11"));
        let kept = std::env::var("NOTEPADEX_CONFIG_DIR").unwrap();
        let kept = std::fs::read_to_string(Path::new(&kept).join("toolchains.json")).unwrap();
        let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
        // (as tabs write paths)
        let project = nex_core::fs::canonicalize(&work)
            .unwrap()
            .display()
            .to_string();
        let kept = kept["projects"]["node"][project].as_str();
        assert_eq!(kept.map(Path::new), Some(old.as_path()));
        // programs of the project find it, in any of its folders
        let vars = crate::toolchains::activated(ui.app(), &work);
        let found = crate::toolchains::which("node", &vars);
        #[cfg(unix)]
        assert_eq!(found, Some(old.join("bin").join("node")));
        #[cfg(windows)]
        let _ = found;
        let outside = work.parent().unwrap().to_path_buf();
        assert_eq!(crate::toolchains::activated(ui.app(), &outside), []);
        #[cfg(unix)]
        runs(&mut ui, &work, "v98.11.1");
        // and back
        click(&mut ui, "Node.js 98.11");
        click(&mut ui, "Automatic: Node.js 99.13.0 (nvm) from .nvmrc");
        assert!(shows(&ui, "Node.js 99.13"));
        // a version nobody installed
        std::fs::write(work.join(".nvmrc"), "97\n").unwrap();
        click(&mut ui, "Node.js 99.13");
        click(&mut ui, "Refresh Versions");
        click(&mut ui, "Node.js (system)");
        assert!(shows(&ui, ".nvmrc asks for 97, which is not installed"));
    });
}

/// A task of the project runs with Node.js `version`.
#[cfg(unix)]
fn runs(ui: &mut Ui, work: &Path, version: &str) {
    let out = work.join("version.txt");
    let ctx = egui::Context::default();
    let command = format!("node > '{}'", out.display());
    crate::tasks::run_one_off(ui.app(), &ctx, &command, false);
    let started = Instant::now();
    let said = loop {
        let said = std::fs::read_to_string(&out).unwrap_or_default();
        if !said.is_empty() || started.elapsed() > Duration::from_secs(20) {
            break said;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(said.trim(), version);
}

#[test]
fn java_and_go_have_their_own_lists() {
    isolated("toolchains::java_and_go_have_their_own_lists", || {
        std::env::remove_var("SDKMAN_DIR");
        let home = std::env::current_dir().unwrap();
        for (name, version) in [("17.0.9-tem", "17.0.9"), ("11.0.2-open", "11.0.2")] {
            let dir = home.join(".sdkman/candidates/java").join(name);
            program(&dir.join("bin"), "javac", "true");
            let release = format!("IMPLEMENTOR=\"Eclipse Adoptium\"\nJAVA_VERSION=\"{version}\"\n");
            std::fs::write(dir.join("release"), release).unwrap();
        }
        let sdk = home.join("sdk").join("go1.97.3");
        program(&sdk.join("bin"), "go", "true");
        std::fs::write(sdk.join("VERSION"), "go1.97.3\n").unwrap();
        let work = work_dir();
        std::fs::create_dir_all(work.join(".git")).unwrap();
        std::fs::write(work.join(".sdkmanrc"), "java=11.0.2-open\n").unwrap();
        std::fs::write(work.join(".go-version"), "1.97\n").unwrap();
        let java = work.join("A.java");
        std::fs::write(&java, "class A {}\n").unwrap();
        let go = work.join("a.go");
        std::fs::write(&go, "package a\n").unwrap();
        let mut ui = Ui::sized(false, &[java, go], egui::vec2(1100.0, 700.0));
        ui.settle();
        ui.app().active = 0;
        ui.settle();
        click(&mut ui, "Java 11");
        assert!(shows(&ui, "Java 17.0.9 (Eclipse Adoptium)"));
        ui.shot("toolchains-java");
        click(&mut ui, "Java 17.0.9 (Eclipse Adoptium)");
        assert!(shows(&ui, "Java 17"));
        ui.app().active = 1;
        ui.settle();
        assert!(shows(&ui, "Go 1.97"));
        // both are there for whatever the project starts
        let vars = crate::toolchains::activated(ui.app(), &work);
        let value = |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(value("GOROOT").map(PathBuf::from), Some(sdk));
        assert!(value("JAVA_HOME").unwrap().ends_with("17.0.9-tem"));
    });
}

//! Imports whose package is not installed: they are underlined, a click
//! installs them, and an environment is made from a template. The packages
//! are in a folder here: nothing is downloaded. Without a Python 3 that can
//! make environments these pass without doing anything.

use super::driver::Ui;
use super::python_env::{notebook, run_cell, until};
use super::{isolated, work_dir};
use egui::vec2;
use std::process::Command;

/// Packages for pip and uv to find: each a module that has its name in it.
const PACKAGES: &str = r#"
import sys, zipfile
for name, module in [("numpy", "numpy"), ("opencv_python", "cv2"), ("ipywidgets", "ipywidgets")]:
    info = f"{name}-1.0.dist-info/"
    with zipfile.ZipFile(f"{sys.argv[1]}/{name}-1.0-py3-none-any.whl", "w") as z:
        z.writestr(f"{module}/__init__.py", f"here = 'this is {module}'\n")
        z.writestr(info + "METADATA", f"Metadata-Version: 2.1\nName: {name}\nVersion: 1.0\n")
        z.writestr(info + "WHEEL", "Wheel-Version: 1.0\nGenerator: x\nRoot-Is-Purelib: true\nTag: py3-none-any\n")
        z.writestr(info + "RECORD", "")
"#;

/// The folder of a project, with the packages beside it. None: there is no
/// Python that can do it.
fn project() -> Option<std::path::PathBuf> {
    for v in ["VIRTUAL_ENV", "CONDA_PREFIX", "CONDA_EXE"] {
        std::env::remove_var(v);
    }
    let config = crate::lsp::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let no_servers = r#"{ "enabled": false, "auto_install": false }"#;
    std::fs::write(config.join("lsp.json"), no_servers).unwrap();
    let wheels = work_dir().join("wheels");
    std::fs::create_dir_all(&wheels).unwrap();
    for (k, v) in [("NO_INDEX", "1"), ("FIND_LINKS", wheels.to_str().unwrap())] {
        std::env::set_var(format!("PIP_{k}"), v);
        std::env::set_var(format!("UV_{k}"), v);
    }
    std::env::set_var("UV_OFFLINE", "1");
    let made = python(&["-c", PACKAGES, wheels.to_str().unwrap()]);
    let dir = work_dir().join("project");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    (made && python(&["-c", "import venv, ensurepip"])).then_some(dir)
}

fn python(args: &[&str]) -> bool {
    let python = if cfg!(windows) { "python" } else { "python3" };
    let done = Command::new(python).args(args).status();
    done.is_ok_and(|s| s.success())
}

/// The underlined imports.
fn missing(ui: &mut Ui) -> Vec<String> {
    let tab = &ui.app().tabs[0];
    let marks = tab.view.lsp.packages.shown();
    marks.map(|s| tab.doc.slice(s.start, s.end)).collect()
}

fn see(ui: &Ui, label: &str) -> Option<egui::Rect> {
    ui.seen()
        .into_iter()
        .find(|s| s.label == label)
        .map(|s| s.rect)
}

fn press(ui: &mut Ui, label: &str) {
    until(ui, label, |ui| see(ui, label).is_some());
    let at = see(ui, label).unwrap().center();
    ui.click_at(at);
}

/// Clicks on the first `word` of the text.
fn click_word(ui: &mut Ui, word: &str) {
    let doc = &mut ui.app().tabs[0].doc;
    let at = doc.text().find(word).unwrap();
    doc.set_caret(at + 1, false);
    ui.settle();
    let caret = ui.app().tabs[0].view.caret_rect.expect("on screen");
    ui.click_at(caret.center() + vec2(2.0, 0.0));
}

fn offered(ui: &mut Ui, package: &str, known: bool) {
    until(ui, package, |ui| {
        ui.app().python_packages.offered() == Some((package, known))
    });
    ui.settle();
}

/// Waits for the commands.
fn done(ui: &mut Ui) {
    until(ui, "the end", |ui| {
        !ui.app().python_packages.is_installing()
    });
    assert_eq!(ui.app().python_packages.offered(), None);
    // the terminal that opened for them is gone again
    assert!(!ui.app().terminal.open);
}

#[test]
fn an_import_is_installed_with_a_click() {
    isolated(
        "python_packages::an_import_is_installed_with_a_click",
        || {
            let Some(dir) = project() else { return };
            std::fs::write(dir.join("own.py"), "").unwrap();
            assert!(python(&["-m", "venv", dir.join(".venv").to_str().unwrap()]));
            let cells = ["import os, own, cv2", "import numpy, odd_one", "cv2.here"];
            let file = notebook(&dir, &cells);
            let mut ui = Ui::sized(false, &[file], vec2(1100.0, 800.0));
            until(&mut ui, "the underlines", |ui| {
                missing(ui) == ["cv2", "numpy", "odd_one"]
            });
            ui.shot("package-underlined");

            // the name of its package, and nothing that is only guessed
            click_word(&mut ui, "cv2");
            offered(&mut ui, "opencv-python", true);
            ui.shot("package-offer");
            // (ipykernel is not among the packages here)
            press(&mut ui, "Also ipykernel, for plots, tables and widgets");
            press(&mut ui, "Install All 2 to .venv (venv)");
            until(&mut ui, "the packages", |ui| missing(ui) == ["odd_one"]);
            done(&mut ui);
            run_cell(&mut ui, 1, "\"execution_count\":1");

            // a name that is a guess is called one
            click_word(&mut ui, "odd_one");
            offered(&mut ui, "odd_one", false);
            ui.shot("package-guess");
            press(&mut ui, "Never Underline This");
            until(&mut ui, "nothing left", |ui| missing(ui).is_empty());

            // gone from the environment, it is missing again
            let site = nex_lsp::python_packages::package_folders(&dir.join(".venv")).unwrap();
            std::fs::remove_dir_all(site[0].join("numpy")).unwrap();
            until(&mut ui, "numpy again", |ui| missing(ui) == ["numpy"]);
        },
    );
}

fn makes(name: &str, with_uv: bool) {
    let Some(dir) = project() else { return };
    let uv = nex_lsp::install::which("uv", None, "").is_some();
    if with_uv && !uv {
        return;
    }
    let file = notebook(&dir, &["import ipywidgets", "ipywidgets.here"]);
    let mut ui = Ui::sized(false, &[file], vec2(1100.0, 900.0));
    until(&mut ui, "the underline", |ui| missing(ui) == ["ipywidgets"]);
    let ctx = ui.h.ctx.clone();
    crate::repl::run(ui.app(), &ctx, crate::repl::CMD_REPL_PACKAGES);
    press(&mut ui, "Data analysis");
    ui.shot(&format!("{name}-template"));
    let field = ui.seen().into_iter().find(|s| s.label == "Packages:");
    assert!(field.is_some());
    // (what is in the folder of packages)
    ui.app().python_packages.set_packages("ipywidgets");
    ui.settle();
    if uv && !with_uv {
        press(&mut ui, "with venv");
    }
    press(&mut ui, "Create");
    done(&mut ui);
    ui.shot(&format!("{name}-made"));
    until(&mut ui, "the package", |ui| missing(ui).is_empty());
    let cfg = std::fs::read_to_string(dir.join(".venv/pyvenv.cfg")).unwrap();
    assert_eq!(cfg.lines().any(|l| l.starts_with("uv")), with_uv);
    until(&mut ui, "the environment", |ui| {
        let status = crate::python_env::status_text(ui.app());
        status.is_some_and(|s| s.contains(".venv"))
    });
    run_cell(&mut ui, 1, "\"execution_count\":1");
    run_cell(&mut ui, 4, "this is ipywidgets");
}

#[test]
fn a_template_makes_an_environment() {
    isolated("python_packages::a_template_makes_an_environment", || {
        makes("venv", false)
    });
}

#[test]
fn a_template_with_uv() {
    isolated("python_packages::a_template_with_uv", || makes("uv", true));
}

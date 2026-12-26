//! A project's virtual environment is found, also when it is made later,
//! and what runs in it: notebooks, code cells and tasks. Another one is
//! linked. Without a Python 3 on the `PATH` these pass without doing
//! anything.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::repl::{CMD_REPL_RESTART, CMD_REPL_RUN};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Makes a virtual environment; false: there is no Python to do it.
fn venv(dir: &Path) -> bool {
    let python = if cfg!(windows) { "python" } else { "python3" };
    let made = Command::new(python)
        .args(["-m", "venv", "--without-pip"])
        .arg(dir)
        .status();
    made.is_ok_and(|s| s.success())
}

/// Frames until `ok`.
pub(super) fn until(ui: &mut Ui, what: &str, mut ok: impl FnMut(&mut Ui) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok(ui) {
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
        ui.frame();
    }
}

fn status(ui: &mut Ui) -> String {
    crate::python_env::status_text(ui.app()).unwrap_or_default()
}

pub(super) fn notebook(dir: &Path, cells: &[&str]) -> PathBuf {
    let cell = |s: &&str| {
        serde_json::json!({
            "cell_type": "code", "execution_count": null, "metadata": {},
            "outputs": [], "source": [s]
        })
    };
    let nb = serde_json::json!({
        "cells": cells.iter().map(cell).collect::<Vec<_>>(),
        "metadata": {
            "kernelspec": { "name": "python3", "display_name": "Python 3", "language": "python" },
            "language_info": { "name": "python", "file_extension": ".py" }
        },
        "nbformat": 4, "nbformat_minor": 4
    });
    let file = dir.join("n.ipynb");
    std::fs::write(&file, nb.to_string()).unwrap();
    file
}

/// Runs the cell at the start of line `line`, and gives the notebook's
/// file once `expect` is in it.
pub(super) fn run_cell(ui: &mut Ui, line: usize, expect: &str) -> serde_json::Value {
    let doc = &mut ui.app().tabs[0].doc;
    let at = doc.line_start(line);
    doc.set_caret(at, false);
    let ctx = ui.h.ctx.clone();
    crate::repl::run(ui.app(), &ctx, CMD_REPL_RUN);
    let mut json = serde_json::Value::Null;
    until(ui, expect, |ui| {
        let doc = &ui.app().tabs[0].doc;
        let bytes = doc.format.as_ref().unwrap().to_file(doc).unwrap();
        json = serde_json::from_slice(&bytes).unwrap();
        json["cells"].to_string().contains(expect)
    });
    json
}

/// An environment is found whenever its files come: before the folders are
/// looked at for the first time, and with its interpreter last, as `venv`
/// makes one.
#[test]
fn an_environment_is_found_whenever_it_is_made() {
    isolated(
        "python_env::an_environment_is_found_whenever_it_is_made",
        || {
            for v in ["VIRTUAL_ENV", "CONDA_PREFIX", "CONDA_EXE"] {
                std::env::remove_var(v);
            }
            let work = work_dir();
            std::fs::create_dir_all(work.join(".git")).unwrap();
            let file = work.join("a.py");
            std::fs::write(&file, "print(1)\n").unwrap();
            let config = |env: &str| {
                std::fs::create_dir_all(work.join(env).join("Scripts")).unwrap();
                std::fs::write(work.join(env).join("pyvenv.cfg"), "version = 3.12.1\n").unwrap();
            };
            let interpreter =
                |env: &str| std::fs::write(work.join(env).join("Scripts/python.exe"), "").unwrap();

            // (frames so close that the first look is still to come)
            let mut ui = Ui::paced(true, &[file], egui::vec2(900.0, 600.0), 0.01);
            assert!(status(&mut ui).contains("system"));
            assert!(!crate::python_env::has_looked(ui.app()));
            config("first");
            interpreter("first");
            until(&mut ui, "the first", |ui| status(ui).contains("(first)"));

            // a look at one that is not whole yet
            config(".venv");
            for _ in 0..500 {
                ui.frame();
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(status(&mut ui).contains("(first)"));
            interpreter(".venv");
            until(&mut ui, ".venv", |ui| status(ui).contains("(.venv)"));
        },
    );
}

#[test]
fn a_projects_environment_is_used() {
    isolated("python_env::a_projects_environment_is_used", || {
        for v in ["VIRTUAL_ENV", "CONDA_PREFIX", "CONDA_EXE"] {
            std::env::remove_var(v);
        }
        let work = work_dir();
        // the notebook is in a folder that looks like a project of its own
        let service = work.join("service");
        std::fs::create_dir_all(work.join(".git")).unwrap();
        std::fs::create_dir_all(&service).unwrap();
        std::fs::write(service.join("requirements.txt"), "").unwrap();
        let prefix = "import os, sys; print('in', os.path.basename(sys.prefix))";
        let file = notebook(&service, &[prefix, "print('second')"]);
        let mut ui = Ui::sized(true, &[file], egui::vec2(1100.0, 700.0));
        ui.settle();
        assert!(!status(&mut ui).contains("project-env"));

        // made while the notebook is open, one folder up, with its own name
        if !venv(&work.join("project-env")) {
            return;
        }
        until(&mut ui, "the environment is found", |ui| {
            status(ui).contains("(project-env)")
        });
        run_cell(&mut ui, 0, "in project-env");

        // after a restart the second cell's output is not the first one's
        let ctx = ui.h.ctx.clone();
        crate::repl::run(ui.app(), &ctx, CMD_REPL_RESTART);
        let json = run_cell(&mut ui, 4, "second\\n");
        let outputs = |n: usize| json["cells"][n]["outputs"].to_string();
        assert!(outputs(0).contains("project-env") && !outputs(0).contains("second"));
        assert!(outputs(1).contains("second"));

        // `.venv` comes before the others
        assert!(venv(&work.join(".venv")));
        until(&mut ui, ".venv is found", |ui| {
            status(ui).contains("(.venv)")
        });

        // one elsewhere is linked by its interpreter: the kernel gives way
        let far = work.parent().unwrap().join("far-env");
        assert!(venv(&far));
        let python = nex_lsp::python::interpreter_of(&far).unwrap();
        // (projects are named by the paths of tabs, which are real ones: on
        // Windows the temporary folder may have a short name)
        let project = nex_core::fs::canonicalize(&work).unwrap();
        crate::python_env::link(ui.app(), &project, &python).unwrap();
        ui.settle();
        assert!(status(&mut ui).contains("(far-env)"));
        run_cell(&mut ui, 0, "in far-env");
        assert!(crate::python_env::link(ui.app(), &project, &service).is_err());

        // programs of the project run with it too
        let vars = crate::toolchains::activated(ui.app(), &service);
        let value = |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(value("VIRTUAL_ENV"), Some(far.display().to_string()));
        #[cfg(unix)]
        assert_eq!(
            crate::toolchains::which("python", &vars),
            Some(far.join("bin").join("python"))
        );
        let kept = std::env::var("NOTEPADEX_CONFIG_DIR").unwrap();
        let kept = std::fs::read_to_string(Path::new(&kept).join("python-envs.json")).unwrap();
        let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
        assert_eq!(kept["linked"][0], far.display().to_string());

        // the list, and back to the automatic one
        let at = |ui: &Ui, text: &str| {
            let found = ui.seen().into_iter().find(|s| s.label.starts_with(text));
            found.unwrap_or_else(|| panic!("no {text}")).rect.center()
        };
        let field = status(&mut ui);
        let pos = at(&ui, &field);
        ui.click_at(pos);
        ui.settle();
        ui.shot("python-environments");
        for text in [
            "Link Environment Folder...",
            "Link Interpreter...",
            "Unlink",
        ] {
            at(&ui, text);
        }
        let pos = at(&ui, "Automatic: Python");
        ui.click_at(pos);
        ui.settle();
        assert!(status(&mut ui).contains("(.venv)"));
        run_cell(&mut ui, 0, "in .venv");

        // the program ends: so do its kernels
        crate::repl::on_exit(ui.app());
        assert!(nex_kernel::kernel::wait_all(Duration::ZERO));
    });
}

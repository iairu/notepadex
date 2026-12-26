//! `install.rs` in the web app: nothing is installed there and no program
//! can be found; the servers are part of the app (`web.rs`).

use crate::servers::{Install, ServerSpec};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub fn which_all(_name: &str, _install_dir: Option<&Path>, _id: &str) -> Vec<PathBuf> {
    Vec::new()
}

pub fn run_env(_install: Install, _own: &Path) -> Vec<(String, String)> {
    Vec::new()
}

pub fn runner(program: PathBuf, _install_dir: Option<&Path>) -> Option<(PathBuf, Vec<String>)> {
    Some((program, Vec::new()))
}

pub fn private_node_dir(_install_dir: &Path) -> Option<PathBuf> {
    None
}

pub fn path_with_in(_dir: &Path, path: Option<OsString>) -> OsString {
    path.unwrap_or_default()
}

pub fn can_install(_spec: &ServerSpec) -> bool {
    false
}

pub fn offer(spec: &ServerSpec, _install_dir: Option<&Path>) -> String {
    spec.id.to_string()
}

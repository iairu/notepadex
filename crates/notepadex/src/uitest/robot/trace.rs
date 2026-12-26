//! The steps of a run, one in each line of a file, each with the number of
//! the program's start it belongs to.

use super::steps::Step;
use std::io::Write;
use std::path::Path;

pub const FILE: &str = "steps.jsonl";

pub type Trace = Vec<(usize, Step)>;

fn line(life: usize, step: &Step) -> String {
    serde_json::to_string(&(life, step)).expect("a step") + "\n"
}

/// Adds a step to the file of the run in `dir`, before it is done.
pub fn add(dir: &Path, life: usize, step: &Step) {
    let mut options = std::fs::OpenOptions::new();
    let file = options.create(true).append(true).open(dir.join(FILE));
    file.and_then(|mut f| f.write_all(line(life, step).as_bytes()))
        .expect("the steps");
}

pub fn write(path: &Path, trace: &Trace) {
    let text: String = trace.iter().map(|(life, step)| line(*life, step)).collect();
    std::fs::write(path, text).expect("the steps");
}

pub fn read_all(path: &Path) -> Trace {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let steps = text.lines().filter_map(|l| serde_json::from_str(l).ok());
    steps.collect()
}

/// The steps of one start.
pub fn read(path: &Path, life: usize) -> Vec<Step> {
    let of_it = read_all(path).into_iter().filter(|(l, _)| *l == life);
    of_it.map(|(_, step)| step).collect()
}

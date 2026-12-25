//! The model: samples as they were read ([`Raw`]), and what is shown of
//! them ([`Profile`]).

use crate::paths::Paths;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clock {
    /// Only while the program computed.
    #[default]
    Cpu,
    /// The waits too: sleeping, reading, other programs.
    Wall,
}

/// A place in the code as a profiler names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct RawFrame {
    pub name: String,
    /// Its file, as the profiler writes it; empty when it is not known.
    pub file: String,
    /// The line that ran, from 1; 0 when only the function is known.
    pub line: u32,
    /// The line the function starts on, from 1; 0 when not known.
    pub start: u32,
}

/// The samples of one or more programs.
#[derive(Debug, Clone, Default)]
pub struct Raw {
    pub clock: Clock,
    pub frames: Vec<RawFrame>,
    ids: HashMap<RawFrame, u32>,
    /// Stacks, the outermost call first, and their seconds.
    pub stacks: HashMap<Vec<u32>, f64>,
    pub samples: u64,
}

impl Raw {
    pub fn new(clock: Clock) -> Raw {
        Raw {
            clock,
            ..Raw::default()
        }
    }

    pub fn frame(&mut self, f: RawFrame) -> u32 {
        if let Some(i) = self.ids.get(&f) {
            return *i;
        }
        let i = self.frames.len() as u32;
        self.frames.push(f.clone());
        self.ids.insert(f, i);
        i
    }

    /// Adds `seconds` spent in a stack, the outermost call first.
    pub fn add(&mut self, stack: Vec<u32>, seconds: f64, samples: u64) {
        if stack.is_empty() || !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        *self.stacks.entry(stack).or_default() += seconds;
        self.samples += samples;
    }

    /// Adds what another program was seen doing.
    pub fn merge(&mut self, other: Raw) {
        if self.stacks.is_empty() {
            self.clock = other.clock;
        } else if other.clock == Clock::Wall {
            self.clock = Clock::Wall;
        }
        let ids: Vec<u32> = other.frames.into_iter().map(|f| self.frame(f)).collect();
        for (stack, seconds) in other.stacks {
            let stack = stack.into_iter().map(|i| ids[i as usize]).collect();
            self.add(stack, seconds, 0);
        }
        self.samples += other.samples;
    }

    pub fn is_empty(&self) -> bool {
        self.stacks.is_empty()
    }
}

/// The time of something: in itself, and with what it called. A line's own
/// time has that of the libraries it called, but not of the project's
/// functions.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LineTime {
    pub own: f64,
    pub total: f64,
}

/// The lines of a file, from 0.
pub type Lines = BTreeMap<usize, LineTime>;

#[derive(Debug, Clone, PartialEq)]
pub struct Func {
    pub name: String,
    /// Its file, when it is on this computer.
    pub file: Option<PathBuf>,
    /// The line to show for it, from 0: where it starts when that is
    /// known, else its slowest line.
    pub line: usize,
    /// Its file as the profiler names it.
    pub at: String,
    /// It is code of the project, not of a library.
    pub mine: bool,
    pub time: LineTime,
}

/// A function in a [`Tree`], called by the one above it.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// None: the root, everything.
    pub func: Option<usize>,
    pub parent: usize,
    pub depth: usize,
    /// The slowest first.
    pub children: Vec<usize>,
    pub time: LineTime,
}

/// Who called whom; the first node is the root.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub depth: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub clock: Clock,
    pub seconds: f64,
    pub samples: u64,
    /// The slowest first, by their own time.
    pub funcs: Vec<Func>,
    pub tree: Tree,
    /// The tree without what a test runner or a runtime does before the
    /// project's code is reached. None when nothing of the project ran.
    pub mine: Option<Tree>,
    pub files: BTreeMap<PathBuf, Lines>,
}

impl Profile {
    /// What was recorded, for the project in `root`.
    pub fn new(raw: &Raw, root: &Path) -> Profile {
        let mut paths = Paths::new(root);
        let mut funcs: Vec<Func> = Vec::new();
        let mut ids: HashMap<(&str, &str, u32), usize> = HashMap::new();
        // the function of each frame
        let of: Vec<usize> = raw
            .frames
            .iter()
            .map(|f| {
                *ids.entry((&f.name, &f.file, f.start)).or_insert_with(|| {
                    let file = paths.find(&f.file);
                    funcs.push(Func {
                        name: f.name.clone(),
                        mine: file.as_deref().is_some_and(|p| paths.mine(p)),
                        file,
                        line: f.start.saturating_sub(1) as usize,
                        at: f.file.clone(),
                        time: LineTime::default(),
                    });
                    funcs.len() - 1
                })
            })
            .collect();
        let mut files: BTreeMap<PathBuf, Lines> = BTreeMap::new();
        let mut hottest: HashMap<usize, HashMap<u32, f64>> = HashMap::new();
        let mut seconds = 0.0;
        // always the same order: sums of floats depend on it
        let mut stacks: Vec<(&Vec<u32>, f64)> = raw.stacks.iter().map(|(s, w)| (s, *w)).collect();
        stacks.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let (mut seen_funcs, mut seen_lines) = (HashSet::new(), HashSet::new());
        for (stack, w) in &stacks {
            seconds += w;
            seen_funcs.clear();
            seen_lines.clear();
            // what a library does is the time of the line that called it
            let mine = |f: &u32| funcs[of[*f as usize]].mine;
            let deepest = stack.iter().rev().position(mine).unwrap_or(0);
            for (i, frame) in stack.iter().rev().enumerate() {
                let f = &raw.frames[*frame as usize];
                let func = of[*frame as usize];
                // a function that calls itself is counted once
                if seen_funcs.insert(func) {
                    funcs[func].time.total += w;
                }
                if i == 0 {
                    funcs[func].time.own += w;
                }
                if f.line == 0 {
                    continue;
                }
                if f.start == 0 {
                    *hottest.entry(func).or_default().entry(f.line).or_default() += w;
                }
                let Some(file) = &funcs[func].file else {
                    continue;
                };
                let first = seen_lines.insert((file.clone(), f.line));
                if first || i == deepest {
                    if !files.contains_key(file) {
                        files.insert(file.clone(), Lines::new());
                    }
                    if let Some(lines) = files.get_mut(file) {
                        let t = lines.entry(f.line as usize - 1).or_default();
                        if first {
                            t.total += w;
                        }
                        if i == deepest {
                            t.own += w;
                        }
                    }
                }
            }
        }
        for (func, lines) in hottest {
            let best = lines
                .iter()
                .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)));
            if let Some((line, _)) = best {
                funcs[func].line = *line as usize - 1;
            }
        }
        let calls =
            |stack: &[u32]| -> Vec<usize> { stack.iter().map(|f| of[*f as usize]).collect() };
        let tree = Tree::new(stacks.iter().map(|(s, w)| (calls(s), *w)));
        let mine = funcs.iter().any(|f| f.mine).then(|| {
            Tree::new(stacks.iter().filter_map(|(s, w)| {
                let all = calls(s);
                let first = all.iter().position(|f| funcs[*f].mine)?;
                Some((all[first..].to_vec(), *w))
            }))
        });
        let mut profile = Profile {
            clock: raw.clock,
            seconds,
            samples: raw.samples,
            funcs,
            tree,
            mine,
            files,
        };
        profile.sort();
        profile
    }

    /// Puts the functions in order.
    fn sort(&mut self) {
        let mut order: Vec<usize> = (0..self.funcs.len()).collect();
        order.sort_by(|a, b| {
            let (a, b) = (&self.funcs[*a], &self.funcs[*b]);
            (b.time.own.total_cmp(&a.time.own))
                .then(b.time.total.total_cmp(&a.time.total))
                .then_with(|| (&a.name, &a.at).cmp(&(&b.name, &b.at)))
        });
        let mut new = vec![0; order.len()];
        for (to, from) in order.iter().enumerate() {
            new[*from] = to;
        }
        self.funcs = order.iter().map(|i| self.funcs[*i].clone()).collect();
        for tree in std::iter::once(&mut self.tree).chain(&mut self.mine) {
            for n in &mut tree.nodes {
                n.func = n.func.map(|f| new[f]);
            }
        }
    }

    /// The lines of the project's files, the slowest first.
    pub fn slowest_lines(&self) -> Vec<(&Path, usize, LineTime)> {
        let mine: HashSet<&Path> = self
            .funcs
            .iter()
            .filter(|f| f.mine)
            .filter_map(|f| f.file.as_deref())
            .collect();
        let mut out: Vec<(&Path, usize, LineTime)> = self
            .files
            .iter()
            .filter(|(p, _)| mine.contains(p.as_path()))
            .flat_map(|(p, lines)| lines.iter().map(|(l, t)| (p.as_path(), *l, *t)))
            .collect();
        out.sort_by(|a, b| {
            (b.2.own.total_cmp(&a.2.own))
                .then(b.2.total.total_cmp(&a.2.total))
                .then_with(|| (a.0, a.1).cmp(&(b.0, b.1)))
        });
        out
    }
}

impl Tree {
    fn new(stacks: impl Iterator<Item = (Vec<usize>, f64)>) -> Tree {
        let root = Node {
            func: None,
            parent: 0,
            depth: 0,
            children: Vec::new(),
            time: LineTime::default(),
        };
        let mut nodes = vec![root];
        let mut known: HashMap<(usize, usize), usize> = HashMap::new();
        for (stack, w) in stacks {
            let mut at = 0;
            nodes[0].time.total += w;
            for func in stack {
                let next = *known.entry((at, func)).or_insert_with(|| {
                    let i = nodes.len();
                    let depth = nodes[at].depth + 1;
                    nodes[at].children.push(i);
                    nodes.push(Node {
                        func: Some(func),
                        parent: at,
                        depth,
                        children: Vec::new(),
                        time: LineTime::default(),
                    });
                    i
                });
                at = next;
                nodes[at].time.total += w;
            }
            nodes[at].time.own += w;
        }
        let totals: Vec<f64> = nodes.iter().map(|n| n.time.total).collect();
        for n in &mut nodes {
            n.children
                .sort_by(|a, b| totals[*b].total_cmp(&totals[*a]).then(a.cmp(b)));
        }
        let depth = nodes.iter().map(|n| n.depth).max().unwrap_or(0);
        Tree { nodes, depth }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(name: &str, file: &str, line: u32) -> RawFrame {
        RawFrame {
            name: name.into(),
            file: file.into(),
            line,
            start: 0,
        }
    }

    #[test]
    fn times_of_functions_lines_and_calls() {
        let dir = std::env::temp_dir().join(format!("nex-profile-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.py");
        std::fs::write(&path, "\n\n\n\n\n").unwrap();
        let file = path.display().to_string();
        let mut raw = Raw::new(Clock::Cpu);
        let runner = raw.frame(frame("runner", "/usr/lib/runner.py", 9));
        let main = raw.frame(frame("main", &file, 1));
        let f3 = raw.frame(frame("f", &file, 3));
        let f4 = raw.frame(frame("f", &file, 4));
        let sin = raw.frame(frame("sin", "/usr/lib/math.c", 7));
        raw.add(vec![runner, main, f3], 1.0, 1);
        // f calls itself: line 3 and f are not counted twice
        raw.add(vec![runner, main, f3, f3, f4], 1.5, 1);
        raw.add(vec![runner, main, f3, f3, f4, sin], 0.5, 1);
        raw.add(vec![runner], 0.5, 1);
        let p = Profile::new(&raw, &dir);
        assert_eq!(p.seconds, 3.5);
        assert_eq!(p.samples, 4);
        let f = &p.funcs[0];
        assert_eq!((f.name.as_str(), f.mine, f.line), ("f", true, 2));
        assert_eq!((f.time.own, f.time.total), (2.5, 3.0));
        let lines = &p.files[&path];
        assert_eq!((lines[&2].own, lines[&2].total), (1.0, 3.0));
        assert_eq!((lines[&3].own, lines[&3].total), (2.0, 2.0));
        assert_eq!((lines[&0].own, lines[&0].total), (0.0, 3.0));
        let slow = p.slowest_lines();
        assert_eq!((slow[0].1, slow[1].1, slow.len()), (3, 2, 3));
        // all of it, and from the project's code on
        assert_eq!(p.tree.nodes[0].time.total, 3.5);
        let first = p.tree.nodes[0].children[0];
        assert_eq!(p.funcs[p.tree.nodes[first].func.unwrap()].name, "runner");
        let mine = p.mine.as_ref().unwrap();
        assert_eq!(mine.nodes[0].time.total, 3.0);
        assert_eq!(mine.depth, 5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn programs_are_merged() {
        let mut a = Raw::new(Clock::Cpu);
        let f = a.frame(frame("f", "", 0));
        a.add(vec![f], 1.0, 1);
        let mut b = Raw::new(Clock::Wall);
        let g = b.frame(frame("g", "", 0));
        let f = b.frame(frame("f", "", 0));
        b.add(vec![g, f], 2.0, 1);
        b.add(vec![f], 3.0, 1);
        a.merge(b);
        assert_eq!(a.frames.len(), 2);
        assert_eq!(a.stacks[&vec![0]], 4.0);
        assert_eq!(a.stacks[&vec![1, 0]], 2.0);
        assert_eq!((a.samples, a.clock), (3, Clock::Wall));
    }
}

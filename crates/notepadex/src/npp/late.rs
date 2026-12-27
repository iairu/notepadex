//! What NotepadEX has for a plugin in a process of its own to do, in order.
//!
//! NotepadEX does not hand it over: that would wait for a plugin that is
//! busy. It keeps it here and leaves a message; the plugin fetches all of it
//! when it comes to that ([`super::link`], [`super::apart`]).

use super::wire::{Reader, Writer};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// More bytes than this do not wait: NotepadEX waits for the plugin then.
const MOST: usize = 64 << 20;

/// A message can get lost where a plugin throws away what it does not know:
/// after this time another one is left.
const AGAIN: Duration = Duration::from_secs(1);

/// Whether something need not be done twice in a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Once {
    /// It is done each time.
    No,
    /// The same one that waits already is done now instead.
    Same,
    /// So is any other of its kind.
    Kind,
}

/// Something to do.
#[derive(Debug, PartialEq)]
pub struct Task {
    pub kind: usize,
    /// The number of the call that waits for it; 0 when none does.
    pub id: usize,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Queue {
    tasks: VecDeque<Task>,
    /// The bytes of the tasks.
    size: usize,
    /// The plugin fetched some and did not come back for more yet.
    busy: bool,
    /// It did not get done in the time a frame has for it.
    behind: bool,
    /// When it was told that there is something.
    told: Option<Instant>,
}

impl Queue {
    /// Adds a task. True when the plugin has to be told of it.
    pub fn push(&mut self, task: Task, once: Once, now: Instant) -> bool {
        if once != Once::No {
            let size = &mut self.size;
            self.tasks.retain(|t| {
                let same = t.kind == task.kind
                    && t.id == 0
                    && (once == Once::Kind || t.bytes == task.bytes);
                if same {
                    *size -= t.bytes.len();
                }
                !same
            });
        }
        self.size += task.bytes.len();
        self.tasks.push_back(task);
        let tell = self.told.is_none_or(|at| now.duration_since(at) > AGAIN);
        if tell {
            self.told = Some(now);
        }
        tell
    }

    /// The plugin comes for all there is. Nothing: it has done the rest.
    pub fn fetch(&mut self) -> Vec<Task> {
        self.busy = !self.tasks.is_empty();
        self.behind &= self.busy;
        self.told = None;
        self.size = 0;
        self.tasks.drain(..).collect()
    }

    /// Whether the plugin has fetched all of it.
    pub fn is_fetched(&self) -> bool {
        self.tasks.is_empty()
    }

    /// Whether the plugin has done all of it.
    pub fn is_done(&self) -> bool {
        self.tasks.is_empty() && !self.busy
    }

    pub fn is_full(&self) -> bool {
        self.size > MOST
    }

    /// The time for it is over: if it is not done, no frame waits for this
    /// plugin until it is.
    pub fn time_is_over(&mut self) {
        self.behind = !self.is_done();
    }

    pub fn is_behind(&self) -> bool {
        self.behind
    }
}

pub fn pack(tasks: &[Task]) -> Vec<u8> {
    let add = |w: Writer, t: &Task| {
        let w = w.number(t.kind as isize).number(t.id as isize);
        w.bytes(&t.bytes)
    };
    tasks.iter().fold(Writer::default(), add).0
}

pub fn unpack(bytes: &[u8]) -> Vec<Task> {
    let mut r = Reader(bytes);
    std::iter::from_fn(|| {
        Some(Task {
            kind: r.number()? as usize,
            id: r.number()? as usize,
            bytes: r.bytes()?.to_vec(),
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(kind: usize, id: usize, bytes: &[u8]) -> Task {
        let bytes = bytes.to_vec();
        Task { kind, id, bytes }
    }

    #[test]
    fn tasks_are_fetched_in_order() {
        let mut q = Queue::default();
        let now = Instant::now();
        assert!(q.is_done());
        assert!(q.push(task(3, 0, b"a"), Once::No, now));
        assert!(!q.push(task(3, 0, b"a"), Once::No, now), "it was told");
        assert!(!q.push(task(5, 7, b""), Once::No, now));
        assert!(q.push(task(3, 0, b"b"), Once::No, now + AGAIN * 2));
        let all = q.fetch();
        let expected = [
            task(3, 0, b"a"),
            task(3, 0, b"a"),
            task(5, 7, b""),
            task(3, 0, b"b"),
        ];
        assert_eq!(all, expected);
        assert_eq!(unpack(&pack(&all)), all);
        assert!(q.is_fetched() && !q.is_done(), "it works on them");
        assert!(q.push(task(3, 0, b"c"), Once::No, now), "told once more");
        assert_eq!(q.fetch().len(), 1);
        assert!(q.fetch().is_empty() && q.is_done());
    }

    #[test]
    fn some_tasks_are_done_once() {
        let mut q = Queue::default();
        let now = Instant::now();
        for n in [b"1", b"2"] {
            q.push(task(9, 0, n), Once::Kind, now);
            q.push(task(3, 0, b"moved"), Once::Same, now);
            q.push(task(3, 0, n), Once::Same, now);
        }
        let expected = [
            task(3, 0, b"1"),
            task(9, 0, b"2"),
            task(3, 0, b"moved"),
            task(3, 0, b"2"),
        ];
        assert_eq!(q.size, 8);
        assert_eq!(q.fetch(), expected);
    }

    #[test]
    fn a_plugin_that_is_behind_catches_up() {
        let mut q = Queue::default();
        q.time_is_over();
        assert!(!q.is_behind(), "nothing to do");
        q.push(task(3, 0, &[0; 9]), Once::No, Instant::now());
        q.time_is_over();
        assert!(q.is_behind() && !q.is_full());
        q.fetch();
        assert!(q.is_behind(), "it works on it");
        q.fetch();
        assert!(!q.is_behind());
        q.push(task(3, 0, &vec![0; MOST + 1]), Once::No, Instant::now());
        assert!(q.is_full());
        q.fetch();
        assert!(!q.is_full());
    }

    #[test]
    fn broken_messages_end() {
        let bytes = pack(&[task(3, 0, b"abc"), task(3, 0, b"def")]);
        assert_eq!(unpack(&bytes[..bytes.len() - 1]).len(), 1);
    }
}

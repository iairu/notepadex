//! Tasks that run others first: `depends_on` in `tasks.json`. A run is a
//! task and all it depends on, each started once what it needs is done.
//! When one fails, those that need it do not run.

use super::{Ended, Resolved};
use crate::app::App;

#[derive(Debug, Clone, PartialEq)]
enum State {
    Waiting,
    /// With the id it ends with.
    Running(u64),
    Done,
    Failed,
    /// Not run, as the task of this label failed.
    Left(String),
}

#[derive(Debug, Clone)]
pub struct Job {
    task: Resolved,
    /// The jobs that come first: they are before it in the list.
    needs: Vec<usize>,
    state: State,
}

struct Run {
    id: u64,
    /// The task asked for is the last.
    jobs: Vec<Job>,
}

#[derive(Default)]
pub struct Runs {
    runs: Vec<Run>,
    last_id: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Runs {
    /// The number of the run begun last.
    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    pub fn busy(&self) -> bool {
        !self.runs.is_empty()
    }
}

/// The jobs of `task`: it and what it depends on among `others`, each
/// once. `one_at_a_time`: no two together, whatever they say.
pub fn plan(task: &Resolved, others: &[Resolved], one_at_a_time: bool) -> Result<Vec<Job>, String> {
    struct Plan<'a> {
        others: &'a [Resolved],
        jobs: Vec<Job>,
        /// The tasks on the way to the one looked at.
        way: Vec<String>,
        one_at_a_time: bool,
    }
    impl Plan<'_> {
        /// Adds `task`, to run after the jobs `after`.
        fn add(&mut self, task: &Resolved, after: &[usize]) -> Result<usize, String> {
            if self.way.contains(&task.label) {
                return Err(format!("Task \"{}\" depends on itself", task.label));
            }
            if let Some(i) = self.jobs.iter().position(|j| j.task.label == task.label) {
                return Ok(i);
            }
            self.way.push(task.label.clone());
            let mut before = after.to_vec();
            let mut needs = after.to_vec();
            for label in &task.depends_on {
                let others = self.others;
                let Some(other) = others.iter().find(|t| t.label == *label) else {
                    return Err(format!(
                        "Task \"{}\" depends on \"{label}\", which is no task for this document",
                        task.label
                    ));
                };
                let i = self.add(other, &before)?;
                needs.push(i);
                if task.in_sequence || self.one_at_a_time {
                    before.push(i);
                }
            }
            self.way.pop();
            needs.sort_unstable();
            needs.dedup();
            self.jobs.push(Job {
                task: task.clone(),
                needs,
                state: State::Waiting,
            });
            Ok(self.jobs.len() - 1)
        }
    }
    let mut plan = Plan {
        others,
        jobs: Vec::new(),
        way: Vec::new(),
        one_at_a_time,
    };
    plan.add(task, &[])?;
    Ok(plan.jobs)
}

/// The jobs of `steps`, one after the other.
#[cfg(not(target_arch = "wasm32"))]
pub fn in_a_row(steps: Vec<Resolved>) -> Vec<Job> {
    let job = |(i, task): (usize, Resolved)| Job {
        task,
        needs: i.checked_sub(1).into_iter().collect(),
        state: State::Waiting,
    };
    steps.into_iter().enumerate().map(job).collect()
}

/// What is to be done with a job that waits.
#[derive(Debug, PartialEq)]
enum Next {
    Wait,
    Start,
    Leave(String),
}

/// `rested`: whether a job that goes on running has done its work for now.
fn next(jobs: &[Job], i: usize, rested: &dyn Fn(&Job) -> bool) -> Next {
    let mut next = Next::Start;
    for j in jobs[i].needs.iter().map(|n| &jobs[*n]) {
        match &j.state {
            State::Done => {}
            State::Failed => return Next::Leave(j.task.label.clone()),
            State::Left(why) => return Next::Leave(why.clone()),
            State::Running(_) if j.task.background && rested(j) => {}
            State::Running(_) | State::Waiting => next = Next::Wait,
        }
    }
    next
}

/// Whether a background task has done its work for now: when it tells, else
/// from the start.
fn rested(app: &App, job: &Job) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if let State::Running(id) = job.state {
        let rules = crate::build_errors::Rules::new(&job.task.problem_matcher);
        if rules.is_ok_and(|r| r.tells_end()) {
            return crate::build_errors::rested(app, id);
        }
    }
    let _ = (app, job);
    true
}

/// Whether a task started with `id` is still there: its terminal can be
/// closed.
fn alive(app: &App, id: u64) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return crate::terminal::task_screen(app, id).is_some();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        super::web::is_current(id)
    }
}

/// Starts a run. Whether its first tasks could start.
pub fn begin(app: &mut App, ctx: &egui::Context, mut jobs: Vec<Job>) -> bool {
    // the active file's Python environment, activated for all of them: by
    // the time the last one starts another file may be in front
    #[cfg(not(target_arch = "wasm32"))]
    for (k, v) in super::project_vars(app) {
        for j in &mut jobs {
            if !j.task.env.iter().any(|(e, _)| *e == k) {
                j.task.env.push((k.clone(), v.clone()));
            }
        }
    }
    let runs = &mut app.tasks.runs;
    runs.last_id += 1;
    let mut run = Run {
        id: runs.last_id,
        jobs: std::mem::take(&mut jobs),
    };
    let ok = step(app, ctx, &mut run);
    if !over(&run) {
        app.tasks.runs.runs.push(run);
    }
    ok
}

fn over(run: &Run) -> bool {
    let busy = |j: &Job| matches!(j.state, State::Waiting | State::Running(_));
    !run.jobs.iter().any(busy)
}

/// Starts the jobs of `run` that can start. False when one could not.
fn step(app: &mut App, ctx: &egui::Context, run: &mut Run) -> bool {
    let mut ok = true;
    // what a job needs is before it
    for i in 0..run.jobs.len() {
        if run.jobs[i].state != State::Waiting {
            continue;
        }
        run.jobs[i].state = match next(&run.jobs, i, &|j| rested(app, j)) {
            Next::Wait => State::Waiting,
            Next::Leave(why) => {
                if i + 1 == run.jobs.len() {
                    let label = &run.jobs[i].task.label;
                    app.notify(
                        ctx,
                        format!("Task \"{label}\" did not run, as \"{why}\" failed"),
                    );
                }
                State::Left(why)
            }
            // it only runs others
            Next::Start if run.jobs[i].task.command.is_empty() => State::Done,
            Next::Start => match super::start(app, ctx, run.id, &run.jobs[i].task) {
                Ok(id) => State::Running(id),
                Err(e) => {
                    app.notify(ctx, e);
                    ok = false;
                    State::Failed
                }
            },
        };
    }
    ok
}

/// Once a frame: the tasks that `ended`, and those that can start now.
pub fn advance(app: &mut App, ctx: &egui::Context, ended: Vec<Ended>) {
    let mut runs = std::mem::take(&mut app.tasks.runs.runs);
    for (id, label, code) in ended {
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::build_errors::ended(app, id);
            crate::profiler::ended(app, ctx, id);
        }
        // one that another waits for only says so when it fails
        let mut quiet = false;
        for run in &mut runs {
            let last = run.jobs.len() - 1;
            for (i, j) in run.jobs.iter_mut().enumerate() {
                if j.state == State::Running(id) {
                    j.state = match code {
                        0 => State::Done,
                        _ => State::Failed,
                    };
                    quiet |= i != last;
                }
            }
        }
        match code {
            0 if quiet => {}
            0 => app.notify(ctx, crate::said!("Task \"{label}\" finished")),
            _ if crate::platform::IS_WEB => {
                app.notify(ctx, crate::said!("Task \"{label}\" failed"))
            }
            _ => app.notify(
                ctx,
                format!("Task \"{label}\" failed with exit code {code}"),
            ),
        }
    }
    for run in &mut runs {
        for j in &mut run.jobs {
            if matches!(j.state, State::Running(id) if !alive(app, id)) {
                j.state = State::Failed;
            }
        }
        step(app, ctx, run);
    }
    #[cfg(not(target_arch = "wasm32"))]
    for r in runs.iter().filter(|r| over(r)) {
        let ok = r.jobs.iter().all(|j| j.state == State::Done);
        crate::python_packages::ended(app, ctx, r.id, ok);
    }
    runs.retain(|r| !over(r));
    // (nothing starts a run meanwhile, but none is to be lost)
    runs.append(&mut app.tasks.runs.runs);
    app.tasks.runs.runs = runs;
}

#[cfg(test)]
mod tests {
    use super::super::{resolve, Context, TaskDef};
    use super::*;

    fn task(label: &str, depends_on: &[&str], in_sequence: bool) -> Resolved {
        let def = TaskDef {
            label: label.into(),
            command: "x".into(),
            depends_on: depends_on.iter().map(|d| d.to_string()).collect(),
            in_sequence,
            ..Default::default()
        };
        resolve(&def, &Context::new()).unwrap()
    }

    /// The labels of the jobs, each with those it needs.
    fn needs(jobs: &[Job]) -> Vec<(String, String)> {
        jobs.iter()
            .map(|j| {
                let n = j.needs.iter().map(|n| jobs[*n].task.label.as_str());
                (j.task.label.clone(), n.collect::<Vec<_>>().join(" "))
            })
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        let own = |(a, b): &(&str, &str)| (a.to_string(), b.to_string());
        list.iter().map(own).collect()
    }

    #[test]
    fn what_runs_after_what() {
        let others = [
            task("a", &["c"], true),
            task("b", &["c", "d"], false),
            task("c", &[], true),
            task("d", &[], true),
        ];
        // one after the other, with what they need; c only once
        let jobs = plan(&task("all", &["a", "b"], true), &others, false).unwrap();
        assert_eq!(
            needs(&jobs),
            pairs(&[
                ("c", ""),
                ("a", "c"),
                ("d", "a"),
                ("b", "c a d"),
                ("all", "a b")
            ])
        );
        // all at once
        let jobs = plan(&task("all", &["c", "d"], false), &others, false).unwrap();
        assert_eq!(needs(&jobs), pairs(&[("c", ""), ("d", ""), ("all", "c d")]));
        // but not in the web app
        let jobs = plan(&task("all", &["c", "d"], false), &others, true).unwrap();
        assert_eq!(
            needs(&jobs),
            pairs(&[("c", ""), ("d", "c"), ("all", "c d")])
        );
    }

    #[test]
    fn circles_and_missing_tasks() {
        let others = [task("a", &["b"], true), task("b", &["a"], true)];
        let e = plan(&others[0], &others, false).unwrap_err();
        assert!(e.contains("depends on itself"), "{e}");
        let e = plan(&task("x", &["nowhere"], true), &others, false).unwrap_err();
        assert!(e.contains("\"nowhere\""), "{e}");
    }

    #[test]
    fn one_that_fails_stops_the_others() {
        let others = [task("a", &[], true), task("b", &[], true)];
        let mut jobs = plan(&task("all", &["a", "b"], true), &others, false).unwrap();
        let never = |_: &Job| false;
        assert_eq!(next(&jobs, 0, &never), Next::Start);
        assert_eq!(next(&jobs, 1, &never), Next::Wait);
        jobs[0].state = State::Running(1);
        assert_eq!(next(&jobs, 1, &never), Next::Wait);
        // one that goes on running is not waited for once it rests
        jobs[0].task.background = true;
        assert_eq!(next(&jobs, 1, &|_| true), Next::Start);
        jobs[0].state = State::Failed;
        assert_eq!(next(&jobs, 1, &never), Next::Leave("a".into()));
        jobs[1].state = State::Left("a".into());
        assert_eq!(next(&jobs, 2, &never), Next::Leave("a".into()));
    }
}

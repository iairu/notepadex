//! The benchmark run: with `NOTEPADEX_BENCH=result.json` the program
//! measures itself on the files it was opened with, writes what it found
//! and quits. `bench/run.py` starts it on the documents it is compared by
//! and puts the numbers side by side.
//!
//! The steps, one after the other:
//!
//! 1. Startup: from the launch to the end of the first frame.
//! 2. Idle: nothing is touched; the frames drawn and the processor time
//!    spent are counted.
//! 3. Typing in the middle of the document, a character a frame.
//! 4. The rest after it, when the work that waited is made up for: its
//!    longest frame is how long a key pressed then has to wait.
//! 5. Moving the caret down with the arrow key, a line a frame.
//! 6. Scrolling with the mouse wheel, three lines a frame.
//! 7. Erasing with Backspace, a character a frame.
//! 8. Pasting [`PASTED`] lines, and undoing that, by turns.
//! 9. Typing at [`CARETS`] carets at once.
//! 10. Typing in a document changed in [`EDITS`] places, as after a long
//!     session or a Replace All.
//! 11. With several files open: going to the next tab, a tab a frame.
//!
//! The time of a frame is that of NotepadEX's own code, from the input it
//! gets to the shapes it hands to egui. Drawing them is left out: it
//! measures the graphics card (or the lack of one, on a build server).

use crate::app::App;
use egui::{pos2, vec2, Event, Key, Modifiers, RawInput};
use std::time::{Duration, Instant};

/// Seconds for the work after a start (parsing, reading folders...).
const SETTLE: f64 = 3.0;
/// Seconds the idle window is watched.
const IDLE: f64 = 5.0;
/// Frames of each of the other steps.
const FRAMES: usize = 200;
/// Seconds a step takes at most: slow frames are fewer.
const LONGEST: f64 = 5.0;
/// Lines a paste brings.
const PASTED: usize = 500;
/// Carets of a multiple selection.
const CARETS: usize = 100;
/// Places changed before the last step.
const EDITS: usize = 4000;
/// Seconds of the rest after typing.
const REST: f64 = 1.0;
/// What is typed, over and over.
const TYPED: &str = "let value = compute(index, 42); // note\n";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Settle,
    Idle,
    Typing,
    Rest,
    Caret,
    Scrolling,
    Erasing,
    Pasting,
    Carets,
    Edited,
    Switching,
}

impl Step {
    /// What the times of its frames are called, and the step after it.
    fn timed(self) -> Option<(&'static str, Option<Step>)> {
        Some(match self {
            Step::Settle | Step::Idle => return None,
            Step::Typing => ("typing", Some(Step::Rest)),
            Step::Rest => ("rest", Some(Step::Caret)),
            Step::Caret => ("caret", Some(Step::Scrolling)),
            Step::Scrolling => ("scrolling", Some(Step::Erasing)),
            Step::Erasing => ("erasing", Some(Step::Pasting)),
            Step::Pasting => ("pasting", Some(Step::Carets)),
            Step::Carets => ("carets", Some(Step::Edited)),
            Step::Edited => ("edited", Some(Step::Switching)),
            Step::Switching => ("switching", None),
        })
    }
}

pub struct Bench {
    out: std::path::PathBuf,
    step: Step,
    /// When the step began and the processor time spent by then.
    began: (Instant, Option<f64>),
    /// Frames of the step so far.
    frames: usize,
    /// When the input of the frame being drawn came in.
    frame_began: Option<Instant>,
    /// Milliseconds of the frames of the step.
    times: Vec<f64>,
    result: serde_json::Map<String, serde_json::Value>,
}

/// The benchmark, when this run is one.
pub fn start() -> Option<Box<Bench>> {
    let out = std::env::var_os("NOTEPADEX_BENCH")?;
    Some(Box::new(Bench {
        out: out.into(),
        step: Step::Settle,
        began: (Instant::now(), None),
        frames: 0,
        frame_began: None,
        times: Vec::new(),
        result: Default::default(),
    }))
}

/// Before each frame: the input the step makes.
pub fn input(app: &mut App, raw: &mut RawInput) {
    let Some(b) = app.bench.as_mut() else {
        return;
    };
    b.frame_began = Some(Instant::now());
    let key = |key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    match b.step {
        Step::Settle | Step::Idle | Step::Rest => {}
        Step::Switching => {
            let next = (app.active + 1) % app.tabs.len();
            app.activate(next);
        }
        Step::Erasing => raw.events.push(key(Key::Backspace)),
        Step::Pasting if b.frames.is_multiple_of(2) => {
            let text = "    let pasted = values.iter().sum::<u32>();\n".repeat(PASTED);
            raw.events.push(Event::Paste(text));
        }
        Step::Pasting => {
            raw.events.push(Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL | Modifiers::COMMAND,
            });
        }
        Step::Typing | Step::Carets | Step::Edited => {
            let c = TYPED.as_bytes()[b.frames % TYPED.len()] as char;
            raw.events.push(match c {
                '\n' => key(Key::Enter),
                c => Event::Text(c.to_string()),
            });
        }
        Step::Caret => raw.events.push(key(Key::ArrowDown)),
        Step::Scrolling => {
            let area = app.views.area;
            raw.events
                .push(Event::PointerMoved(pos2(area.center().x, area.center().y)));
            raw.events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, -3.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            });
        }
    }
}

/// After each frame: its time, and the next step when this one is over.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(mut b) = app.bench.take() else {
        return;
    };
    let took = b.frame_began.take().map(|t| t.elapsed());
    let since = b.began.0.elapsed().as_secs_f64();
    match b.step {
        Step::Settle => {
            if b.frames == 0 {
                let ms = crate::startup::elapsed().unwrap_or(0.0) * 1000.0;
                b.put("startup_ms", ms);
                follow(app);
                b.began.0 = Instant::now();
                wake(ctx, SETTLE);
            }
            b.frames += 1;
            if b.frames > 1 && since >= SETTLE {
                b.put("startup_frames", b.frames as f64);
                b.memory("memory_mb");
                b.next(Step::Idle);
                wake(ctx, IDLE);
            }
        }
        Step::Idle => {
            b.frames += 1;
            if since >= IDLE {
                b.put("idle_frames_per_s", (b.frames - 1) as f64 / since);
                if let (Some(a), Some(z)) = (b.began.1, processor_seconds()) {
                    b.put("idle_cpu_percent", (z - a) / since * 100.0);
                }
                middle(app);
                b.next(Step::Typing);
                app.bench = Some(b);
                ctx.request_repaint();
                return;
            }
        }
        step => {
            let (name, next) = step.timed().expect("the others are above");
            b.frames += 1;
            // the first one also jumps to where the step works
            if b.frames > 1 {
                b.times.extend(took.map(|t| t.as_secs_f64() * 1000.0));
            }
            let over = match step {
                Step::Rest => since >= REST,
                _ => b.frames >= FRAMES || since >= LONGEST,
            };
            if over {
                b.frame_times(name);
                // one document: there is no other tab to go to
                let next = next.filter(|n| *n != Step::Switching || app.tabs.len() > 1);
                let Some(next) = next else {
                    b.memory("memory_after_mb");
                    let text = serde_json::Value::Object(b.result).to_string();
                    let saved = std::fs::write(&b.out, text);
                    std::process::exit(if saved.is_ok() { 0 } else { 1 });
                };
                match next {
                    Step::Erasing => middle(app),
                    Step::Carets => carets(app),
                    Step::Edited => {
                        edit_everywhere(app);
                        middle(app);
                    }
                    _ => {}
                }
                b.next(next);
            }
            ctx.request_repaint();
        }
    }
    app.bench = Some(b);
}

/// View > Monitoring for the open `.tail` files.
fn follow(app: &mut App) {
    for tab in &mut app.tabs {
        let path = tab.doc.path.as_deref();
        if path.is_some_and(|p| p.extension().is_some_and(|e| e == "tail")) {
            tab.view.monitoring = true;
            tab.view.read_only = true;
        }
    }
}

/// Puts the caret in the middle of the document, in the editor.
fn middle(app: &mut App) {
    let tab = app.tab();
    let line = tab.doc.len_lines() / 2;
    let at = tab.doc.line_start(line);
    tab.doc.set_caret(at, false);
    tab.view.reveal_caret = true;
    tab.view.focus = true;
}

/// A caret on each of [`CARETS`] lines from the middle on.
fn carets(app: &mut App) {
    middle(app);
    let doc = &mut app.tab().doc;
    let first = doc.line_of(doc.sel.caret);
    let last = (first + CARETS).min(doc.len_lines());
    let at = |line| {
        let caret = doc.line_start(line);
        nex_core::Selection {
            anchor: caret,
            caret,
        }
    };
    let others = (first + 1..last).map(at).collect();
    doc.set_selections(at(first), others);
}

/// Changes a line in each of [`EDITS`] places, or all there are.
fn edit_everywhere(app: &mut App) {
    let doc = &mut app.tab().doc;
    let step = (doc.len_lines() / EDITS).max(2);
    doc.begin_undo_group();
    for line in (0..doc.len_lines()).step_by(step) {
        let at = doc.line_start(line);
        doc.replace_range(at, at, " ");
    }
    doc.end_undo_group();
}

impl Bench {
    fn next(&mut self, step: Step) {
        self.step = step;
        self.began = (Instant::now(), processor_seconds());
        self.frames = 0;
        self.times.clear();
    }

    fn put(&mut self, name: &str, value: f64) {
        let value = (value * 1000.0).round() / 1000.0;
        self.result.insert(name.to_string(), value.into());
    }

    fn memory(&mut self, name: &str) {
        if let Some(mb) = memory_mb() {
            self.put(name, mb);
        }
    }

    /// The middle frame, the slow ones (1 in 20 is slower) and the slowest.
    fn frame_times(&mut self, name: &str) {
        let mut t = std::mem::take(&mut self.times);
        t.sort_by(f64::total_cmp);
        self.put(&format!("{name}_ms"), percentile(&t, 0.5));
        self.put(&format!("{name}_p95_ms"), percentile(&t, 0.95));
        self.put(&format!("{name}_max_ms"), percentile(&t, 1.0));
    }
}

/// The value `share` of the sorted `values` are at or below.
fn percentile(values: &[f64], share: f64) -> f64 {
    let at = (values.len() as f64 * share).ceil() as usize;
    values
        .get(at.saturating_sub(1))
        .copied()
        .unwrap_or_default()
}

/// Draws a frame in `seconds`. A thread waits, not egui: asked to repaint
/// later, egui could merge it with what the program asks for itself.
fn wake(ctx: &egui::Context, seconds: f64) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs_f64(seconds + 0.01));
        ctx.request_repaint();
    });
}

/// Processor time of this process, all threads.
#[cfg(target_os = "linux")]
fn processor_seconds() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // the name in parentheses may hold spaces
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let ticks: u64 = fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?;
    Some(ticks as f64 / 100.0)
}

/// Memory of this process that is in RAM.
#[cfg(target_os = "linux")]
fn memory_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    let kb: f64 = line.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb / 1024.0)
}

#[cfg(windows)]
fn processor_seconds() -> Option<f64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut t = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    let [created, ended, kernel, user] = &mut t;
    // SAFETY: four valid places for the times of this process
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), created, ended, kernel, user) };
    let seconds =
        |f: &FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    (ok != 0).then(|| seconds(kernel) + seconds(user))
}

#[cfg(windows)]
fn memory_mb() -> Option<f64> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: plain numbers, for which zero is a value
    let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: a valid place of the size that is passed
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.cb) };
    (ok != 0).then(|| m.WorkingSetSize as f64 / (1024.0 * 1024.0))
}

/// A column `ps` prints for this process.
#[cfg(not(any(target_os = "linux", windows)))]
fn ps(column: &str) -> Option<String> {
    let id = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", &format!("{column}="), "-p", &id])
        .output()
        .ok()?;
    Some(String::from_utf8(out.stdout).ok()?.trim().to_string())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn processor_seconds() -> Option<f64> {
    // minutes:seconds, with hours before them after an hour
    ps("time")?.split(':').try_fold(0.0, |sum, part| {
        Some(sum * 60.0 + part.parse::<f64>().ok()?)
    })
}

#[cfg(not(any(target_os = "linux", windows)))]
fn memory_mb() -> Option<f64> {
    Some(ps("rss")?.parse::<f64>().ok()? / 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles() {
        let v: Vec<f64> = (1..=200).map(f64::from).collect();
        assert_eq!(percentile(&v, 0.5), 100.0);
        assert_eq!(percentile(&v, 0.95), 190.0);
        assert_eq!(percentile(&[7.0], 0.95), 7.0);
        assert_eq!(percentile(&[], 0.5), 0.0);
    }

    #[test]
    fn this_process_is_measured() {
        assert!(memory_mb().is_some_and(|mb| mb > 1.0));
        assert!(processor_seconds().is_some_and(|s| s >= 0.0));
    }
}

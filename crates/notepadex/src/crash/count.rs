//! "Count This Crash" in the Crash Reports window: one press sends three words
//! about a report to notepadex.com, so that the developer sees which release
//! fails and where. The window shows them before.
//!
//! * the version that failed,
//! * the system,
//! * the function that failed, or the place in NotepadEX's source when the
//!   report has no name for it.
//!
//! Nothing is ever sent without that press, and a report is counted once: a
//! line is added to it. The other side is website/api/crash.js.

use std::path::Path;

const COUNTER: &str = "https://www.notepadex.com/api/crash/";
/// Begins the line of a report that was counted.
const COUNTED: &str = "Counted: ";
/// The most characters of a function that the counter takes.
const LONGEST: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Crash {
    pub version: String,
    pub system: String,
    pub function: String,
}

impl Crash {
    /// What is sent about the report `text`; None when it does not say enough.
    pub fn of(text: &str) -> Option<Crash> {
        // what follows is the call stack and other text
        let head = text.split("\n\nCall stack").next().unwrap_or_default();
        let field = |name: &str| {
            let line = head.lines().find_map(|l| l.strip_prefix(name));
            line.map(str::trim).filter(|v| !v.is_empty())
        };
        let place = field("Place:")?;
        let function = if place.starts_with('+') {
            // a fault outside of Rust: its code, and the file that it was in
            field("Error:")?.strip_prefix("exception ")?.to_owned()
        } else {
            source(place)
        };
        let allowed = |c: char| c.is_ascii_alphanumeric() || "_:<>&,.()[]{}#*+$'~ /=-".contains(c);
        let function = function.chars().take(LONGEST);
        Some(Crash {
            version: field("Version:")?.to_owned(),
            system: field("System:")?.to_owned(),
            function: function.map(|c| if allowed(c) { c } else { '_' }).collect(),
        })
    }

    /// For the user, before it is sent.
    pub fn text(&self) -> String {
        format!("v{}, {}, {}", self.version, self.system, self.function)
    }

    /// Sends it, on another thread than the window's.
    pub fn send(&self) -> Result<(), String> {
        if crate::outside::kept_in("count a crash", &self.text()) {
            return Ok(());
        }
        let body = serde_json::json!({
            "version": self.version,
            "system": self.system,
            "function": self.function,
        });
        crate::update::agent()?
            .post(COUNTER)
            .set("User-Agent", "NotepadEX")
            .set("Content-Type", "application/json")
            .timeout(std::time::Duration::from_secs(20))
            .send_string(&body.to_string())
            .map(drop)
            .map_err(|e| match e {
                ureq::Error::Status(429, _) => "too many at once, try again in a minute".into(),
                ureq::Error::Status(code, _) => format!("notepadex.com answered {code}"),
                e => e.to_string(),
            })
    }
}

/// A place in the source without the folders of the computer that built it,
/// and without the column.
fn source(place: &str) -> String {
    let place = place.replace('\\', "/");
    // a freeze: "function (file:line)"
    if place.ends_with(')') {
        return place;
    }
    let after = |mark: &str| place.rfind(mark).map(|at| &place[at + mark.len()..]);
    let short = if let Some(package) = after("/registry/src/") {
        // the name of the registry's folder comes first
        package.split_once('/').map_or(package, |(_, p)| p)
    } else if let Some(at) = place.find("crates/").or_else(|| place.find("library/")) {
        &place[at..]
    } else {
        place.rsplit('/').next().unwrap_or_default()
    };
    let mut parts = short.splitn(3, ':');
    match (parts.next(), parts.next()) {
        (Some(file), Some(line)) => format!("{file}:{line}"),
        _ => short.to_owned(),
    }
}

pub fn is_counted(text: &str) -> bool {
    text.lines().any(|l| l.starts_with(COUNTED))
}

/// Takes note in the report that it was counted.
pub fn mark(report: &Path) {
    use std::io::Write as _;
    let file = std::fs::OpenOptions::new().append(true).open(report);
    if let Ok(mut file) = file {
        let _ = writeln!(file, "\n{COUNTED}{} UTC", super::report::time());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(error: &str, place: &str) -> String {
        format!(
            "NotepadEX crash report\n\nVersion: 0.6.20\nSystem: linux x86_64\nTime: 2026-12-30 14:00:00 UTC\n\
             Part: editor\nError: {error}\nPlace: {place}\nLast commands: 1 2\n\nCall stack:\n   0: a\n"
        )
    }

    #[test]
    fn sends_three_words() {
        let of = |error: &str, place: &str| Crash::of(&report(error, place)).map(|c| c.function);
        let ours = "crates/notepadex/src/app.rs:12:5";
        let c = Crash::of(&report("index out of bounds", ours)).unwrap();
        assert_eq!(
            c.text(),
            "v0.6.20, linux x86_64, crates/notepadex/src/app.rs:12"
        );
        for (place, want) in [
            (
                r"crates\notepadex\src\app.rs:12:5",
                "crates/notepadex/src/app.rs:12",
            ),
            (
                "~/.cargo/registry/src/index.crates.io-1949cf8c/egui-0.38.1/src/ui.rs:7:1",
                "egui-0.38.1/src/ui.rs:7",
            ),
            (
                r"C:\Users\ann\.cargo\registry\src\index.crates.io-1\a-1.0.0\src\b.rs:7:1",
                "a-1.0.0/src/b.rs:7",
            ),
            (
                "/rustc/0a1b/library/core/src/str/mod.rs:3:4",
                "library/core/src/str/mod.rs:3",
            ),
            ("/home/ann/secret/x.rs:3:4", "x.rs:3"),
            (
                "notepadex::compare::lines (crates/notepadex/src/compare.rs:8)",
                "notepadex::compare::lines (crates/notepadex/src/compare.rs:8)",
            ),
        ] {
            assert_eq!(of("x", place).as_deref(), Some(want));
        }
        // no Rust: the driver or a plugin
        let native = of("exception C0000005 in nvoglv64.dll", "+1A2B");
        assert_eq!(native.as_deref(), Some("C0000005 in nvoglv64.dll"));
        assert_eq!(of("x", ""), None);
        assert_eq!(of("x", &"é".repeat(300)), Some("_".repeat(LONGEST)));
        assert_eq!(Crash::of("nonsense"), None);
    }

    #[test]
    fn a_report_is_counted_once() {
        let name = format!("nex-count-{}.txt", std::process::id());
        let path = std::env::temp_dir().join(name);
        let text = report("x", "a.rs:1:1");
        std::fs::write(&path, &text).unwrap();
        assert!(!is_counted(&text));
        mark(&path);
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(is_counted(&after) && after.starts_with(&text));
        assert_eq!(Crash::of(&after), Crash::of(&text));
        let _ = std::fs::remove_file(&path);
    }
}

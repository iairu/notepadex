//! Macro > Convert Macro to Script: a recorded macro as a Lua script that
//! does the same, to change and extend.

use crate::find::Mode;
use crate::find_macro::FindStep;
use crate::macros::Step;
use crate::resources::cmd;
use crate::shortcuts;

/// A text as a Lua string.
pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 32 || c == '\x7f' => {
                // three digits: a digit may follow
                out.push_str(&format!("\\{:03}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `npp.search("replace_all", { find = "a", replace = "b", case = true })`
fn search(step: &FindStep) -> String {
    let mut options = Vec::new();
    for (key, text) in [
        ("find", &step.find),
        ("replace", &step.replace),
        ("folder", &step.folder),
        ("filters", &step.filters),
    ] {
        if !text.is_empty() {
            options.push(format!("{key} = {}", quote(text)));
        }
    }
    match step.mode {
        Mode::Normal => {}
        Mode::Extended => options.push("extended = true".into()),
        Mode::Regex => options.push("regex = true".into()),
    }
    options.extend(step.options().iter().map(|o| format!("{o} = true")));
    format!(
        "npp.search({}, {{ {} }})",
        quote(step.button.name()),
        options.join(", ")
    )
}

fn statement(step: &Step, command: &dyn Fn(i32) -> (String, String)) -> String {
    match step {
        Step::Text(t) => format!("editor:type({})", quote(t)),
        Step::Paste(t) => format!("editor:insert({})", quote(t)),
        Step::Cut => "editor:cut()".into(),
        Step::Find(f) => search(f),
        Step::Key(key, m) => {
            let keys = shortcuts::written(&egui::KeyboardShortcut::new(*m, *key));
            format!("editor:key({})", quote(&keys))
        }
        // what is on the clipboard then, not what was when recording
        Step::Command(cmd::IDM_EDIT_PASTE) => "editor:insert(npp.clipboard())".into(),
        Step::Command(cmd::IDM_EDIT_COPY) => "editor:copy()".into(),
        Step::Command(cmd::IDM_EDIT_CUT) => "editor:cut()".into(),
        Step::Command(id) => {
            let (name, title) = command(*id);
            let call = format!("npp.command({})", quote(&name));
            if title.is_empty() || title == name {
                call
            } else {
                format!("{call} -- {title}")
            }
        }
    }
}

/// The script of a macro. `command` gives a menu command's name for
/// `npp.command` and its title.
pub fn script(name: &str, steps: &[Step], command: &dyn Fn(i32) -> (String, String)) -> String {
    let title = name.replace(['\n', '\r'], " ");
    let mut out = format!("-- {title}: converted from a recorded macro.\n\n");
    out.push_str("local function macro()\n");
    let mut i = 0;
    while i < steps.len() {
        let line = statement(&steps[i], command);
        // the same key several times in a row
        let same = steps[i..].iter().take_while(|s| **s == steps[i]).count();
        if same > 2 && !matches!(steps[i], Step::Text(_)) {
            out.push_str(&format!("  for _ = 1, {same} do\n    {line}\n  end\n"));
            i += same;
        } else {
            out.push_str(&format!("  {line}\n"));
            i += 1;
        }
    }
    out.push_str("end\n\nmacro()\n\n");
    out.push_str("-- Ten times:               for _ = 1, 10 do macro() end\n");
    out.push_str("-- Until the end of file:   npp.until_end(macro)\n");
    out
}

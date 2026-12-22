//! View > Git > Use NotepadEX as Git's Merge Tool…: the lines of the git
//! configuration that make `git mergetool` and `git difftool` open
//! NotepadEX, shown before they are written.

use crate::app::App;

pub struct Setup {
    /// This program, as git's shell is told to run it.
    program: String,
    /// `git difftool` too.
    diff: bool,
    /// The tools set now, when they are others.
    others: Vec<String>,
}

/// A word for the POSIX shell git runs tools in (on Windows too, where the
/// path is written with slashes).
fn quoted(path: &str, windows: bool) -> String {
    let path = if windows {
        path.trim_start_matches(r"\\?\").replace('\\', "/")
    } else {
        path.to_string()
    };
    format!("'{}'", path.replace('\'', r"'\''"))
}

/// The settings, as `git config --global <name> <value>` takes them.
fn settings(program: &str, diff: bool) -> Vec<(&'static str, String)> {
    let mut out = vec![
        ("merge.tool", "notepadex".to_string()),
        (
            "mergetool.notepadex.cmd",
            format!(r#"{program} --wait --merge "$LOCAL" "$REMOTE" "$BASE" "$MERGED""#),
        ),
        ("mergetool.notepadex.trustExitCode", "true".to_string()),
    ];
    if diff {
        out.push(("diff.tool", "notepadex".to_string()));
        out.push((
            "difftool.notepadex.cmd",
            format!(r#"{program} --wait --diff "$LOCAL" "$REMOTE""#),
        ));
    }
    out
}

impl Setup {
    #[cfg(target_arch = "wasm32")]
    pub fn new() -> Setup {
        Setup {
            program: "notepadex".into(),
            diff: true,
            others: Vec::new(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn new() -> Setup {
        // an AppImage runs from a folder that is gone afterwards
        let program = std::env::var("APPIMAGE").ok().or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.display().to_string())
        });
        let others = ["merge.tool", "diff.tool"]
            .iter()
            .filter_map(|name| {
                let now = crate::git::global_config(&[name]).ok()?;
                let now = now.trim();
                (!now.is_empty() && now != "notepadex").then(|| format!("{name} is {now} now"))
            })
            .collect();
        Setup {
            program: quoted(program.as_deref().unwrap_or("notepadex"), cfg!(windows)),
            diff: true,
            others,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn write(&self) -> Result<(), String> {
        for (name, value) in settings(&self.program, self.diff) {
            crate::git::global_config(&[name, &value])?;
        }
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    fn write(&self) -> Result<(), String> {
        Err("There is no git here".into())
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut s) = app.merge.setup.take() else {
        return;
    };
    let mut open = true;
    let (mut set, mut cancel) = (false, false);
    let title = "Use NotepadEX as Git's Merge Tool";
    crate::os_window::simple(ctx, "merge-setup", title, 600.0, &mut open, |ui| {
        ui.label("These settings go into your global git configuration. Then \"git mergetool\" opens each file with conflicts in the merge editor and goes on when you complete the merge.");
        ui.add_space(4.0);
        ui.checkbox(
            &mut s.diff,
            "Use it for \"git difftool\" too (--dir-diff compares folders)",
        );
        ui.add_space(4.0);
        let text: Vec<String> = settings(&s.program, s.diff)
            .iter()
            .map(|(n, v)| format!("{n} = {v}"))
            .collect();
        egui::Frame::new()
            .fill(app.theme.ctrl_bg)
            .inner_margin(6)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(egui::RichText::new(text.join("\n")).monospace()).wrap());
            });
        for o in &s.others {
            ui.label(format!("{o}; it will be replaced."));
        }
        ui.add_space(8.0);
        super::button_row(ui, |ui| {
            cancel = ui.button("Cancel").clicked();
            set = ui.button("Set Up").clicked();
        });
    });
    if set {
        match s.write() {
            Ok(()) => app.notify(ctx, "Git: NotepadEX is the merge tool now"),
            Err(e) => app.dialogs.message(title, e),
        }
        return;
    }
    if open && !cancel {
        app.merge.setup = Some(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_quoted_for_a_shell() {
        assert_eq!(
            quoted(r"\\?\C:\Program Files\NotepadEX\notepadex.exe", true),
            "'C:/Program Files/NotepadEX/notepadex.exe'"
        );
        assert_eq!(
            quoted("/opt/it's/notepadex", false),
            r"'/opt/it'\''s/notepadex'"
        );
        assert_eq!(settings("x", false).len(), 3);
        assert_eq!(
            settings("'n'", true)[4].1,
            r#"'n' --wait --diff "$LOCAL" "$REMOTE""#
        );
    }
}

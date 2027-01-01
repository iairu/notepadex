//! The changes of a file opened from the Git Panel: two versions of it in
//! the comparison of View > Compare, and above them a bar that says which
//! two these are and lets any other be taken, as the file is now, as it is
//! staged, or as it was in a commit.

use super::choose::{Source, Then};
use super::ops::Ask;
use super::{git, git_bytes, Git, Reply};
use crate::app::App;
use crate::scroll_menu::UiExt as _;
use crate::wrap_bar::Bar;
use egui::{Context, RichText, Sense, Ui};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How many commits of a file are listed.
const COMMITS: usize = 200;

/// A state of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rev {
    /// The file is not there.
    Nothing,
    /// On the disk, or as it is in the editor.
    WorkTree,
    /// As it is staged, or in the last commit if it is not.
    Index,
    /// In a commit, by its id or the name of a branch or tag.
    Commit(String),
}

impl Rev {
    pub fn head() -> Rev {
        Rev::Commit("HEAD".into())
    }

    /// How it is called on the screen.
    pub fn name(&self) -> String {
        match self {
            Rev::Nothing => crate::native_lang::ui("No File").into_owned(),
            Rev::WorkTree => crate::native_lang::ui("Working Tree").into_owned(),
            Rev::Index => crate::native_lang::ui("Index").into_owned(),
            Rev::Commit(c) if c.len() >= 40 && c.bytes().all(|b| b.is_ascii_hexdigit()) => {
                c[..8].to_string()
            }
            Rev::Commit(c) => c.strip_prefix("refs/tags/").unwrap_or(c).to_string(),
        }
    }

    /// Whether it can be another text later.
    fn moves(&self) -> bool {
        match self {
            Rev::Nothing | Rev::WorkTree => false,
            Rev::Index => true,
            Rev::Commit(c) => c.len() < 40,
        }
    }
}

/// A version of a file, which may have had another name then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub rev: Rev,
    /// Relative to the repository.
    pub path: String,
}

impl At {
    pub fn new(rev: Rev, path: &str) -> At {
        At {
            rev,
            path: path.to_string(),
        }
    }

    fn file(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    fn title(&self) -> String {
        format!("{} ({})", self.file(), self.rev.name())
    }
}

/// A tab that the Git Panel opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    root: PathBuf,
    /// What its document is compared with.
    left: Option<At>,
    right: At,
    /// [`Git::rev`] when the texts were read.
    seen: u64,
}

#[cfg(test)]
impl Git {
    /// The versions that tab `id` shows.
    pub fn opened_ends(&self, id: u64) -> Option<String> {
        let o = self.files.get(&id)?;
        let left = o.left.as_ref().map(|l| format!("{:?} > ", l.rev));
        Some(format!("{}{:?}", left.unwrap_or_default(), o.right.rev))
    }
}

/// A commit that changed a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommit {
    pub oid: String,
    pub when: String,
    pub author: String,
    pub subject: String,
    /// The file's name in it.
    pub path: String,
}

const FORMAT: &str = "--format=%x1e%H%x00%ar%x00%an%x00%s";

/// Reads `git log --follow --name-only` of a file.
fn parse(out: &str) -> Vec<FileCommit> {
    out.split('\x1e')
        .filter_map(|rec| {
            let (head, names) = rec.split_once('\n').unwrap_or((rec, ""));
            let mut f = head.split('\0').map(String::from);
            let oid = f.next().filter(|o| o.len() >= 40)?;
            Some(FileCommit {
                oid,
                when: f.next()?,
                author: f.next()?,
                subject: f.next()?,
                path: names.lines().find(|l| !l.is_empty())?.to_string(),
            })
        })
        .collect()
}

/// The texts that were read: of the left side and, if it is not the file on
/// the disk, of the right one.
pub type Texts = Result<(Option<String>, Option<String>), Problem>;

/// Why a version cannot be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// It is there, and not a text.
    binary: bool,
    text: String,
}

impl From<String> for Problem {
    fn from(text: String) -> Problem {
        Problem {
            binary: false,
            text,
        }
    }
}

fn read(root: &Path, at: &At) -> Result<String, Problem> {
    let bytes = match &at.rev {
        Rev::Nothing => return Ok(String::new()),
        Rev::WorkTree => {
            let path = root.join(&at.path);
            nex_core::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?
        }
        Rev::Index => git_bytes(root, &["cat-file", "blob", &format!(":{}", at.path)], None)?,
        Rev::Commit(c) => {
            let object = format!("{c}:{}", at.path);
            git_bytes(root, &["cat-file", "blob", &object], None)
                .map_err(|_| format!("{} is not in {}", at.path, at.rev.name()))?
        }
    };
    let doc = nex_core::Document::from_bytes(&bytes);
    let text = doc.text();
    // (UTF-16 has none left once it is read)
    if text.chars().take(8000).any(|c| c == '\0') {
        return Err(Problem {
            binary: true,
            text: format!("{} is not a text file", at.path),
        });
    }
    Ok(text)
}

impl Git {
    /// Reads two versions of a file and shows them: in tab `into`, if it is
    /// still there.
    fn ask_versions(
        &mut self,
        ctx: &Context,
        root: &Path,
        left: Option<At>,
        right: At,
        into: Option<u64>,
    ) {
        let root = root.to_path_buf();
        let seen = self.rev;
        let key = format!("versions:{}:{left:?}:{right:?}", root.display());
        self.spawn(ctx, key.clone(), move || {
            let texts = (|| {
                let l = left.as_ref().map(|l| read(&root, l)).transpose()?;
                let fixed = right.rev != Rev::WorkTree;
                let r = fixed.then(|| read(&root, &right)).transpose()?;
                Ok((l, r))
            })();
            Reply::Versions {
                key,
                opened: Opened {
                    root,
                    left,
                    right,
                    seen,
                },
                texts,
                into,
            }
        });
    }

    fn ask_file_log(&mut self, ctx: &Context, root: &Path, path: &str) {
        let (root, path) = (root.to_path_buf(), path.to_string());
        let key = format!("file-log:{}:{path}", root.display());
        self.spawn(ctx, key.clone(), move || {
            let most = format!("-n{COMMITS}");
            let args = [
                "-c",
                "core.quotePath=false",
                "-c",
                "log.showSignature=false",
                "log",
                "--follow",
                "--name-only",
                "--no-color",
                FORMAT,
                &most,
                "--",
                &path,
            ];
            let list = git(&root, &args).map(|o| parse(&o)).unwrap_or_default();
            Reply::FileLog(key, (root, path), Arc::new(list))
        });
    }
}

/// Opens two versions of a file side by side.
pub fn open(app: &mut App, ctx: &Context, root: &Path, left: At, right: At) {
    app.git.ask_versions(ctx, root, Some(left), right, None);
}

/// Opens one version of a file, alone.
pub fn show(app: &mut App, ctx: &Context, root: &Path, at: At) {
    app.git.ask_versions(ctx, root, None, at, None);
}

/// Opens file `path` itself, with the bar that compares it.
pub fn open_file(app: &mut App, root: &Path, path: &str, line: Option<usize>) {
    let opened = Opened {
        root: root.to_path_buf(),
        left: None,
        right: At::new(Rev::WorkTree, path),
        seen: app.git.rev,
    };
    let full = root.join(path);
    let at = full.clone();
    app.open_path_then(&full, move |app| {
        let i = app.active.min(app.tabs.len() - 1);
        if app.tabs[i].doc.path.as_deref() != Some(&at) {
            return;
        }
        let id = app.tabs[i].id;
        crate::compare::close(app, i);
        app.git.files.insert(id, opened);
        if let Some(line) = line {
            super::caret_at(app, &at, line);
        }
    });
}

/// The texts of two versions are there.
pub fn take(app: &mut App, ctx: &Context, opened: Opened, texts: Texts, into: Option<u64>) {
    let (left, right) = match texts {
        Ok(t) => t,
        Err(e) => {
            // a side that cannot be read again stays as it was
            if let Some(o) = into.and_then(|id| app.git.files.get_mut(&id)) {
                o.seen = opened.seen;
            }
            if e.binary && into.is_none() && opened.right.rev == Rev::WorkTree {
                // a picture and the like: as it is now
                open_file(app, &opened.root, &opened.right.path, None);
                return;
            }
            app.notify(ctx, crate::said!("Git: {}", e.text.trim()));
            return;
        }
    };
    let place = |app: &App, id: u64| app.tabs.iter().position(|t| t.id == id);
    let Some(text) = right else {
        let path = opened.root.join(&opened.right.path);
        let open = into
            .and_then(|id| place(app, id))
            .filter(|i| app.tabs[*i].doc.path.as_deref() == Some(&path));
        if let Some(i) = open {
            compare(app, i, opened, left);
            return;
        }
        let at = path.clone();
        app.open_path_then(&path, move |app| {
            let i = app.active.min(app.tabs.len() - 1);
            // (on some systems it is found under another name)
            let name = app.tabs[i].doc.path.as_deref().and_then(Path::file_name);
            if name.is_some() && name == at.file_name() {
                compare(app, i, opened, left);
            }
        });
        return;
    };
    // the same two, or the last tab that only shows versions
    let fixed = |o: &Opened| o.right.rev != Rev::WorkTree;
    let same = |o: &Opened| o.root == opened.root && o.left == opened.left;
    let files = &app.git.files;
    let found = into
        .filter(|id| files.get(id).is_some_and(fixed))
        .or_else(|| {
            let mut all = files.iter().filter(|(_, o)| fixed(o));
            all.find(|(_, o)| same(o) && o.right == opened.right)
                .map(|(id, _)| *id)
        })
        .or(app.git.preview.filter(|id| files.contains_key(id)));
    let i = match found.and_then(|id| place(app, id)) {
        Some(i) => {
            if app.tabs[i].doc.text() != text {
                app.tabs[i].doc.set_text(&text);
                app.tabs[i].doc.mark_clean();
            }
            app.tabs[i].untitled = opened.right.title();
            if into.is_none() {
                app.activate(i);
            }
            i
        }
        None => {
            super::open_text(app, &opened.right.title(), &text, None);
            app.tabs.len() - 1
        }
    };
    let id = app.tabs[i].id;
    let language = nex_core::lang::detect(Path::new(opened.right.file()));
    app.lsp.chosen.insert(id, language);
    app.git.preview = Some(id);
    compare(app, i, opened, left);
}

/// Shows tab `i` beside `left`, or alone.
fn compare(app: &mut App, i: usize, opened: Opened, left: Option<String>) {
    let id = app.tabs[i].id;
    match (&opened.left, left) {
        (Some(at), Some(text)) => {
            crate::compare::compare_with_version(app, i, at.title(), text);
        }
        _ => crate::compare::close(app, i),
    }
    app.git.files.insert(id, opened);
}

/// Reads the versions of tab `id` again.
pub fn refresh(app: &mut App, ctx: &Context, id: u64) {
    if let Some(o) = app.git.files.get(&id).cloned() {
        (app.git).ask_versions(ctx, &o.root, o.left, o.right, Some(id));
    }
}

/// Takes `at` for a side of the comparison in tab `id`.
fn change(app: &mut App, ctx: &Context, id: u64, left: bool, at: At) {
    let Some(o) = app.git.files.get(&id).cloned() else {
        return;
    };
    let was = o.right.rev.clone();
    let (l, r) = match left {
        true => (Some(at), o.right),
        false => (o.left, at),
    };
    // the file itself has a tab of its own, and so have its old versions
    let into = (was == r.rev || r.rev != Rev::WorkTree && was != Rev::WorkTree).then_some(id);
    app.git.ask_versions(ctx, &o.root, l, r, into);
}

/// Asks for a branch or tag, and compares file `path` with how it is there.
pub fn ask_other(app: &mut App, ctx: &Context, root: &Path, path: &str) {
    let path = path.to_string();
    let then = Then::new(move |app, ctx, root, name| {
        let left = At::new(Rev::Commit(name.to_string()), &path);
        open(app, ctx, root, left, At::new(Rev::WorkTree, &path));
    });
    pick(app, ctx, root, then);
}

fn pick(app: &mut App, ctx: &Context, root: &Path, then: Then) {
    let ask = Ask::List {
        title: "Compare with",
        hint: "Find a branch or tag",
        source: Source::EVERYTHING,
        by_name: app.git.prefs.branches_by_name,
        empty: "There are no branches yet",
        then,
    };
    app.git.ask_dialog(ctx, root, ask);
}

enum Do {
    Change { left: bool, at: At },
    Pick { left: bool },
    OpenFile,
    Command(i32),
    Forget,
}

/// The bar above the editor of a tab that the Git Panel opened.
pub fn bar(app: &mut App, ui: &mut Ui, index: usize) {
    let id = app.tabs[index].id;
    let Some(mut o) = app.git.files.get(&id).cloned() else {
        return;
    };
    let ctx = ui.ctx().clone();
    if o.left.is_some() && !app.compares.contains_key(&id) {
        // Close Compare, or Esc
        o.left = None;
        app.git.files.insert(id, o.clone());
    }
    let moves = o.left.as_ref().is_some_and(|l| l.rev.moves()) || o.right.rev.moves();
    if moves && o.seen != app.git.rev {
        if let Some(o) = app.git.files.get_mut(&id) {
            o.seen = app.git.rev;
        }
        refresh(app, &ctx, id);
    }
    let key = (o.root.clone(), o.right.path.clone());
    let log = app.git.file_logs.get(&key).cloned();
    if log.is_none() {
        app.git.ask_file_log(&ctx, &o.root, &o.right.path);
    }
    let t = app.theme;
    let mut ask = None;
    let min = ui.cursor().min;
    let mut bar = Bar::new(
        ui,
        ("git_versions", id),
        min,
        ui.available_width(),
        26.0,
        2.0,
    );
    let rect = bar.rect;
    // (no gap: the editor starts right under it)
    let spacing = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
    ui.allocate_rect(rect, Sense::hover());
    ui.spacing_mut().item_spacing.y = spacing;
    ui.painter().rect_filled(rect, 0.0, t.bg);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        egui::Stroke::new(1.0, t.line),
    );
    let commits = log.as_deref().map(Vec::as_slice).unwrap_or_default();
    bar.left(ui, |ui| {
        let label = match &o.left {
            Some(l) => format!("{} ⏷", l.rev.name()),
            None => format!("{} ⏷", crate::native_lang::ui("Compare with")),
        };
        ui.scroll_menu_button(RichText::as_is(label), |ui| {
            versions_menu(ui, &o, true, commits, &mut ask);
        })
        .response
        .on_hover_text("Choose the older version");
        if o.left.is_some() {
            ui.weak("↔");
            let label = format!("{} ⏷", o.right.rev.name());
            ui.scroll_menu_button(RichText::as_is(label), |ui| {
                versions_menu(ui, &o, false, commits, &mut ask);
            })
            .response
            .on_hover_text("Choose the newer version");
        }
    });
    let here = o.right.rev == Rev::WorkTree;
    bar.right(ui, |ui| {
        if ui.button("✕").on_hover_text("Hide this bar").clicked() {
            ask = Some(Do::Forget);
        }
        let mut button = |ui: &mut Ui, label: &str, tip: &str, what: Do| {
            if ui.button(label).on_hover_text(tip).clicked() {
                ask = Some(what);
            }
        };
        if !here {
            button(ui, "Open File", "Open the file as it is now", Do::OpenFile);
            return;
        }
        if o.left.is_none() {
            let at = At::new(Rev::Index, &o.right.path);
            button(
                ui,
                "Open Changes",
                "Compare the file with what is staged",
                Do::Change { left: true, at },
            );
        }
        button(
            ui,
            "Stage File",
            "Stage all changes of the file",
            Do::Command(super::CMD_GIT_STAGE_FILE),
        );
        if o.left.as_ref().is_some_and(|l| l.rev == Rev::Index) {
            button(
                ui,
                "Stage Change",
                "Stage the change at the caret alone",
                Do::Command(super::CMD_GIT_STAGE_HUNK),
            );
        }
    });
    bar.done(ui);
    match ask {
        None => {}
        Some(Do::Forget) => {
            crate::compare::close(app, index);
            app.git.files.remove(&id);
        }
        Some(Do::Change { left, at }) => change(app, &ctx, id, left, at),
        Some(Do::OpenFile) => open_file(app, &o.root, &o.right.path, None),
        Some(Do::Command(c)) => app.pending_commands.push(c),
        Some(Do::Pick { left }) => {
            let path = o.right.path.clone();
            let then = Then::new(move |app, ctx, _, name| {
                let at = At::new(Rev::Commit(name.to_string()), &path);
                change(app, ctx, id, left, at);
            });
            pick(app, &ctx, &o.root, then);
        }
    }
}

fn versions_menu(
    ui: &mut Ui,
    o: &Opened,
    left: bool,
    commits: &[FileCommit],
    ask: &mut Option<Do>,
) {
    let now = match left {
        true => o.left.as_ref(),
        false => Some(&o.right),
    };
    let path = &o.right.path;
    let mut entry = |ui: &mut Ui, at: At, label: RichText, tip: &str| {
        let on = now.is_some_and(|n| n.rev == at.rev);
        let button = egui::Button::selectable(on, label);
        if ui.add(button).on_hover_text(tip).clicked() {
            *ask = Some(Do::Change { left, at });
            ui.close();
        }
    };
    if !left {
        let tip = "The file as it is now";
        entry(ui, At::new(Rev::WorkTree, path), "Working Tree".into(), tip);
    }
    let tip = "The file as it is staged, or as in the last commit if it is not";
    entry(ui, At::new(Rev::Index, path), "Index".into(), tip);
    let tip = "The file in the last commit";
    entry(ui, At::new(Rev::head(), path), "HEAD".into(), tip);
    if !commits.is_empty() {
        ui.separator();
    }
    for c in commits {
        let mut subject: String = c.subject.chars().take(60).collect();
        if subject.len() < c.subject.len() {
            subject.push('…');
        }
        let label = format!("{}  {subject}  · {}", &c.oid[..8], c.when);
        let tip = format!("{}\n{}\n{}", c.subject, c.author, c.path);
        let at = At::new(Rev::Commit(c.oid.clone()), &c.path);
        entry(ui, at, RichText::as_is(label), &tip);
    }
    ui.separator();
    if ui.button("Branch or Tag...").clicked() {
        *ask = Some(Do::Pick { left });
        ui.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_file() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let out = format!(
            "\x1e{a}\x002 days ago\0Ada\0Rename it\n\nsrc/new name.rs\n\x1e{b}\x003 days ago\0Ada\0First\n\nold.rs\n"
        );
        let list = parse(&out);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].path, "src/new name.rs");
        assert_eq!((list[1].path.as_str(), &list[1].oid), ("old.rs", &b));
        assert!(parse("").is_empty());
    }

    #[test]
    fn names() {
        assert_eq!(Rev::Commit("c".repeat(40)).name(), "cccccccc");
        assert_eq!(Rev::Commit("refs/tags/v1".into()).name(), "v1");
        assert_eq!(At::new(Rev::head(), "src/a.rs").title(), "a.rs (HEAD)");
        assert!(Rev::head().moves() && !Rev::Commit("c".repeat(40)).moves());
    }
}

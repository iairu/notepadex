//! Command palette in the title bar, modelled on the one in VS Code.
//!
//! The input's first character picks the mode, as in VS Code:
//! `>` runs a command, `:` goes to a line, `?` lists the modes, `/` runs a
//! slash command of an extension, `~` opens a recent folder, and plain text
//! switches between the open documents and finds the files of the
//! Folder as Workspace folders (Ctrl+P, VS Code's Go to File).

use nex_rc::{strip_mnemonic, MenuItem};
use std::cell::RefCell;
use std::path::PathBuf;

/// One runnable command: a menu entry with its full menu path.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// "File: Save As..." — the menu path, VS Code style.
    pub label: String,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Commands,
    Documents,
    Line,
    Help,
    /// `@`: the outline of the document (its syntax tree, or its language
    /// server).
    Symbols,
    /// `#`: symbols anywhere in the project.
    WorkspaceSymbols,
    /// `/`: the slash commands of extensions.
    SlashCommands,
    /// `!`: Zed's task modal: the tasks that can run (tasks.json, the
    /// language's, the extensions'), or a one-off command typed in.
    Tasks,
    /// `~`: the folders opened as workspace before.
    RecentFolders,
}

/// What the palette asks the application to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Command(i32),
    Document(usize),
    Line(usize),
    /// Open Preferences on a page and point at one of its controls
    /// (`None`: just the page).
    Setting {
        page: usize,
        control: Option<String>,
    },
    /// Replace the input with this text (picking a row of the help list).
    SetQuery(&'static str),
    /// Go to entry `n` of [`Palette::symbols`].
    Symbol(usize),
    /// Replace the input with this text (completing a slash command).
    Query(String),
    /// Run entry `n` of [`Palette::tasks`].
    Task(usize),
    /// Run what was typed as a one-off task (Zed's "Spawn Oneshot").
    OneShot(String),
    /// Run slash command `n` of [`Palette::slash`] with these arguments.
    Slash {
        command: usize,
        args: Vec<String>,
    },
    /// Open this file of the workspace.
    File(PathBuf),
    /// Open this recent folder as the workspace.
    Folder(PathBuf),
}

/// A file of the workspace, for Go to File.
#[derive(Debug, Clone, PartialEq)]
pub struct FileEntry {
    pub path: PathBuf,
    /// Its path from the workspace folder ("src/main.rs"), the folder's
    /// name first when the workspace has several.
    pub rel: String,
    /// The char index in `rel` where the file name starts.
    pub name_at: usize,
}

impl FileEntry {
    pub fn new(path: PathBuf, rel: String) -> Self {
        let name_at = rel
            .rfind('/')
            .map(|i| rel[..=i].chars().count())
            .unwrap_or(0);
        FileEntry { path, rel, name_at }
    }
}

/// A slash command of an extension, for `/` mode.
#[derive(Debug, Clone, PartialEq)]
pub struct SlashEntry {
    pub name: String,
    pub description: String,
    pub requires_argument: bool,
    /// The extension's name.
    pub extension: String,
}

/// A completion of a slash command's argument (from the extension).
#[derive(Debug, Clone, PartialEq)]
pub struct SlashCompletion {
    pub label: String,
    pub new_text: String,
    /// Picking it runs the command at once.
    pub run: bool,
}

/// A symbol the palette lists in `@` and `#` modes.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolEntry {
    pub label: String,
    /// Its kind and container or file.
    pub detail: String,
}

/// A row of the result list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    /// Char indices of `label` that matched the query.
    pub matched: Vec<usize>,
    /// Right-aligned text: the keyboard shortcut or a hint.
    pub detail: String,
    pub action: Option<Action>,
    /// Draw a separator above ("recently used" / "other commands").
    pub separator: bool,
}

#[derive(Debug, Default)]
pub struct Palette {
    pub open: bool,
    pub query: String,
    pub selected: usize,
    /// Give the input the keyboard focus (and move its cursor to the end).
    pub focus: bool,
    pub entries: Vec<Entry>,
    /// The commands that depend on what is installed, saved and open, given
    /// by `crate::palette_live` when the palette opens.
    pub live: Vec<Entry>,
    /// Most recently used commands first.
    pub recent: Vec<String>,
    /// Scroll the selected row into view.
    pub reveal: bool,
    /// `@` / `#` modes: what the language server found, kept up to date
    /// by `crate::lsp`; `None` while it is asked.
    pub symbols: Option<Vec<SymbolEntry>>,
    /// `!` mode: the tasks that can run, kept up to date by
    /// `crate::tasks`; `None` until they are gathered.
    pub tasks: Option<Vec<SymbolEntry>>,
    /// How many of [`Palette::tasks`] (the first ones) were run lately.
    pub tasks_recent: usize,
    /// `/` mode: the slash commands of the enabled extensions.
    pub slash: Vec<SlashEntry>,
    /// Completions of the argument being typed, and the input they are for.
    pub slash_completions: Option<(String, Vec<SlashCompletion>)>,
    /// Go to File: the files of the Folder as Workspace folders, kept up
    /// to date by `crate::file_finder`; `None` without a workspace.
    pub files: Option<Vec<FileEntry>>,
    /// The files are being listed (for the first time).
    pub scanning: bool,
    /// Counts the changes of `files` (for the cache of matches).
    pub files_generation: u64,
    /// `~` mode: the recent workspace folders, the most recent first.
    pub recent_folders: Vec<PathBuf>,
    /// The file rows of the last query: matching thousands of paths each
    /// frame would be slow. Keyed by query and `files_generation`.
    file_rows: RefCell<Option<(String, u64, Vec<Row>)>>,
}

/// Go to File lists at most this many files.
const MAX_FILE_ROWS: usize = 200;

pub const HELP: &[(&str, &str, &str)] = &[
    ("", "Go to Document or File", "Ctrl+P"),
    (">", "Show and Run Commands", "Ctrl+Shift+P"),
    (":", "Go to Line", "Ctrl+G"),
    ("@", "Go to Symbol in Document", "outline"),
    ("#", "Go to Symbol in Project", "language server"),
    ("/", "Run Slash Command", "Zed extensions"),
    ("!", "Run Task", "tasks.json"),
    ("~", "Open Recent Folder", "workspace folders"),
    ("?", "Help", ""),
];

/// Collects every command of a menu with its path as label.
pub fn collect_entries(items: &[MenuItem], path: &str, out: &mut Vec<Entry>) {
    for item in items {
        match item {
            MenuItem::Separator => {}
            MenuItem::Item {
                text, id, flags, ..
            } => {
                if flags.iter().any(|f| f == "HELP")
                    || out.iter().any(|e| e.action == Action::Command(*id))
                {
                    continue;
                }
                let title = strip_mnemonic(crate::native_lang::english_name(text));
                let label = if path.is_empty() {
                    title
                } else {
                    format!("{path}: {title}")
                };
                out.push(Entry {
                    label,
                    action: Action::Command(*id),
                });
            }
            MenuItem::Popup { text, items } => {
                let title = strip_mnemonic(crate::native_lang::english_name(text));
                let title = if title == "?" {
                    "Help".to_string()
                } else {
                    title
                };
                let sub = if path.is_empty() {
                    title
                } else {
                    format!("{path}: {title}")
                };
                collect_entries(items, &sub, out);
            }
        }
    }
}

/// Fuzzy match: every character of `query` must appear in `text` in order
/// (case-insensitive, spaces in the query are ignored). Returns a score
/// (higher is better) and the matched char indices.
pub fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let mut f = Fuzzy::new(query);
    f.score(text).map(|score| (score, f.best))
}

/// [`fuzzy`] of one query on many texts.
struct Fuzzy {
    query: Vec<char>,
    /// The query in bytes, when it is ASCII.
    ascii: Option<Vec<u8>>,
    /// Of the text at hand: its chars, in lower case, and whether a word
    /// starts at each.
    lower: Vec<char>,
    starts: Vec<bool>,
    /// The chars matched in the alignment tried, and in the best one.
    tried: Vec<usize>,
    best: Vec<usize>,
}

impl Fuzzy {
    fn new(query: &str) -> Fuzzy {
        let query: Vec<char> = query
            .chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect();
        Fuzzy {
            ascii: (query.iter().all(char::is_ascii))
                .then(|| query.iter().map(|c| *c as u8).collect()),
            query,
            lower: Vec::new(),
            starts: Vec::new(),
            tried: Vec::new(),
            best: Vec::new(),
        }
    }

    /// Whether `text` cannot match, told quickly.
    fn misses(&self, text: &str) -> bool {
        let Some(query) = self.ascii.as_ref().filter(|_| text.is_ascii()) else {
            return false;
        };
        let mut rest = text.bytes().map(|b| b.to_ascii_lowercase());
        !query.iter().all(|q| rest.any(|b| b == *q))
    }

    /// The score of `text`; the chars matched are in `best` then.
    fn score(&mut self, text: &str) -> Option<i32> {
        self.best.clear();
        if self.query.is_empty() {
            return Some(0);
        }
        if self.misses(text) {
            return None;
        }
        let (q, lower, starts) = (&self.query, &mut self.lower, &mut self.starts);
        lower.clear();
        starts.clear();
        let mut before: Option<char> = None;
        for c in text.chars() {
            lower.push(c.to_lowercase().next().unwrap_or(c));
            starts
                .push(before.is_none_or(|b| {
                    !b.is_alphanumeric() || (c.is_uppercase() && b.is_lowercase())
                }));
            before = Some(c);
        }

        // Try each possible start and keep the best greedy alignment.
        let mut best: Option<i32> = None;
        for start in (0..lower.len()).filter(|&i| lower[i] == q[0]) {
            self.tried.clear();
            let mut score = 0;
            let mut at = start;
            let mut ok = true;
            for (qi, &qc) in q.iter().enumerate() {
                // prefer a word start for this character when one exists ahead
                let from = if qi == 0 { start } else { at + 1 };
                let next_adjacent =
                    (qi > 0 && from < lower.len() && lower[from] == qc).then_some(from);
                let found = next_adjacent
                    .or_else(|| (from..lower.len()).find(|&i| lower[i] == qc && starts[i]))
                    .or_else(|| (from..lower.len()).find(|&i| lower[i] == qc));
                let Some(i) = found else {
                    ok = false;
                    break;
                };
                score += 1;
                if qi > 0 && i == at + 1 {
                    score += 5; // consecutive characters
                }
                if starts[i] {
                    score += 3;
                }
                if qi == 0 && i == 0 {
                    score += 2;
                }
                self.tried.push(i);
                at = i;
            }
            if ok {
                score -= (at - self.tried[0]) as i32 / 8;
                if best.is_none_or(|s| score > s) {
                    best = Some(score);
                    std::mem::swap(&mut self.best, &mut self.tried);
                }
            }
        }
        best
    }

    /// The score of a file, and the chars of its name matched. Matches in
    /// the file name count most.
    fn file(&mut self, f: &FileEntry) -> Option<i32> {
        if self.misses(&f.rel) {
            return None;
        }
        let name = f.rel.rfind('/').map_or(0, |i| i + 1);
        if let Some(score) = self.score(&f.rel[name..]) {
            return Some(score + 10);
        }
        let score = self.score(&f.rel)?;
        // matched over the path: mark what fell in the name
        self.best.retain(|&c| c >= f.name_at);
        self.best.iter_mut().for_each(|c| *c -= f.name_at);
        Some(score)
    }
}

/// The best `most` files for `q`: the best score first, then the shorter
/// path, then the path itself (with nothing typed: the first files).
fn best_files(files: &[FileEntry], q: &str, most: usize) -> Vec<usize> {
    if q.is_empty() {
        return (0..files.len().min(most)).collect();
    }
    let best_of = |from: usize, files: &[FileEntry]| {
        let mut fuzzy = Fuzzy::new(q);
        let mut found: Vec<(i32, usize)> = files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| Some((fuzzy.file(f)?, from + i)))
            .collect();
        keep_best(&mut found, most, |i| &files[i - from].rel);
        found
    };
    // a big project is matched on every core: this is done at each key
    #[cfg(not(target_arch = "wasm32"))]
    let mut found: Vec<(i32, usize)> = {
        const FEW: usize = 5_000;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let part = files.len().div_ceil(cores).max(FEW);
        std::thread::scope(|s| {
            let best_of = &best_of;
            let mut parts = files.chunks(part).enumerate();
            let first = parts.next();
            let others: Vec<_> = parts
                .map(|(n, files)| s.spawn(move || best_of(n * part, files)))
                .collect();
            let mut found = first.map_or_else(Vec::new, |(_, files)| best_of(0, files));
            for o in others {
                found.extend(o.join().unwrap_or_default());
            }
            found
        })
    };
    #[cfg(target_arch = "wasm32")]
    let mut found = best_of(0, files);
    keep_best(&mut found, most, |i| &files[i].rel);
    found.into_iter().map(|(_, i)| i).collect()
}

/// Leaves the best `most` of `found` (scores and files), in order.
fn keep_best<'a>(found: &mut Vec<(i32, usize)>, most: usize, rel: impl Fn(usize) -> &'a String) {
    let order = |a: &(i32, usize), b: &(i32, usize)| {
        let (x, y) = (rel(a.1), rel(b.1));
        b.0.cmp(&a.0)
            .then(x.len().cmp(&y.len()))
            .then_with(|| x.cmp(y))
            .then(a.1.cmp(&b.1))
    };
    if found.len() > most && most > 0 {
        found.select_nth_unstable_by(most - 1, order);
        found.truncate(most);
    }
    found.sort_unstable_by(order);
}

impl Palette {
    /// `menu` is the main menu; `extra` are the entries that are not in
    /// it: context menus and settings.
    pub fn new(menu: &[MenuItem], extra: Vec<Entry>) -> Self {
        let mut entries = Vec::new();
        // The menu holds "Language" twice (full and compact); the entries
        // are de-duplicated by command, so the first path wins.
        collect_entries(menu, "", &mut entries);
        for e in extra {
            if !entries.iter().any(|have| have.label == e.label) {
                entries.push(e);
            }
        }
        Palette {
            entries,
            ..Default::default()
        }
    }

    /// The commands with an id in `ids` are now these.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn replace_commands(
        &mut self,
        ids: std::ops::Range<i32>,
        now: impl Iterator<Item = (String, i32)>,
    ) {
        self.entries
            .retain(|e| !matches!(e.action, Action::Command(id) if ids.contains(&id)));
        self.entries.extend(now.map(|(label, id)| Entry {
            label,
            action: Action::Command(id),
        }));
    }

    pub fn show(&mut self, prefix: &str) {
        self.open = true;
        self.query = prefix.to_string();
        self.selected = 0;
        self.focus = true;
        self.reveal = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
    }

    pub fn mode(&self) -> Mode {
        match self.query.chars().next() {
            Some('>') => Mode::Commands,
            Some(':') => Mode::Line,
            Some('?') => Mode::Help,
            Some('@') => Mode::Symbols,
            Some('#') => Mode::WorkspaceSymbols,
            Some('/') => Mode::SlashCommands,
            Some('!') => Mode::Tasks,
            Some('~') => Mode::RecentFolders,
            _ => Mode::Documents,
        }
    }

    /// Every command there is now.
    pub fn commands(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().chain(&self.live)
    }

    pub fn used(&mut self, label: &str) {
        self.recent.retain(|r| r != label);
        self.recent.insert(0, label.to_string());
        self.recent.truncate(50);
    }

    /// Rows for the current input. `documents` are the open documents'
    /// names with their full paths; `shortcut` gives a command's key text.
    pub fn rows(
        &self,
        documents: &[(String, String)],
        line_count: usize,
        shortcut: &dyn Fn(i32) -> Option<String>,
    ) -> Vec<Row> {
        let plain = |label: String, detail: String, action: Option<Action>| Row {
            label,
            matched: Vec::new(),
            detail,
            action,
            separator: false,
        };
        match self.mode() {
            Mode::Commands => {
                let q = self.query[1..].trim();
                let mut rows: Vec<(i32, usize, Row)> = Vec::new();
                for (order, e) in self.commands().enumerate() {
                    if let Some((mut score, matched)) = fuzzy(q, &e.label) {
                        // "markdown": Language: Markdown goes before the many
                        // commands of the Markdown: category
                        let name = e.label.rsplit(": ").next().unwrap_or_default();
                        if name.eq_ignore_ascii_case(q) {
                            score += 10;
                        }
                        let recent = self.recent.iter().position(|r| *r == e.label);
                        // recently used first (in order of use), then by score
                        let rank = match recent {
                            Some(r) if q.is_empty() => 1_000_000 - r as i32,
                            Some(_) => score + 4,
                            None => score,
                        };
                        rows.push((
                            rank,
                            order,
                            Row {
                                label: e.label.clone(),
                                matched,
                                detail: match &e.action {
                                    Action::Command(id) => shortcut(*id).unwrap_or_default(),
                                    _ => String::new(),
                                },
                                action: Some(e.action.clone()),
                                separator: false,
                            },
                        ));
                    }
                }
                rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                let mut rows: Vec<Row> = rows.into_iter().map(|r| r.2).collect();
                if q.is_empty() && !self.recent.is_empty() {
                    let n = self
                        .commands()
                        .filter(|e| self.recent.contains(&e.label))
                        .count();
                    if let Some(first) = rows.first_mut() {
                        first.detail = if first.detail.is_empty() {
                            "recently used".to_string()
                        } else {
                            format!("recently used    {}", first.detail)
                        };
                    }
                    if let Some(row) = rows.get_mut(n) {
                        row.separator = true;
                    }
                }
                if rows.is_empty() {
                    rows.push(plain("No matching commands".into(), String::new(), None));
                }
                rows
            }
            Mode::Documents => {
                let q = self.query.trim();
                let mut rows: Vec<(i32, usize, Row)> = Vec::new();
                for (i, (name, path)) in documents.iter().enumerate() {
                    if let Some((score, matched)) = fuzzy(q, name) {
                        rows.push((
                            score,
                            i,
                            Row {
                                label: name.clone(),
                                matched,
                                detail: if path == name {
                                    String::new()
                                } else {
                                    path.clone()
                                },
                                action: Some(Action::Document(i)),
                                separator: false,
                            },
                        ));
                    }
                }
                rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                let mut rows: Vec<Row> = rows.into_iter().map(|r| r.2).collect();
                let open: Vec<&str> = documents.iter().map(|(_, p)| p.as_str()).collect();
                let mut files = self.file_rows(q, &open);
                if let Some(first) = files.first_mut() {
                    first.separator = !rows.is_empty();
                }
                rows.extend(files);
                if self.files.is_none() && self.scanning {
                    let mut row = plain("Looking for files…".into(), String::new(), None);
                    row.separator = !rows.is_empty();
                    rows.push(row);
                } else if self.files.is_none() && q.is_empty() && !self.recent_folders.is_empty() {
                    let mut row = plain(
                        "Open Recent Folder…".into(),
                        "to find its files".into(),
                        Some(Action::SetQuery("~")),
                    );
                    row.separator = !rows.is_empty();
                    rows.push(row);
                }
                if rows.is_empty() {
                    let text = if self.files.is_some() {
                        "No matching documents or files"
                    } else {
                        "No matching documents"
                    };
                    rows.push(plain(text.into(), String::new(), None));
                }
                rows
            }
            Mode::RecentFolders => {
                let q = self.query[1..].trim();
                let mut rows: Vec<(i32, usize, Row)> = Vec::new();
                for (i, dir) in self.recent_folders.iter().enumerate() {
                    let name = dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| dir.display().to_string());
                    let full = dir.display().to_string();
                    let found = fuzzy(q, &name)
                        .map(|(s, m)| (s + 10, m))
                        .or_else(|| fuzzy(q, &full).map(|(s, _)| (s, Vec::new())));
                    if let Some((score, matched)) = found {
                        let score = if q.is_empty() { 0 } else { score };
                        rows.push((
                            score,
                            i,
                            Row {
                                label: name,
                                matched,
                                detail: full,
                                action: Some(Action::Folder(dir.clone())),
                                separator: false,
                            },
                        ));
                    }
                }
                rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                let mut rows: Vec<Row> = rows.into_iter().map(|r| r.2).collect();
                if rows.is_empty() {
                    let text = if self.recent_folders.is_empty() {
                        "No recent folders: File > Open Folder as Workspace... adds them"
                    } else {
                        "No matching folders"
                    };
                    rows.push(plain(text.into(), String::new(), None));
                }
                rows
            }
            Mode::Line => {
                let digits = self.query[1..].trim();
                match digits.parse::<usize>() {
                    Ok(n) if n >= 1 => {
                        let line = n.min(line_count);
                        vec![plain(
                            format!("Go to line {line}"),
                            String::new(),
                            Some(Action::Line(line)),
                        )]
                    }
                    _ => vec![plain(
                        format!("Type a line number between 1 and {line_count} to go to"),
                        String::new(),
                        None,
                    )],
                }
            }
            Mode::Symbols | Mode::WorkspaceSymbols => {
                let Some(symbols) = &self.symbols else {
                    return vec![plain("Looking for symbols…".into(), String::new(), None)];
                };
                let q = self.query[1..].trim();
                // the server already matched project symbols; the document's
                // are matched here and keep their order when nothing is typed
                let mut rows: Vec<(i32, usize, Row)> = Vec::new();
                for (i, s) in symbols.iter().enumerate() {
                    let found = fuzzy(q, &s.label).or_else(|| {
                        (self.mode() == Mode::WorkspaceSymbols).then(|| (0, Vec::new()))
                    });
                    if let Some((score, matched)) = found {
                        let score = if q.is_empty() { 0 } else { score };
                        rows.push((
                            score,
                            i,
                            Row {
                                label: s.label.clone(),
                                matched,
                                detail: s.detail.clone(),
                                action: Some(Action::Symbol(i)),
                                separator: false,
                            },
                        ));
                    }
                }
                rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                let mut rows: Vec<Row> = rows.into_iter().map(|r| r.2).collect();
                if rows.is_empty() {
                    let text = if self.mode() == Mode::WorkspaceSymbols && q.is_empty() {
                        "Type a symbol name to search the project"
                    } else {
                        "No matching symbols"
                    };
                    rows.push(plain(text.into(), String::new(), None));
                }
                rows.truncate(500);
                rows
            }
            Mode::SlashCommands => self.slash_rows(),
            Mode::Tasks => self.task_rows(),
            Mode::Help => HELP
                .iter()
                .map(|(prefix, title, hint)| {
                    let label = if prefix.is_empty() {
                        title.to_string()
                    } else {
                        format!("{prefix}  {title}")
                    };
                    plain(label, hint.to_string(), Some(Action::SetQuery(prefix)))
                })
                .collect(),
        }
    }

    /// Go to File: the workspace's files matching `q` (a file name or a
    /// path), best first, leaving out the open documents (`open`: their
    /// full paths). Matches in the file name count most.
    fn file_rows(&self, q: &str, open: &[&str]) -> Vec<Row> {
        let Some(files) = &self.files else {
            return Vec::new();
        };
        if let Some((query, generation, rows)) = &*self.file_rows.borrow() {
            if query == q && *generation == self.files_generation {
                return rows.clone();
            }
        }
        let mut fuzzy = Fuzzy::new(q);
        let rows: Vec<Row> = best_files(files, q, MAX_FILE_ROWS + open.len())
            .into_iter()
            .map(|i| &files[i])
            .filter(|f| !open.contains(&f.path.display().to_string().as_str()))
            .take(MAX_FILE_ROWS)
            .map(|f| {
                fuzzy.file(f);
                Row {
                    label: f.rel.chars().skip(f.name_at).collect(),
                    matched: fuzzy.best.clone(),
                    detail: f.rel.chars().take(f.name_at.saturating_sub(1)).collect(),
                    action: Some(Action::File(f.path.clone())),
                    separator: false,
                }
            })
            .collect();
        *self.file_rows.borrow_mut() = Some((q.to_string(), self.files_generation, rows.clone()));
        rows
    }

    /// `/name args`: the commands matching `name`, or once a known command
    /// is followed by a space, running it and the argument completions.
    fn slash_rows(&self) -> Vec<Row> {
        let plain = |label: String, detail: String, action: Option<Action>| Row {
            label,
            matched: Vec::new(),
            detail,
            action,
            separator: false,
        };
        if self.slash.is_empty() {
            return vec![plain(
                "No installed Zed extension has slash commands".into(),
                String::new(),
                None,
            )];
        }
        let q = &self.query[1..];
        let (name, rest) = match q.split_once(char::is_whitespace) {
            Some((n, r)) => (n, Some(r)),
            None => (q, None),
        };
        if let Some(rest) = rest {
            if let Some(i) = self.slash.iter().position(|c| c.name == name) {
                let c = &self.slash[i];
                let args: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
                let mut rows = vec![plain(
                    format!("/{} {}", c.name, rest.trim()),
                    format!("run    {}", c.extension),
                    Some(Action::Slash {
                        command: i,
                        args: args.clone(),
                    }),
                )];
                if let Some((asked, items)) = &self.slash_completions {
                    if asked == &self.query {
                        let head: Vec<&str> = if rest.ends_with(char::is_whitespace) {
                            args.iter().map(String::as_str).collect()
                        } else {
                            args.iter()
                                .take(args.len().saturating_sub(1))
                                .map(String::as_str)
                                .collect()
                        };
                        for (n, item) in items.iter().enumerate() {
                            let mut new_args: Vec<String> =
                                head.iter().map(|s| s.to_string()).collect();
                            new_args.push(item.new_text.clone());
                            let action = if item.run {
                                Action::Slash {
                                    command: i,
                                    args: new_args,
                                }
                            } else {
                                Action::Query(format!("/{} {} ", c.name, new_args.join(" ")))
                            };
                            let mut row = plain(item.label.clone(), String::new(), Some(action));
                            row.separator = n == 0;
                            rows.push(row);
                        }
                    }
                }
                return rows;
            }
        }
        let mut rows: Vec<(i32, usize, Row)> = Vec::new();
        for (i, c) in self.slash.iter().enumerate() {
            let label = format!("/{}", c.name);
            if let Some((score, matched)) = fuzzy(name, &c.name) {
                rows.push((
                    score,
                    i,
                    Row {
                        // the label has a leading slash
                        matched: matched.into_iter().map(|m| m + 1).collect(),
                        label,
                        detail: if c.description.is_empty() {
                            c.extension.clone()
                        } else {
                            format!("{}    {}", c.description, c.extension)
                        },
                        action: Some(if c.requires_argument {
                            Action::Query(format!("/{} ", c.name))
                        } else {
                            Action::Slash {
                                command: i,
                                args: Vec::new(),
                            }
                        }),
                        separator: false,
                    },
                ));
            }
        }
        rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut rows: Vec<Row> = rows.into_iter().map(|r| r.2).collect();
        if rows.is_empty() {
            rows.push(plain(
                "No matching slash commands".into(),
                String::new(),
                None,
            ));
        }
        rows
    }

    /// The slash command and arguments to ask completions for: once the
    /// input is a known command followed by a space.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn slash_completion_request(&self) -> Option<(usize, Vec<String>)> {
        if self.mode() != Mode::SlashCommands {
            return None;
        }
        let (name, rest) = self.query[1..].split_once(char::is_whitespace)?;
        let i = self.slash.iter().position(|c| c.name == name)?;
        let mut args: Vec<String> = rest.split_whitespace().map(str::to_string).collect();
        if rest.is_empty() || rest.ends_with(char::is_whitespace) {
            args.push(String::new());
        }
        Some((i, args))
    }

    pub fn placeholder(&self) -> &'static str {
        if self.mode() == Mode::Tasks {
            "Find a task, or run a command"
        } else {
            "Search documents and files by name (type ? for help, > for commands)"
        }
    }

    /// `!` mode, as Zed's task modal lists them: the tasks run lately
    /// first (marked ↻), a line, then the others; what was typed can run
    /// as a one-off command, the last row (the only one when no task
    /// matches it, so that Enter runs it).
    fn task_rows(&self) -> Vec<Row> {
        let plain = |label: String| Row {
            label,
            matched: Vec::new(),
            detail: String::new(),
            action: None,
            separator: false,
        };
        let q = self.query[1..].trim();
        let Some(tasks) = &self.tasks else {
            return vec![plain("Looking for tasks…".into())];
        };
        let mut rows: Vec<(bool, i32, usize, Row)> = Vec::new();
        for (i, t) in tasks.iter().enumerate() {
            if let Some((score, matched)) = fuzzy(q, &t.label) {
                let recent = i < self.tasks_recent;
                let score = if q.is_empty() { 0 } else { score };
                rows.push((
                    recent,
                    score,
                    i,
                    Row {
                        label: t.label.clone(),
                        matched,
                        detail: if recent {
                            format!("↻ {}", t.detail)
                        } else {
                            t.detail.clone()
                        },
                        action: Some(Action::Task(i)),
                        separator: false,
                    },
                ));
            }
        }
        rows.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        if let Some(first_other) = rows.iter().position(|r| !r.0) {
            if first_other > 0 {
                rows[first_other].3.separator = true;
            }
        }
        let mut rows: Vec<Row> = rows.into_iter().map(|r| r.3).collect();
        if !q.is_empty() {
            let one_off = Row {
                label: q.to_string(),
                matched: Vec::new(),
                detail: "Run as a one-off command (Alt+Enter)".into(),
                action: Some(Action::OneShot(q.to_string())),
                separator: !rows.is_empty(),
            };
            // last: Enter runs it when no task matches
            rows.push(one_off);
        } else if rows.is_empty() {
            rows.push(plain(
                "No tasks: type a command to run it, or add tasks to .zed/tasks.json".into(),
            ));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Matched on several cores, in the order of one.
    #[test]
    fn best_files_of_many() {
        let files: Vec<FileEntry> = (0..30_000)
            .map(|i| {
                let rel = format!(
                    "d{}/sub/file_{i}{}.rs",
                    i % 97,
                    if i % 7 == 0 { "_Net" } else { "" }
                );
                FileEntry::new(PathBuf::from(&rel), rel)
            })
            .collect();
        for q in ["net", "d9 file", "file_123", "é"] {
            let mut all: Vec<(i32, usize)> = files
                .iter()
                .enumerate()
                .filter_map(|(i, f)| {
                    let name = fuzzy(q, &f.rel[f.name_at..]).map(|(s, _)| s + 10);
                    Some((name.or_else(|| Some(fuzzy(q, &f.rel)?.0))?, i))
                })
                .collect();
            all.sort_by_key(|(s, i)| (-s, files[*i].rel.len(), &files[*i].rel));
            let expected: Vec<usize> = all.iter().take(200).map(|f| f.1).collect();
            assert_eq!(best_files(&files, q, 200), expected, "{q}");
        }
        assert_eq!(best_files(&files, "", 3), [0, 1, 2]);
    }

    fn palette() -> Palette {
        Palette::new(
            &crate::resources::menu("IDR_M30_MENU").items,
            crate::app::palette_extras(),
        )
    }

    #[test]
    fn task_modal_rows() {
        let mut p = Palette::default();
        let task = |label: &str| SymbolEntry {
            label: label.into(),
            detail: format!("run {label}"),
        };
        p.tasks = Some(vec![task("Test"), task("Build"), task("Check")]);
        p.tasks_recent = 1;
        p.show("!");
        assert_eq!(p.placeholder(), "Find a task, or run a command");
        let rows = p.task_rows();
        // the recent one first, marked, then a line and the others
        assert_eq!(rows[0].label, "Test");
        assert!(rows[0].detail.starts_with('↻'));
        assert!(rows[1].separator && !rows[0].separator);
        assert_eq!(rows.len(), 3);
        // what is typed can run as a one-off command, the last row
        p.query = "!bu".into();
        let rows = p.task_rows();
        assert_eq!(rows[0].label, "Build");
        assert_eq!(
            rows.last().unwrap().action,
            Some(Action::OneShot("bu".into()))
        );
        // the only row when no task matches: Enter runs it
        p.query = "!ls -la".into();
        let rows = p.task_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, Some(Action::OneShot("ls -la".into())));
    }

    #[test]
    fn entries_have_menu_paths() {
        let p = palette();
        let label = |id| {
            p.entries
                .iter()
                .find(|e| e.action == Action::Command(id))
                .map(|e| e.label.as_str())
        };
        use crate::resources::cmd::*;
        assert_eq!(label(IDM_FILE_SAVEAS), Some("File: Save As..."));
        assert_eq!(
            label(IDM_EDIT_UPPERCASE),
            Some("Edit: Convert Case to: UPPERCASE")
        );
        assert_eq!(label(IDM_ABOUT), Some("Help: About NotepadEX"));
        assert_eq!(
            label(crate::resources::IDM_ABOUT_NPP),
            Some("Help: About Notepad++")
        );
        assert_eq!(
            label(crate::resources::IDM_ABOUT_ZED),
            Some("Help: About Zed")
        );
        assert_eq!(
            label(crate::resources::IDM_SUBMIT_FEEDBACK),
            Some("Help: Submit Feedback...")
        );
        // no label twice
        let mut labels: Vec<&str> = p.entries.iter().map(|e| e.label.as_str()).collect();
        let n = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), n);
    }

    /// Every command of every menu can be found in the palette.
    #[test]
    fn nothing_is_missing() {
        fn ids(items: &[MenuItem], out: &mut Vec<i32>) {
            for item in items {
                match item {
                    MenuItem::Item { id, .. } => out.push(*id),
                    MenuItem::Popup { items, .. } => ids(items, out),
                    MenuItem::Separator => {}
                }
            }
        }
        let p = palette();
        let has = |id: i32| p.entries.iter().any(|e| e.action == Action::Command(id));
        let mut wanted = Vec::new();
        // (the Run dialog's menu of variables holds no commands)
        for menu in ["IDR_M30_MENU", "IDR_SYSTRAYPOPUP_MENU"] {
            ids(&crate::resources::menu(menu).items, &mut wanted);
        }
        wanted.extend(
            crate::context_menu::editor_menu()
                .iter()
                .map(|e| e.id)
                .filter(|id| *id != 0),
        );
        wanted.extend(
            crate::context_menu::tab_menu()
                .iter()
                .map(|e| e.id)
                .filter(|id| *id != 0),
        );
        assert!(wanted.len() > 600, "{}", wanted.len());
        for id in wanted {
            assert!(has(id), "command {id} is missing from the palette");
        }
        // context menu entries are listed under their own names too
        let label = |l: &str| p.entries.iter().any(|e| e.label == l);
        assert!(label(
            "Tab Context Menu: Close Multiple Tabs: Close All BUT This"
        ));
        assert!(label(
            "Editor Context Menu: Style one token: Using 1st Style"
        ));
        assert!(label("Tray Icon Menu: New and Paste"));

        // every control of every Preferences page is a jump target
        let settings = p
            .entries
            .iter()
            .filter(|e| matches!(e.action, Action::Setting { .. }))
            .count();
        assert_eq!(
            settings,
            crate::dialogs::preference_settings().len() + crate::dialogs::PREFERENCE_PAGES.len()
        );
        assert!(settings > 250, "{settings}");
        assert!(label("Preferences: General: Status Bar: Hide"));
        assert!(label("Preferences: New Document"));
    }

    #[test]
    fn fuzzy_matching() {
        assert_eq!(fuzzy("", "anything"), Some((0, vec![])));
        assert!(fuzzy("xyz", "File: Save").is_none());
        let (_, pos) = fuzzy("fsa", "File: Save As...").unwrap();
        assert_eq!(pos, vec![0, 6, 7]); // adjacent characters win
        let (_, pos) = fuzzy("save as", "File: Save As...").unwrap();
        assert_eq!(pos, vec![6, 7, 8, 9, 11, 12]);
        // a tighter match scores higher
        let a = fuzzy("save", "File: Save").unwrap().0;
        let b = fuzzy("save", "Search: Advanced view elements").unwrap().0;
        assert!(a > b);
    }

    #[test]
    fn slash_commands() {
        let mut p = palette();
        p.slash = vec![
            SlashEntry {
                name: "docs".into(),
                description: "Look up docs".into(),
                requires_argument: true,
                extension: "Docs".into(),
            },
            SlashEntry {
                name: "now".into(),
                description: String::new(),
                requires_argument: false,
                extension: "Clock".into(),
            },
        ];
        p.show("/");
        assert_eq!(p.mode(), Mode::SlashCommands);
        let rows = p.rows(&[], 1, &|_| None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].action, Some(Action::Query("/docs ".into())));
        assert_eq!(
            rows[1].action,
            Some(Action::Slash {
                command: 1,
                args: vec![]
            })
        );
        p.query = "/docs ser".into();
        assert_eq!(p.slash_completion_request(), Some((0, vec!["ser".into()])));
        p.slash_completions = Some((
            p.query.clone(),
            vec![SlashCompletion {
                label: "serde".into(),
                new_text: "serde".into(),
                run: true,
            }],
        ));
        let rows = p.rows(&[], 1, &|_| None);
        assert_eq!(
            rows[0].action,
            Some(Action::Slash {
                command: 0,
                args: vec!["ser".into()]
            })
        );
        assert_eq!(
            rows[1].action,
            Some(Action::Slash {
                command: 0,
                args: vec!["serde".into()]
            })
        );
        p.query = "/docs ".into();
        assert_eq!(p.slash_completion_request(), Some((0, vec!["".into()])));
    }

    #[test]
    fn modes_and_rows() {
        let mut p = palette();
        let docs = vec![
            ("a.txt".to_string(), "/tmp/a.txt".to_string()),
            ("new 1".to_string(), "new 1".to_string()),
        ];
        let none = |_: i32| None;
        assert_eq!(p.mode(), Mode::Documents);
        assert_eq!(p.rows(&docs, 10, &none).len(), 2);
        p.query = "new".into();
        assert_eq!(
            p.rows(&docs, 10, &none)[0].action,
            Some(Action::Document(1))
        );
        p.query = ":25".into();
        assert_eq!(p.rows(&docs, 10, &none)[0].action, Some(Action::Line(10)));
        p.query = ":x".into();
        assert_eq!(p.rows(&docs, 10, &none)[0].action, None);
        p.query = "?".into();
        assert_eq!(p.rows(&docs, 10, &none).len(), HELP.len());
        p.query = ">save as".into();
        let rows = p.rows(&docs, 10, &none);
        assert_eq!(rows[0].label, "File: Save As...");
        // recently used commands come first when nothing is typed
        p.used("Help: About Notepad++");
        p.query = ">".into();
        let rows = p.rows(&docs, 10, &none);
        assert_eq!(rows[0].label, "Help: About Notepad++");
        assert!(rows[1].separator);
        p.query = ">zzzzqq".into();
        assert_eq!(p.rows(&docs, 10, &none)[0].action, None);
    }
}

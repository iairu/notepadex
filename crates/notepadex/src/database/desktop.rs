//! The panel, its connections and what runs on them.

use super::designer::{self, Designer, NewLink, Task};
use super::diagram::{self, Diagram};
use super::results::{self, Browse, Tab};
use super::saved::{self, Saved, Settings};
use super::windows::{self, Ask, Edit, EditAct, Review, ReviewAct, Risk};
use super::*;
use crate::agent::secrets;
use crate::motion::UiExt as _;
use crate::panels::Panel;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use egui::{pos2, vec2, Align2, Context, FontId, Rect, RichText, Sense};
use nex_db::{
    sql, ColumnInfo, Columns, Config, Connection, Details, Event, Format, Harm, Item, Kind, Limit,
    Namespace, TableKind,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most tabs a script opens, and lines Messages keeps.
const MAX_TABS: usize = 40;
const MAX_LOG: usize = 500;
/// The choices of "Rows"; the last is all of them.
const ROW_CHOICES: [usize; 5] = [100, 1000, 10_000, 100_000, usize::MAX];
/// The most rows an export of a whole table holds in memory.
const EXPORT_BYTES: usize = 1024 * 1024 * 1024;
/// The most statements the question before a run shows.
const MAX_RISKS: usize = 100;

/// A statement of a document: its text, the document's tab, and where it
/// starts (in characters).
#[derive(Debug, Clone, PartialEq)]
struct Statement {
    text: String,
    at: Option<(u64, usize)>,
}

/// What a run was started for.
enum Job {
    Script(Vec<Statement>),
    /// The rows of results tab `.0`.
    Browse(u64),
    /// The changes of results tab `.0`, and its table.
    Apply(u64, String),
    /// A whole table, into a file.
    Export {
        path: PathBuf,
        format: Format,
        table: String,
    },
    /// The plan of a statement.
    Explain(Statement),
    /// The SQL of designer `.0`.
    Design(u64),
}

/// A connection in use.
struct Open {
    conn: Connection,
    kind: Kind,
    /// "PostgreSQL 16.4", once connected.
    server: Option<String>,
    schema: Option<Vec<Namespace>>,
    schema_error: Option<String>,
    /// By schema and table.
    details: HashMap<(String, String), Result<Details, String>>,
    /// Those of every table, once they are known: for the SQL editor.
    columns: Option<Columns>,
    asked: HashSet<(String, String)>,
    in_transaction: bool,
    jobs: HashMap<u64, Job>,
}

impl Open {
    fn details(&mut self, schema: &str, table: &str) {
        let key = (schema.to_string(), table.to_string());
        if self.asked.insert(key) {
            self.conn.load_details(schema, table);
        }
    }

    fn refresh(&mut self) {
        self.details.clear();
        self.asked.clear();
        self.schema_error = None;
        self.conn.load_schema();
        self.conn.load_columns();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Info,
    Good,
    Error,
}

struct Line {
    level: Level,
    text: String,
    /// The document (its tab) and character to go to.
    at: Option<(u64, usize)>,
}

struct Keeping {
    edit: Edit,
    connect: bool,
    done: std::sync::mpsc::Receiver<Result<(), String>>,
}

#[derive(Default)]
pub struct Database {
    settings: Option<Settings>,
    open: HashMap<String, Open>,
    /// Why a connection could not be made, or ended.
    failed: HashMap<String, String>,
    /// Passwords typed in this run, by connection.
    passwords: HashMap<String, String>,
    /// The connection picked last, and those picked for a document.
    current: Option<String>,
    picked: HashMap<u64, String>,
    /// Nodes of the tree that are open: "id", "id/schema", "id/schema/table".
    expanded: HashSet<Vec<String>>,
    selected: Option<Vec<String>>,
    tree_filter: String,
    /// The tree's share of the panel.
    split: Option<f32>,
    tabs: Vec<Tab>,
    /// The results tab shown; none: Messages.
    active: Option<u64>,
    next_tab: u64,
    /// The plans shown so far, for their names.
    plans: usize,
    log: Vec<Line>,
    edit: Option<Edit>,
    /// A connection whose password is on its way into the credential store,
    /// which may ask the user first; then it is saved.
    keeping: Option<Keeping>,
    ask: Option<Ask>,
    /// What waits for the password of [`Database::ask`].
    after_ask: Option<Box<Act>>,
    /// A file opened from File > Open: connected in the next frame, where
    /// there is a context.
    opened: Option<String>,
    removing: Option<String>,
    value: Option<(String, String)>,
    review: Option<Review>,
    /// Statements that run once the user says yes, and their connection.
    risk: Option<(Risk, String, Vec<Statement>)>,
    /// The tab whose changes are to be discarded, and whether it closes.
    discarding: Option<(u64, bool)>,
    /// The windows that make or change a table.
    designers: Vec<Designer>,
    next_designer: u64,
    diagram: Option<Diagram>,
    /// A new table, or the diagram (true), for a connection whose schemas
    /// are not known yet.
    after_schema: Option<(String, bool)>,
}

/// What was clicked, done after the panel is drawn.
enum Act {
    Connect(String),
    Disconnect(String),
    Refresh(String),
    New,
    OpenFile,
    CreateFile,
    Edit(String),
    Remove(String),
    Pick(String),
    Browse(String, String, String),
    Reload(u64),
    Definition(String, String, String),
    NewDocument(String, String),
    Run(bool),
    /// The plan of the statement at the caret; measured or not.
    ExplainCaret(bool),
    /// Statements for a connection; asks first about some, see [`risk`].
    Execute(String, Vec<Statement>),
    /// The same, after a yes.
    ExecuteAsked(String, Vec<Statement>),
    /// Their plans.
    Explain(String, Vec<Statement>, bool),
    Stop,
    Go(u64, usize),
    CloseTab(u64),
    /// The SQL of a tab's changes, to look at and commit.
    Review(u64),
    /// Runs what was reviewed.
    Apply,
    Discard(u64),
    /// A window to make a table in a schema; without one, in the schema
    /// used first.
    NewTable(String, Option<String>),
    /// The same for a table there is, to change or drop it.
    Design(String, String, String, Task, Option<NewLink>),
    /// Runs the SQL a designer shows.
    RunDesign(u64),
    /// The tables of a schema and their links.
    Diagram(String, Option<String>),
    Export(u64, Format, Target),
    Rows(usize),
}

enum Target {
    File,
    Clipboard,
    Document,
    /// Every row of the table, into a file.
    WholeTable,
}

impl Database {
    fn settings(&mut self) -> &mut Settings {
        self.settings.get_or_insert_with(saved::load)
    }

    fn saved(&mut self, id: &str) -> Option<Saved> {
        let list = &self.settings().connections;
        list.iter().find(|c| c.config.id == id).cloned()
    }

    fn title(&mut self, id: &str) -> String {
        self.saved(id).map(|s| s.config.title()).unwrap_or_default()
    }

    /// The connection's name, for a window that changes something on it.
    fn title_marked(&mut self, id: &str) -> String {
        match self.saved(id) {
            Some(s) if s.config.production => format!("{} (production)", s.config.title()),
            Some(s) => s.config.title(),
            None => String::new(),
        }
    }

    /// Changes the saved connections; what fails goes to Messages.
    fn update(&mut self, change: impl FnOnce(&mut Settings)) {
        let (s, result) = saved::update(change);
        self.settings = Some(s);
        if let Err(e) = result {
            self.say(
                Level::Error,
                format!("The connections could not be saved: {e}"),
                None,
            );
        }
    }

    fn say(&mut self, level: Level, text: impl Into<String>, at: Option<(u64, usize)>) {
        self.log.push(Line {
            level,
            text: text.into(),
            at,
        });
        let more = self.log.len().saturating_sub(MAX_LOG);
        self.log.drain(..more);
    }

    /// The connection a document's statements run on.
    fn target(&mut self, tab: Option<u64>) -> Option<String> {
        let picked = tab.and_then(|t| self.picked.get(&t).cloned());
        let wanted = picked.or_else(|| self.current.clone());
        // when nothing is picked: the only one in use
        let mut used = self.open.keys();
        let used = used.next().cloned().filter(|_| used.next().is_none());
        let list = &self.settings().connections;
        match wanted {
            Some(id) if list.iter().any(|c| c.config.id == id) => Some(id),
            _ => match list.as_slice() {
                [only] => Some(only.config.id.clone()),
                _ => used,
            },
        }
    }

    /// Connects, unless it is connected. False when that cannot start: a
    /// password is asked for first (then `after` is done).
    fn connect(&mut self, ctx: &Context, id: &str, after: Option<Act>) -> bool {
        if self.open.contains_key(id) {
            return true;
        }
        let Some(s) = self.saved(id) else {
            return false;
        };
        let typed = self.passwords.get(id).cloned();
        if s.config.needs_password() && typed.is_none() && !s.password_saved {
            self.ask = Some(Ask {
                conn: id.to_string(),
                ssh: None,
                title: s.config.title(),
                password: String::new(),
                focus: true,
            });
            self.after_ask = after.map(Box::new);
            return false;
        }
        self.failed.remove(id);
        let kind = s.config.kind;
        let none = !s.config.needs_password();
        let account = saved::account(id);
        let password = move || match typed {
            Some(p) => Ok(p),
            None if none => Ok(String::new()),
            None => secrets::read_password(&account)
                .ok_or_else(|| "The saved password could not be read. Type it again.".to_string()),
        };
        let repaint = ctx.clone();
        nex_core::ssh_key::ask_again();
        #[cfg(test)]
        start_process();
        let conn = Connection::open(s.config, password, move || repaint.request_repaint());
        conn.load_schema();
        conn.load_columns();
        self.open.insert(
            id.to_string(),
            Open {
                conn,
                kind,
                server: None,
                schema: None,
                schema_error: None,
                details: HashMap::new(),
                columns: None,
                asked: HashSet::new(),
                in_transaction: false,
                jobs: HashMap::new(),
            },
        );
        self.expanded.insert(vec![id.to_string()]);
        true
    }

    fn disconnect(&mut self, id: &str) {
        // it may be another database when it is connected again
        self.risk.take_if(|(_, conn, _)| conn == id);
        let Some(o) = self.open.remove(id) else {
            return;
        };
        let title = self.title(id);
        if o.in_transaction {
            self.say(
                Level::Info,
                format!("{title}: disconnected; its open transaction was rolled back."),
                None,
            );
        }
        self.abandon(id, o.jobs, "Disconnected.");
    }

    /// The jobs of a connection that is gone.
    fn abandon(&mut self, id: &str, jobs: HashMap<u64, Job>, why: &str) {
        let title = self.title(id);
        // tables being read, also those that wait for their columns first
        for t in self.tabs.iter_mut().filter(|t| t.busy && t.conn == id) {
            t.busy = false;
            t.error = Some(why.to_string());
        }
        for d in self.designers.iter_mut().filter(|d| d.conn == id) {
            if d.waits() {
                d.error = Some(why.to_string());
            }
        }
        if let Some(d) = self.diagram.as_mut().filter(|d| d.conn == id && d.busy) {
            d.put(Err(why.to_string()));
        }
        for job in jobs.into_values() {
            match job {
                Job::Browse(_) => {}
                Job::Apply(tab, table) => {
                    // it may have ended while it committed
                    let text = format!("{why} It is not known whether the changes to {table} were made: look at the table before you commit them again.");
                    self.say(Level::Error, format!("{title}: {text}"), None);
                    if let Some(r) = self.review.as_mut().filter(|r| r.tab == tab) {
                        r.running = false;
                        r.error = Some(text);
                    }
                }
                Job::Script(_) | Job::Explain(_) => {
                    self.say(Level::Error, format!("{title}: {why}"), None);
                    self.active = None;
                }
                Job::Design(id) => {
                    if let Some(d) = self.designers.iter_mut().find(|d| d.id == id) {
                        d.running = false;
                        d.error = Some(format!(
                            "{why} It is not known whether the statements were made: look at the table first."
                        ));
                    }
                }
                Job::Export { path, .. } => self.say(
                    Level::Error,
                    format!("{} was not written: {why}", path.display()),
                    None,
                ),
            }
        }
    }

    /// Reads the rows of a table's tab.
    fn load(&mut self, tab: u64) {
        let rows = Limit::rows(results::PAGE);
        let id = self
            .tabs
            .iter()
            .find(|t| t.id == tab)
            .map(|t| t.conn.clone());
        let read_only = id
            .and_then(|id| self.saved(&id))
            .is_some_and(|s| s.config.read_only);
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) else {
            return;
        };
        let (Some(b), Some(o)) = (&mut t.browse, self.open.get_mut(&t.conn)) else {
            return;
        };
        // what is not committed yet belongs to the rows shown
        if !t.changes.is_empty() {
            return;
        }
        t.busy = true;
        t.error = None;
        // its primary key first: the order of the pages
        let key = (b.schema.clone(), b.table.clone());
        let Some(d) = o.details.get(&key) else {
            o.details(&key.0, &key.1);
            return;
        };
        if let Ok(d) = d {
            b.key = d
                .columns
                .iter()
                .filter(|c| c.primary)
                .map(|c| c.name.clone())
                .collect();
        }
        t.columns = d
            .as_ref()
            .map_or_else(|_| Vec::new(), |d| d.columns.clone());
        let is_view = o.schema.iter().flatten().any(|n| {
            n.name == b.schema
                && n.tables
                    .iter()
                    .any(|x| x.name == b.table && x.kind == TableKind::View)
        });
        t.locked = if read_only {
            Some("The connection is read-only.".into())
        } else if is_view {
            Some("The rows of a view cannot be changed here.".into())
        } else {
            let e = d.as_ref().err();
            e.map(|e| format!("The columns of the table are not known: {e}"))
        };
        match b.query(o.kind, false) {
            Ok(q) => {
                t.sql = q.clone();
                let run = o.conn.run(vec![q], rows);
                o.jobs.insert(run, Job::Browse(tab));
            }
            Err(e) => {
                t.busy = false;
                t.error = Some(e);
            }
        }
    }

    fn event(&mut self, id: &str, event: Event) {
        let title = self.title(id);
        let Some(o) = self.open.get_mut(id) else {
            return;
        };
        match event {
            Event::Connected(server) => {
                self.say(
                    Level::Good,
                    crate::said!("{title}: connected to {server}"),
                    None,
                );
                if let Some(o) = self.open.get_mut(id) {
                    o.server = Some(server);
                }
            }
            Event::Failed(e) => {
                let o = self.open.remove(id).expect("open");
                // typed wrong, perhaps: ask again
                self.passwords.remove(id);
                self.say(Level::Error, format!("{title}: {}", e.message), None);
                self.active = None;
                self.failed.insert(id.to_string(), e.message);
                self.abandon(id, o.jobs, "Not connected.");
            }
            Event::SshRefused(said) => {
                let mut o = self.open.remove(id).expect("open");
                let server = self.saved(id).and_then(|s| s.config.ssh_server().ok()?);
                let Some(server) = server else {
                    return;
                };
                self.say(Level::Error, format!("{title}: SSH: {said}"), None);
                self.failed.insert(id.to_string(), said.clone());
                // what it was wanted for goes on after the password
                let again = o.jobs.keys().copied().min().and_then(|run| {
                    if let Some(Job::Script(list)) = o.jobs.get(&run) {
                        let list = list.clone();
                        o.jobs.remove(&run);
                        Some(Act::Execute(id.to_string(), list))
                    } else {
                        None
                    }
                });
                let browsing = self.tabs.iter().find(|t| t.busy && t.conn == id);
                let again = again.or(browsing.map(|t| Act::Reload(t.id)));
                self.abandon(id, o.jobs, "Not connected.");
                self.after_ask = again.map(Box::new);
                self.ask = Some(Ask {
                    conn: id.to_string(),
                    ssh: Some((server, said)),
                    title,
                    password: String::new(),
                    focus: true,
                });
            }
            Event::Reconnected => {
                o.in_transaction = false;
                self.say(
                    Level::Info,
                    format!("{title}: the connection was lost and made again; temporary tables and an open transaction are gone."),
                    None,
                );
            }
            Event::Schema(Ok(s)) => {
                // a lone schema needs no click
                if let [only] = s.as_slice() {
                    self.expanded.insert(vec![id.into(), only.name.clone()]);
                } else if let Some(first) = s.first().filter(|_| o.schema.is_none()) {
                    self.expanded.insert(vec![id.into(), first.name.clone()]);
                }
                o.schema = Some(s);
            }
            Event::Schema(Err(e)) => o.schema_error = Some(e.message),
            // without them the tables are asked about one by one
            Event::Columns(c) => o.columns = Some(c.unwrap_or_default()),
            Event::Details {
                schema,
                table,
                result,
            } => {
                o.details.insert(
                    (schema.clone(), table.clone()),
                    result.map_err(|e| e.message),
                );
                let waiting: Vec<u64> = self
                    .tabs
                    .iter()
                    .filter(|t| t.busy && t.conn == id)
                    .filter(|t| {
                        t.browse
                            .as_ref()
                            .is_some_and(|b| b.schema == schema && b.table == table)
                    })
                    .map(|t| t.id)
                    .collect();
                for t in waiting {
                    self.load(t);
                }
            }
            Event::Designs {
                schema,
                table,
                result,
            } => {
                let result = result.map_err(|e| e.message);
                match table {
                    Some(table) => {
                        let waiting = self.designers.iter_mut().filter(|d| {
                            d.waits() && d.conn == id && d.schema == schema && d.table == table
                        });
                        for d in waiting {
                            d.put(result.clone());
                        }
                    }
                    None => {
                        let shown = self.diagram.as_mut();
                        if let Some(d) = shown.filter(|d| d.conn == id && d.schema == schema) {
                            d.put(result);
                        }
                    }
                }
            }
            Event::Statement {
                run,
                index,
                seconds,
                result,
            } => {
                let Some(job) = o.jobs.get(&run) else {
                    return;
                };
                match job {
                    Job::Browse(tab) => {
                        let tab = *tab;
                        // a newer read of the same table is on its way
                        let newer = o
                            .jobs
                            .iter()
                            .any(|(r, j)| *r > run && matches!(j, Job::Browse(t) if *t == tab));
                        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && !newer) {
                            match result {
                                Ok(sets) => {
                                    t.put(sets.into_iter().next().unwrap_or_default(), seconds)
                                }
                                Err(e) => {
                                    t.busy = false;
                                    t.error = Some(e.message);
                                }
                            }
                        }
                    }
                    Job::Export {
                        path,
                        format,
                        table,
                    } => {
                        let written = result.map_err(|e| e.message).and_then(|sets| {
                            let set = sets.into_iter().next().unwrap_or_default();
                            let all: Vec<usize> = (0..set.rows.len()).collect();
                            let text = nex_db::export(&set, &all, *format, o.kind, Some(table));
                            nex_core::safe_write::write(path, text).map_err(|e| e.to_string())?;
                            Ok((all.len(), set.truncated))
                        });
                        let name = path.display().to_string();
                        match written {
                            Ok((n, false)) => {
                                self.say(Level::Good, format!("{n} rows written to {name}"), None)
                            }
                            Ok((n, true)) => self.say(
                                Level::Error,
                                format!("Only the first {n} rows were written to {name}: the table is too large to hold in memory."),
                                None,
                            ),
                            Err(e) => {
                                self.say(Level::Error, format!("{name} was not written: {e}"), None)
                            }
                        }
                        self.active = None;
                    }
                    // have an event of their own
                    Job::Apply(..) | Job::Explain(_) | Job::Design(_) => {}
                    Job::Script(list) => {
                        let Some(s) = list.get(index).cloned() else {
                            return;
                        };
                        let kind = o.kind;
                        self.statement(id, kind, s, seconds, result);
                    }
                }
            }
            Event::Plan {
                run,
                seconds,
                result,
            } => {
                let Some(Job::Explain(s)) = o.jobs.get(&run) else {
                    return;
                };
                let (s, kind) = (s.clone(), o.kind);
                match result {
                    Ok(plan) => self.show_plan(id, kind, s, seconds, plan),
                    Err(e) => self.refused(&s, e),
                }
            }
            Event::Applied {
                run,
                seconds,
                result,
            } => match o.jobs.get(&run) {
                Some(Job::Apply(tab, table)) => {
                    let (tab, table) = (*tab, table.clone());
                    self.applied(tab, table, seconds, result);
                }
                Some(Job::Design(designer)) => {
                    let designer = *designer;
                    self.designed(designer, seconds, result);
                }
                _ => {}
            },
            Event::Done {
                run,
                in_transaction,
            } => {
                o.in_transaction = in_transaction;
                let job = o.jobs.remove(&run);
                // CREATE, DROP... : the tree follows
                if let Some(Job::Script(list)) = job {
                    let changes = |s: &Statement| {
                        matches!(
                            sql::first_word(&s.text, o.kind).as_str(),
                            "CREATE" | "DROP" | "ALTER" | "RENAME" | "ATTACH" | "DETACH" | "USE"
                        )
                    };
                    if list.iter().any(changes) {
                        o.refresh();
                    }
                }
            }
        }
    }

    /// The changes of a tab were made, or none of them.
    fn applied(
        &mut self,
        tab: u64,
        table: String,
        seconds: f32,
        result: Result<Vec<String>, nex_db::ApplyError>,
    ) {
        let review = self.review.take_if(|r| r.tab == tab);
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
            t.busy = false;
            if result.is_ok() {
                t.discard();
            }
        }
        match result {
            Ok(messages) => {
                for m in messages {
                    self.say(Level::Info, m, None);
                }
                let (n, open) = review.map_or((0, false), |r| (r.sql.len(), r.in_transaction));
                let rows = match n {
                    0 => "rows".to_string(),
                    1 => "1 row".to_string(),
                    n => crate::said!("{n} rows"),
                };
                let open = if open {
                    ", in the open transaction"
                } else {
                    ""
                };
                self.say(
                    Level::Good,
                    format!("{seconds:.3} s, {rows} of {table} changed{open}"),
                    None,
                );
                self.load(tab);
            }
            Err(e) => {
                let mut text = e.message;
                if let Some(s) = e.index.and_then(|i| review.as_ref()?.sql.get(i)) {
                    text = format!("{text}\n    {}", one_line(s, 200));
                }
                self.say(
                    Level::Error,
                    format!("No change was made to {table}: {text}"),
                    None,
                );
                self.review = review.map(|r| Review {
                    running: false,
                    error: Some(text),
                    ..r
                });
            }
        }
    }

    /// The statements of a designer were made, or not.
    fn designed(&mut self, id: u64, seconds: f32, result: Result<Vec<String>, nex_db::ApplyError>) {
        let Some(i) = self.designers.iter().position(|d| d.id == id) else {
            return;
        };
        let conn = self.designers[i].conn.clone();
        let schema = self.designers[i].schema.clone();
        let ok = result.is_ok();
        match result {
            Ok(messages) => {
                let d = self.designers.remove(i);
                for m in messages {
                    self.say(Level::Info, m, None);
                }
                let (name, what) = match d.task {
                    Task::Create => (&d.new.name, "the table was made"),
                    Task::Change => (&d.table, "the table was changed"),
                    Task::Drop => (&d.table, "the table was deleted"),
                };
                let text = format!("{name}: {} ({seconds:.3} s)", crate::native_lang::ui(what));
                self.say(Level::Good, text, None);
                // its rows, if they are shown
                let gone =
                    d.task == Task::Drop || (d.task == Task::Change && d.new.name != d.table);
                let of = |t: &&Tab| {
                    let b = t.browse.as_ref();
                    t.conn == d.conn
                        && b.is_some_and(|b| b.schema == d.schema && b.table == d.table)
                };
                let shown: Vec<u64> = self.tabs.iter().filter(of).map(|t| t.id).collect();
                for t in shown {
                    if gone {
                        self.close_tab(t);
                    } else {
                        // a sort or filter may name a column that is gone
                        if let Some(b) = self
                            .tabs
                            .iter_mut()
                            .find(|x| x.id == t)
                            .and_then(|x| x.browse.as_mut())
                        {
                            b.sort = None;
                        }
                    }
                }
            }
            Err(e) => {
                let d = &mut self.designers[i];
                d.running = false;
                let mut text = e.message;
                if let Some(s) = e.index.and_then(|i| d.sql.as_ref()?.get(i)) {
                    text = format!("{text}\n    {}", one_line(s, 200));
                }
                d.error = Some(text);
            }
        }
        // also after an error: MySQL keeps what was made before it
        if let Some(o) = self.open.get_mut(&conn) {
            o.refresh();
            if let Some(d) = self.diagram.as_mut().filter(|d| d.conn == conn) {
                d.busy = true;
                o.conn.load_designs(&d.schema, None);
            }
        }
        if ok {
            let again: Vec<u64> = self
                .tabs
                .iter()
                .filter(|t| t.conn == conn && t.browse.as_ref().is_some_and(|b| b.schema == schema))
                .map(|t| t.id)
                .collect();
            for t in again {
                self.load(t);
            }
        }
    }

    /// The schema whose tables need no name of a schema before them.
    fn first_schema(&self, conn: &str) -> Option<String> {
        let all = self.open.get(conn)?.schema.as_ref()?;
        let first = all.iter().find(|n| n.default).or(all.first());
        first.map(|n| n.name.clone())
    }

    fn read_only(&mut self, conn: &str) -> bool {
        self.saved(conn).is_some_and(|s| s.config.read_only)
    }

    /// Opens a window to make a table, or to change or drop one.
    fn design(
        &mut self,
        conn: String,
        schema: String,
        table: Option<(String, Task)>,
        link: Option<NewLink>,
    ) {
        let on = self.title_marked(&conn);
        let Some(o) = self.open.get(&conn) else {
            return;
        };
        self.next_designer += 1;
        let mut d = Designer::new(self.next_designer, conn, on, o.kind, schema);
        if let Some((table, task)) = table {
            // one window for each table
            let there = |x: &Designer| {
                x.conn == d.conn && x.schema == d.schema && x.table == table && x.task == task
            };
            if self.designers.iter().any(there) && link.is_none() {
                return;
            }
            if task == Task::Change {
                o.conn.load_designs(&d.schema, Some(&table));
            }
            d = d.of(table, task);
            d.link = link;
        }
        self.designers.push(d);
    }

    /// Runs the SQL a designer shows.
    fn run_design(&mut self, id: u64) {
        let Some(d) = self.designers.iter_mut().find(|d| d.id == id && !d.running) else {
            return;
        };
        let Some(o) = self.open.get_mut(&d.conn) else {
            d.error = Some("Not connected. Connect in the Database panel first.".into());
            return;
        };
        if let Some(sql) = d.sql.clone() {
            d.running = true;
            d.error = None;
            let run = o.conn.alter(sql);
            o.jobs.insert(run, Job::Design(id));
        }
    }

    /// Shows the SQL of a tab's changes.
    fn start_review(&mut self, tab: u64) {
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) else {
            return;
        };
        if !t.finish(None) || !t.changed() || t.busy {
            return;
        }
        let sql = match t.statements() {
            Ok(sql) => sql,
            Err(e) => {
                t.note = Some(e);
                return;
            }
        };
        let (conn, table) = (t.conn.clone(), t.title.clone());
        self.review = Some(Review {
            tab,
            table,
            on: self.title_marked(&conn),
            sql,
            in_transaction: self.open.get(&conn).is_some_and(|o| o.in_transaction),
            running: false,
            error: None,
        });
    }

    /// Runs the SQL that was reviewed.
    fn apply(&mut self, ctx: &Context) {
        let Some(r) = self.review.as_ref().filter(|r| !r.running) else {
            return;
        };
        let tab = r.tab;
        let Some(id) = self
            .tabs
            .iter()
            .find(|t| t.id == tab)
            .map(|t| t.conn.clone())
        else {
            self.review = None;
            return;
        };
        if !self.connect(ctx, &id, Some(Act::Apply)) {
            return;
        }
        let (Some(o), Some(r), Some(t)) = (
            self.open.get_mut(&id),
            self.review.as_mut(),
            self.tabs.iter_mut().find(|t| t.id == tab),
        ) else {
            return;
        };
        // one was started or ended since: what the window says must be so
        if r.in_transaction != o.in_transaction {
            r.in_transaction = o.in_transaction;
            r.error = Some(
                if o.in_transaction {
                    "A transaction was started meanwhile."
                } else {
                    "The open transaction has ended."
                }
                .into(),
            );
            return;
        }
        r.running = true;
        r.error = None;
        t.busy = true;
        t.error = None;
        let run = o.conn.apply(r.sql.clone());
        o.jobs.insert(run, Job::Apply(tab, r.table.clone()));
    }

    fn close_tab(&mut self, id: u64) {
        self.tabs.retain(|t| t.id != id);
        self.review.take_if(|r| r.tab == id);
        if self.active == Some(id) {
            self.active = self.tabs.last().map(|t| t.id);
        }
    }

    /// The database did not run a statement: why, and the place it is about.
    fn refused(&mut self, s: &Statement, e: nex_db::Error) {
        let at = s.at.map(|(tab, start)| {
            let offset = e.offset.filter(|o| s.text.is_char_boundary(*o));
            let more = offset.map_or(0, |o| s.text[..o].chars().count());
            (tab, start + more)
        });
        let short = one_line(&s.text, 80);
        self.say(Level::Error, format!("{}\n    {short}", e.message), at);
        self.active = None;
    }

    /// A plan has a tab of its own, which stays: to be compared with the
    /// next one.
    fn show_plan(&mut self, id: &str, kind: Kind, s: Statement, seconds: f32, plan: nex_db::Plan) {
        let plans: Vec<u64> = self
            .tabs
            .iter()
            .filter(|t| t.plan.is_some())
            .map(|t| t.id)
            .collect();
        if plans.len() >= MAX_TABS {
            self.close_tab(plans[0]);
        }
        self.plans += 1;
        self.next_tab += 1;
        let mut t = Tab::new(
            self.next_tab,
            crate::said!("Plan {}", self.plans),
            id.to_string(),
            kind,
        );
        t.sql = s.text;
        t.seconds = seconds;
        t.plan = Some(plan);
        self.active = Some(t.id);
        self.tabs.push(t);
    }

    /// A statement of a script ended.
    fn statement(
        &mut self,
        id: &str,
        kind: Kind,
        s: Statement,
        seconds: f32,
        result: Result<Vec<nex_db::ResultSet>, nex_db::Error>,
    ) {
        let short = one_line(&s.text, 80);
        match result {
            Err(e) => self.refused(&s, e),
            Ok(sets) => {
                let mut affected = None;
                for mut set in sets {
                    for m in std::mem::take(&mut set.messages) {
                        self.say(Level::Info, m, s.at);
                    }
                    if set.affected.is_some() {
                        affected = set.affected;
                    }
                    if set.columns.is_empty() {
                        continue;
                    }
                    let scripts = self.tabs.iter().filter(|t| t.is_result()).count();
                    if scripts >= MAX_TABS {
                        self.say(
                            Level::Info,
                            format!("No more than {MAX_TABS} results are shown."),
                            s.at,
                        );
                        continue;
                    }
                    self.next_tab += 1;
                    let mut t = Tab::new(
                        self.next_tab,
                        crate::said!("Result {}", scripts + 1),
                        id.to_string(),
                        kind,
                    );
                    t.sql = s.text.clone();
                    t.put(set, seconds);
                    if scripts == 0 {
                        self.active = Some(t.id);
                    }
                    self.tabs.push(t);
                }
                let rows = affected.map_or(String::new(), |n| match n {
                    1 => ", 1 row changed".into(),
                    n => crate::said!(", {n} rows changed"),
                });
                self.say(
                    Level::Good,
                    format!("{seconds:.3} s{rows}    {short}"),
                    s.at,
                );
            }
        }
    }
}

/// What to ask before the statements run; `None`: nothing.
fn risk(on: String, kind: Kind, production: bool, list: &[Statement]) -> Option<Risk> {
    let mut found = Vec::new();
    let (mut risky, mut commits) = (0, false);
    for s in list {
        for d in nex_db::dangers(&s.text, kind, production) {
            risky += 1;
            commits |= kind == Kind::MySql
                && matches!(d.harm, Harm::Drop | Harm::DropPart | Harm::Truncate);
            if found.len() < MAX_RISKS {
                found.push((d.harm, one_line(&d.text, 200)));
            }
        }
    }
    (risky > 0).then_some(Risk {
        on,
        production,
        found,
        risky,
        all: list.len(),
        commits,
    })
}

/// A statement on one line, cut short.
fn one_line(text: &str, max: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let line = words.join(" ");
    match line.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line,
    }
}

/// The statements of a text to run: those of the selection, else the one at
/// the caret, else (`all`) every one. Positions are in characters.
fn statements(
    text: &str,
    selection: Option<(usize, usize)>,
    caret: usize,
    all: bool,
    kind: Kind,
) -> Vec<(String, usize)> {
    let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(i, _)| i);
    let (from, part) = match selection.filter(|(a, b)| !all && a < b) {
        Some((a, b)) => (byte(a), &text[byte(a)..byte(b)]),
        None => (0, text),
    };
    let found = if all || selection.is_some_and(|(a, b)| a < b) {
        sql::split(part, kind)
    } else {
        sql::statement_at(part, kind, byte(caret))
            .into_iter()
            .collect()
    };
    found
        .into_iter()
        .map(|r| {
            let start = text[..from + r.start].chars().count();
            (part[r].to_string(), start)
        })
        .collect()
}

// ----- commands ----------------------------------------------------------------

pub fn run(app: &mut App, ctx: &Context, id: i32) {
    match id {
        CMD_DATABASE => app.panels.toggle(Panel::Database),
        CMD_DB_RUN | CMD_DB_RUN_ALL => act(app, ctx, Act::Run(id == CMD_DB_RUN_ALL)),
        CMD_DB_EXPLAIN | CMD_DB_MEASURE => act(app, ctx, Act::ExplainCaret(id == CMD_DB_MEASURE)),
        CMD_DB_STOP => act(app, ctx, Act::Stop),
        CMD_DB_NEW => {
            // where the connection will be
            app.panels.show(Panel::Database);
            act(app, ctx, Act::New);
        }
        CMD_DB_OPEN_FILE => act(app, ctx, Act::OpenFile),
        CMD_DB_NEW_TABLE | CMD_DB_DIAGRAM => {
            let tab = document(app).map(|i| app.tabs[i].id);
            app.panels.show(Panel::Database);
            match app.database.target(tab) {
                Some(conn) if id == CMD_DB_NEW_TABLE => act(app, ctx, Act::NewTable(conn, None)),
                Some(conn) => act(app, ctx, Act::Diagram(conn, None)),
                None => {
                    app.database.active = None;
                    app.database.say(
                        Level::Error,
                        "Choose a connection at the top of the panel, or make one with New.",
                        None,
                    );
                }
            }
        }
        _ => {}
    }
}

/// Whether `path` is a SQLite file.
pub fn is_database(path: &Path) -> bool {
    nex_db::is_sqlite(path)
}

/// File > Open of a SQLite file: it opens in the panel. (A file the hex
/// editor opens by its extension is left to it.)
pub fn open_file(app: &mut App, path: &Path) {
    let id = file_connection(app, path);
    app.panels.show(Panel::Database);
    app.database.failed.remove(&id);
    app.database.current = Some(id.clone());
    app.database.opened = Some(id);
}

/// The connection of a SQLite file, made when there is none.
fn file_connection(app: &mut App, path: &Path) -> String {
    let path = path.display().to_string();
    if let Some(s) = saved::of_file(app.database.settings(), &path) {
        return s.config.id.clone();
    }
    let config = Config {
        id: saved::new_id(),
        path,
        ..Default::default()
    };
    let id = config.id.clone();
    app.database.update(|s| {
        s.connections.push(Saved {
            config,
            password_saved: false,
        })
    });
    id
}

/// The active document's own tab.
fn document(app: &App) -> Option<usize> {
    let last = app.tabs.len().checked_sub(1)?;
    Some(crate::views::document_index(app, app.active.min(last)))
}

fn new_document(app: &mut App, text: &str) {
    app.new_document();
    let tab = app.tab();
    tab.doc.insert(text);
    let id = tab.id;
    if let Some(l) = nex_core::lang::by_name("sql") {
        app.lsp.chosen.insert(id, l);
    }
}

fn act(app: &mut App, ctx: &Context, what: Act) {
    match what {
        Act::New => app.database.edit = Some(Edit::new()),
        Act::Edit(id) => {
            if let Some(s) = app.database.saved(&id) {
                app.database.edit = Some(Edit::of(&s));
            }
        }
        Act::Remove(id) => app.database.removing = Some(id),
        Act::OpenFile => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Open SQLite File")
                .add_filter("SQLite", &["db", "sqlite", "sqlite3", "db3", "s3db"])
                .add_filter("All types", &["*"])
                .pick_file()
            {
                let id = file_connection(app, &p);
                app.panels.show(Panel::Database);
                app.database.current = Some(id.clone());
                app.database.connect(ctx, &id, None);
            }
        }
        Act::CreateFile => {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("New SQLite File")
                .set_file_name("database.db")
                .save_file()
            {
                match nex_db::create_sqlite(&p) {
                    Ok(()) => {
                        let id = file_connection(app, &p);
                        app.database.current = Some(id.clone());
                        app.database.connect(ctx, &id, None);
                    }
                    Err(e) => app
                        .dialogs
                        .message(TITLE, crate::said!("Cannot make \"{}\".\n{e}", p.display())),
                }
            }
        }
        Act::Connect(id) => {
            app.database.connect(ctx, &id, None);
        }
        Act::Disconnect(id) => app.database.disconnect(&id),
        Act::Refresh(id) => {
            if let Some(o) = app.database.open.get_mut(&id) {
                o.refresh();
            }
        }
        Act::Pick(id) => {
            if let Some(i) = document(app) {
                let tab = app.tabs[i].id;
                app.database.picked.insert(tab, id.clone());
            }
            app.database.current = Some(id);
        }
        Act::Browse(id, schema, table) => {
            let db = &mut app.database;
            let again = Act::Browse(id.clone(), schema.clone(), table.clone());
            if !db.connect(ctx, &id, Some(again)) {
                return;
            }
            let there = db.tabs.iter().find(|t| {
                t.conn == id
                    && t.browse
                        .as_ref()
                        .is_some_and(|b| b.schema == schema && b.table == table)
            });
            let tab = match there {
                Some(t) => t.id,
                None => {
                    db.next_tab += 1;
                    let kind = db.open[&id].kind;
                    let mut t = Tab::new(db.next_tab, table.clone(), id, kind);
                    t.browse = Some(Browse {
                        schema,
                        table,
                        ..Default::default()
                    });
                    db.tabs.push(t);
                    db.next_tab
                }
            };
            db.active = Some(tab);
            db.load(tab);
        }
        Act::Reload(tab) => {
            let db = &mut app.database;
            let Some(id) = db.tabs.iter().find(|t| t.id == tab).map(|t| t.conn.clone()) else {
                return;
            };
            if db.connect(ctx, &id, Some(Act::Reload(tab))) {
                db.load(tab);
            }
        }
        Act::Definition(id, schema, table) => {
            let text = app.database.open.get(&id).and_then(|o| {
                let d = o.details.get(&(schema, table))?.as_ref().ok()?;
                Some(d.definition.clone())
            });
            if let Some(text) = text {
                new_document(app, &text);
                act(app, ctx, Act::Pick(id));
            }
        }
        Act::NewDocument(id, text) => {
            new_document(app, &text);
            act(app, ctx, Act::Pick(id));
        }
        Act::Run(all) => {
            if let Some((id, list)) = document_statements(app, ctx, all) {
                act(app, ctx, Act::Execute(id, list));
            }
        }
        Act::ExplainCaret(measure) => {
            if let Some((id, list)) = document_statements(app, ctx, false) {
                act(app, ctx, Act::Explain(id, list, measure));
            }
        }
        Act::Explain(id, list, measure) => {
            let db = &mut app.database;
            let after = Act::Explain(id.clone(), list.clone(), measure);
            if !db.connect(ctx, &id, Some(after)) {
                return;
            }
            db.active = None;
            if let Some(o) = db.open.get_mut(&id) {
                for s in list.into_iter().take(MAX_TABS) {
                    let run = o.conn.explain(s.text.clone(), measure);
                    o.jobs.insert(run, Job::Explain(s));
                }
            }
        }
        Act::Execute(id, list) => {
            let db = &mut app.database;
            if !db.connect(ctx, &id, Some(Act::Execute(id.clone(), list.clone()))) {
                return;
            }
            let Some(config) = db.saved(&id).map(|s| s.config) else {
                return;
            };
            let on = config.title();
            db.risk = risk(on, config.kind, config.production, &list)
                .map(|r| (r, id.clone(), list.clone()));
            if db.risk.is_none() {
                act(app, ctx, Act::ExecuteAsked(id, list));
            }
        }
        Act::ExecuteAsked(id, list) => {
            let db = &mut app.database;
            let after = Act::ExecuteAsked(id.clone(), list.clone());
            if !db.connect(ctx, &id, Some(after)) {
                return;
            }
            let limit = Limit::rows(db.settings().rows);
            // the results of the script before make room
            db.tabs.retain(|t| !t.is_result());
            db.active = None;
            if let Some(o) = db.open.get_mut(&id) {
                let texts = list.iter().map(|s| s.text.clone()).collect();
                let run = o.conn.run(texts, limit);
                o.jobs.insert(run, Job::Script(list));
            }
        }
        Act::Stop => {
            for o in app.database.open.values() {
                o.conn.cancel();
            }
        }
        Act::Go(tab, at) => {
            if let Some(i) = app.tabs.iter().position(|t| t.id == tab) {
                app.activate(i);
                let doc = &mut app.tabs[i].doc;
                doc.set_caret(at.min(doc.len_chars()), false);
                app.tabs[i].view.reveal_caret = true;
            }
        }
        Act::CloseTab(id) => {
            let db = &mut app.database;
            if db.tabs.iter().any(|t| t.id == id && t.changed()) {
                db.discarding = Some((id, true));
            } else {
                db.close_tab(id);
            }
        }
        Act::Review(id) => app.database.start_review(id),
        Act::Apply => app.database.apply(ctx),
        Act::Discard(id) => app.database.discarding = Some((id, false)),
        Act::NewTable(id, schema) => {
            let db = &mut app.database;
            if db.read_only(&id) {
                app.notify(ctx, "The connection is read-only");
                return;
            }
            let after = Act::NewTable(id.clone(), schema.clone());
            if !db.connect(ctx, &id, Some(after)) {
                return;
            }
            match schema.or_else(|| db.first_schema(&id)) {
                Some(s) => db.design(id, s, None, None),
                // connecting: once its schemas are known
                None => db.after_schema = Some((id, false)),
            }
        }
        Act::Design(id, schema, table, task, link) => {
            let db = &mut app.database;
            if db.read_only(&id) {
                app.notify(ctx, "The connection is read-only");
                return;
            }
            let after = Act::Design(
                id.clone(),
                schema.clone(),
                table.clone(),
                task,
                link.clone(),
            );
            if db.connect(ctx, &id, Some(after)) {
                db.design(id, schema, Some((table, task)), link);
            }
        }
        Act::RunDesign(id) => app.database.run_design(id),
        Act::Diagram(id, schema) => {
            let db = &mut app.database;
            if !db.connect(ctx, &id, Some(Act::Diagram(id.clone(), schema.clone()))) {
                return;
            }
            let Some(schema) = schema.or_else(|| db.first_schema(&id)) else {
                db.after_schema = Some((id, true));
                return;
            };
            let (on, read_only) = (db.title(&id), db.read_only(&id));
            if let Some(o) = db.open.get(&id) {
                o.conn.load_designs(&schema, None);
                match &mut db.diagram {
                    // read again: the tables stay where they are
                    Some(d) if d.conn == id && d.schema == schema => {
                        d.busy = true;
                        d.read_only = read_only;
                    }
                    d => *d = Some(Diagram::new(id, on, schema, read_only)),
                }
            }
        }
        Act::Export(tab, format, to) => export(app, ctx, tab, format, to),
        Act::Rows(n) => app.database.update(|s| s.rows = n),
    }
}

/// The names that can come at the caret of the active SQL document, from
/// the database it runs on. Nothing connects for it.
pub fn suggest(app: &mut App) -> Option<Names> {
    // the text around the caret that is read of a long document
    const AROUND: usize = 1 << 16;
    if app.database.open.is_empty() || !is_sql(app) {
        return None;
    }
    let tab = app.tabs[document(app)?].id;
    let id = app.database.target(Some(tab))?;
    let doc = &app.tabs[app.active.min(app.tabs.len() - 1)].doc;
    let o = app.database.open.get_mut(&id)?;
    let schemas = o.schema.as_deref()?;
    let caret = doc.sel.caret;
    let mut from = 0;
    let text = if doc.len_bytes() < 4 * AROUND {
        doc.text()
    } else {
        from = caret.saturating_sub(AROUND);
        let mut part = doc.slice(from, (caret + AROUND).min(doc.len_chars()));
        // it starts in the middle of something: from the next statement on
        if let Some(i) = part.find(";\n").filter(|_| from > 0) {
            let skipped = part[..i + 2].chars().count();
            if from + skipped <= caret {
                from += skipped;
                part.drain(..i + 2);
            }
        }
        part
    };
    let at = text
        .char_indices()
        .nth(caret - from)
        .map_or(text.len(), |(i, _)| i);
    let missing = std::cell::RefCell::new(Vec::new());
    let columns = |schema: &str, table: &str| -> Option<&[ColumnInfo]> {
        let key = (schema.to_string(), table.to_string());
        let all = o.columns.as_ref()?;
        if let Some(c) = all.get(&key) {
            return Some(c);
        }
        if let Some(d) = o.details.get(&key) {
            return d.as_ref().ok().map(|d| d.columns.as_slice());
        }
        missing.borrow_mut().push(key);
        None
    };
    let found = nex_db::complete(&text, at, schemas, &columns, o.kind);
    // of another database of the server: there for the next letter
    for (schema, table) in missing.into_inner().into_iter().take(8) {
        o.details(&schema, &table);
    }
    let found = found?;
    Some(Names {
        start: from + text[..found.start].chars().count(),
        only: found.only,
        list: found
            .list
            .into_iter()
            .map(|s| Name {
                text: s.text,
                name: s.name,
                detail: s.detail,
                // field, class, interface, module, variable
                kind: match s.item {
                    Item::Column => 5,
                    Item::Table => 7,
                    Item::View => 8,
                    Item::Schema => 9,
                    Item::Alias => 6,
                },
            })
            .collect(),
    })
}

/// The statements of the document to run, and the connection to run them
/// on; nothing after it said what is missing.
fn document_statements(
    app: &mut App,
    ctx: &Context,
    all: bool,
) -> Option<(String, Vec<Statement>)> {
    let i = document(app)?;
    app.panels.show(Panel::Database);
    let tab = app.tabs[i].id;
    let Some(id) = app.database.target(Some(tab)) else {
        let none = app.database.settings().connections.is_empty();
        app.database.active = None;
        app.database.say(
            Level::Error,
            if none {
                "There is no connection yet: open a SQLite file or make a new connection."
            } else {
                "Choose the connection to run on, at the top of the panel."
            },
            None,
        );
        return None;
    };
    let kind = app
        .database
        .saved(&id)
        .map(|s| s.config.kind)
        .unwrap_or_default();
    // the caret of the view in use, the text of the document
    let view = &app.tabs[app.active.min(app.tabs.len() - 1)].doc;
    let sel = view.sel;
    let range = (sel.anchor.min(sel.caret), sel.anchor.max(sel.caret));
    let text = app.tabs[i].doc.text();
    let list: Vec<Statement> = statements(&text, Some(range), sel.caret, all, kind)
        .into_iter()
        .map(|(text, start)| Statement {
            text,
            at: Some((tab, start)),
        })
        .collect();
    if list.is_empty() {
        app.notify(ctx, "There is no SQL statement to run");
        return None;
    }
    // from now on this is the document's connection
    app.database.picked.insert(tab, id.clone());
    app.database.current = Some(id.clone());
    Some((id, list))
}

fn export(app: &mut App, ctx: &Context, tab: u64, format: Format, to: Target) {
    let db = &mut app.database;
    let Some(t) = db.tabs.iter_mut().find(|t| t.id == tab) else {
        return;
    };
    let name = t.browse.as_ref().map_or("result", |b| b.table.as_str());
    let ask = |name: &str| {
        rfd::FileDialog::new()
            .set_title("Export")
            .set_file_name(format!("{name}.{}", format.extension()))
            .add_filter(format.label(), &[format.extension()])
            .save_file()
    };
    if matches!(to, Target::WholeTable) {
        let (Some(b), Some(table)) = (&t.browse, t.table_name()) else {
            return;
        };
        let query = match b.query(t.kind, true) {
            Ok(q) => q,
            Err(e) => {
                t.error = Some(e);
                return;
            }
        };
        let id = t.conn.clone();
        if let Some(path) = ask(name) {
            if !db.connect(ctx, &id, None) {
                return;
            }
            if let Some(o) = db.open.get_mut(&id) {
                let limit = Limit {
                    rows: usize::MAX,
                    bytes: EXPORT_BYTES,
                };
                let run = o.conn.run(vec![query], limit);
                o.jobs.insert(
                    run,
                    Job::Export {
                        path,
                        format,
                        table,
                    },
                );
            }
        }
        return;
    }
    let path = match to {
        Target::File => match ask(name) {
            Some(p) => Some(p),
            None => return,
        },
        _ => None,
    };
    let table = t.table_name();
    let order = t.order().to_vec();
    let text = nex_db::export(&t.set, &order, format, t.kind, table.as_deref());
    match (to, path) {
        (_, Some(path)) => match nex_core::safe_write::write(&path, text) {
            Ok(()) => app.notify(
                ctx,
                format!("{} rows written to {}", order.len(), path.display()),
            ),
            Err(e) => app.dialogs.message(
                "Export",
                crate::said!("Cannot write \"{}\".\n{e}", path.display()),
            ),
        },
        (Target::Clipboard, _) => {
            ctx.copy_text(text);
            app.notify(ctx, crate::said!("{} rows copied", order.len()));
        }
        _ => {
            app.new_document();
            app.tab().doc.insert(&text);
            let id = app.tab().id;
            let lang = match format {
                Format::Json => "json",
                Format::Insert => "sql",
                Format::Markdown => "markdown",
                _ => return,
            };
            if let Some(l) = nex_core::lang::by_name(lang) {
                app.lsp.chosen.insert(id, l);
            }
        }
    }
}

/// Every frame: what the connections did, and the windows.
pub fn frame(app: &mut App, ctx: &Context) {
    if let Some(id) = app.database.opened.take() {
        app.database.connect(ctx, &id, None);
    }
    if app.database.ask.is_none() {
        if let Some(a) = app.database.after_ask.take() {
            act(app, ctx, *a);
        }
    }
    let ids: Vec<String> = app.database.open.keys().cloned().collect();
    for id in ids {
        while let Some(e) = app.database.open.get_mut(&id).and_then(|o| o.conn.poll()) {
            app.database.event(&id, e);
        }
    }
    if let Some((id, diagram)) = app.database.after_schema.take() {
        let known = app.database.first_schema(&id).is_some();
        if known && diagram {
            act(app, ctx, Act::Diagram(id, None));
        } else if known {
            act(app, ctx, Act::NewTable(id, None));
        } else if app
            .database
            .open
            .get(&id)
            .is_some_and(|o| o.schema.is_none() && o.schema_error.is_none())
        {
            app.database.after_schema = Some((id, diagram));
        }
    }
    windows(app, ctx);
    change_windows(app, ctx);
    design_windows(app, ctx);
}

/// The diagram, and the windows that make and change tables.
fn design_windows(app: &mut App, ctx: &Context) {
    let theme = app.theme;
    let mut acts = Vec::new();
    if let Some(mut d) = app.database.diagram.take() {
        let (conn, schema) = (d.conn.clone(), d.schema.clone());
        let mut open = true;
        for a in diagram::show(ctx, &mut d, &theme) {
            let design =
                |table, task, link| Act::Design(conn.clone(), schema.clone(), table, task, link);
            match a {
                diagram::Act::Close => open = false,
                diagram::Act::Refresh => {
                    acts.push(Act::Diagram(conn.clone(), Some(schema.clone())))
                }
                diagram::Act::New => acts.push(Act::NewTable(conn.clone(), Some(schema.clone()))),
                diagram::Act::Design(t) => acts.push(design(t, Task::Change, None)),
                diagram::Act::Drop(t) => acts.push(design(t, Task::Drop, None)),
                diagram::Act::Link(t, l) => acts.push(design(t, Task::Change, Some(l))),
                diagram::Act::Rows(t) => {
                    app.panels.show(Panel::Database);
                    acts.push(Act::Browse(conn.clone(), schema.clone(), t));
                }
                diagram::Act::Export(svg) => {
                    let path = rfd::FileDialog::new()
                        .set_title("Export")
                        .set_file_name(format!("{schema}.svg"))
                        .add_filter("SVG", &["svg"])
                        .save_file();
                    if let Some(path) = path {
                        match nex_core::safe_write::write(&path, svg) {
                            Ok(()) => {
                                app.notify(ctx, crate::said!("Written to {}", path.display()))
                            }
                            Err(e) => app.dialogs.message(
                                "Export",
                                crate::said!("Cannot write \"{}\".\n{e}", path.display()),
                            ),
                        }
                    }
                }
            }
        }
        if open {
            app.database.diagram = Some(d);
        }
    }
    let mut designers = std::mem::take(&mut app.database.designers);
    designers.retain_mut(|d| {
        let missing = std::cell::RefCell::new(Vec::new());
        let act = {
            let o = app.database.open.get(&d.conn);
            let mut tables: Vec<(String, String)> = o
                .iter()
                .flat_map(|o| o.schema.iter().flatten())
                // a link cannot leave a SQLite file
                .filter(|n| d.kind != Kind::Sqlite || n.name == d.schema)
                .flat_map(|n| {
                    let real = n.tables.iter().filter(|t| t.kind == TableKind::Table);
                    real.map(|t| (n.name.clone(), t.name.clone()))
                })
                .collect();
            tables.sort_by_key(|(s, _)| *s != d.schema);
            let columns = |schema: &str, table: &str| -> Vec<(String, bool)> {
                let key = (schema.to_string(), table.to_string());
                let list =
                    |c: &[ColumnInfo]| c.iter().map(|c| (c.name.clone(), c.primary)).collect();
                let Some(o) = o else {
                    return Vec::new();
                };
                if let Some(c) = o.columns.as_ref().and_then(|c| c.get(&key)) {
                    return list(c);
                }
                if let Some(Ok(d)) = o.details.get(&key) {
                    return list(&d.columns);
                }
                missing.borrow_mut().push(key);
                Vec::new()
            };
            let known = designer::Known {
                tables,
                columns: &columns,
            };
            designer::show(ctx, d, &known, &theme)
        };
        // there in the next frame
        if let Some(o) = app.database.open.get_mut(&d.conn) {
            for (s, t) in missing.into_inner() {
                o.details(&s, &t);
            }
        }
        match act {
            None => {}
            Some(designer::Act::Close) => return false,
            Some(designer::Act::Run) => acts.push(Act::RunDesign(d.id)),
            Some(designer::Act::Document) => {
                acts.push(Act::NewDocument(d.conn.clone(), d.text()));
            }
        }
        true
    });
    // (none is added meanwhile)
    app.database.designers = designers;
    for a in acts {
        act(app, ctx, a);
    }
}

/// The windows of a table's changes.
fn change_windows(app: &mut App, ctx: &Context) {
    let db = &mut app.database;
    let edited = db.tabs.iter_mut().find_map(|t| {
        let e = t.editing.as_mut().filter(|e| e.window)?;
        let name = &t.set.columns[e.column].name;
        let done = windows::edit_value(ctx, name, e, t.note.as_deref());
        Some((done?, t))
    });
    match edited {
        Some((true, t)) => {
            t.finish(None);
        }
        Some((false, t)) => {
            t.editing = None;
            t.note = None;
        }
        None => {}
    }
    if let Some((id, close)) = db.discarding {
        let t = db.tabs.iter_mut().find(|t| t.id == id);
        match t.map(|t| (windows::discard(ctx, &t.title, t.changes.len()), t)) {
            Some((None, _)) => {}
            Some((Some(true), t)) => {
                t.discard();
                db.review.take_if(|r| r.tab == id);
                if close {
                    db.close_tab(id);
                }
                db.discarding = None;
            }
            _ => db.discarding = None,
        }
    }
    match db.review.as_ref().and_then(|r| windows::review(ctx, r)) {
        Some(ReviewAct::Commit) => act(app, ctx, Act::Apply),
        Some(ReviewAct::Close) => db.review = None,
        Some(ReviewAct::Document) => {
            let text = db.review.as_ref().map(Review::text).unwrap_or_default();
            let id = db.review.as_ref().map(|r| r.tab);
            let conn = db.tabs.iter().find(|t| Some(t.id) == id);
            if let Some(conn) = conn.map(|t| t.conn.clone()) {
                act(app, ctx, Act::NewDocument(conn, text));
            }
        }
        None => {}
    }
}

fn windows(app: &mut App, ctx: &Context) {
    let db = &mut app.database;
    if let Some(mut e) = db.edit.take() {
        match windows::edit(ctx, &mut e, !secrets::file_only_soon(ctx)) {
            None => db.edit = Some(e),
            Some(EditAct::Close) => {}
            Some(what) => {
                let connect = matches!(what, EditAct::Connect);
                match to_keep(db, &e) {
                    Err(m) => saved(db, ctx, e, connect, Err(m)),
                    Ok(None) => saved(db, ctx, e, connect, Ok(())),
                    Ok(Some((account, label))) => {
                        let (tx, done) = std::sync::mpsc::channel();
                        let (password, wake) = (e.password.clone(), ctx.clone());
                        secrets::apart(move || {
                            let _ = tx.send(secrets::store_password(&account, &password, &label));
                            wake.request_repaint();
                        });
                        db.keeping = Some(Keeping {
                            edit: e,
                            connect,
                            done,
                        });
                    }
                }
            }
        }
    }
    if let Some(k) = db.keeping.take() {
        match k.done.try_recv() {
            Ok(r) => saved(db, ctx, k.edit, k.connect, r),
            Err(_) => db.keeping = Some(k),
        }
    }
    if let Some(mut a) = db.ask.take() {
        match windows::ask(ctx, &mut a) {
            None => db.ask = Some(a),
            Some(false) => db.after_ask = None,
            Some(true) => {
                match &a.ssh {
                    Some((server, _)) => nex_core::ssh::set_password(server, &a.password),
                    None => {
                        db.passwords.insert(a.conn.clone(), a.password);
                    }
                }
                if db.after_ask.is_none() {
                    db.after_ask = Some(Box::new(Act::Connect(a.conn)));
                }
                ctx.request_repaint();
            }
        }
    }
    if let Some((r, id, _)) = &db.risk {
        let in_transaction = db.open.get(id).is_some_and(|o| o.in_transaction);
        if let Some(yes) = windows::risk(ctx, r, in_transaction) {
            let asked = db.risk.take().filter(|_| yes);
            if let Some((_, id, list)) = asked {
                act(app, ctx, Act::ExecuteAsked(id, list));
            }
        }
    }
    let db = &mut app.database;
    if let Some(id) = db.removing.clone() {
        let title = db.title(&id);
        if let Some(yes) = windows::remove(ctx, &title) {
            db.removing = None;
            if yes {
                db.disconnect(&id);
                db.passwords.remove(&id);
                db.failed.remove(&id);
                db.designers.retain(|d| d.conn != id);
                db.diagram.take_if(|d| d.conn == id);
                diagram::forget(&id);
                if db.saved(&id).is_some_and(|s| s.password_saved) {
                    let account = saved::account(&id);
                    secrets::apart(move || secrets::delete_password(&account));
                }
                db.update(|s| s.connections.retain(|c| c.config.id != id));
            }
        }
    }
    if let Some((name, text)) = &db.value {
        if !windows::value(ctx, name, text) {
            db.value = None;
        }
    }
}

impl Database {
    /// A statement runs on one of the connections.
    pub fn is_running(&self) -> bool {
        self.open.values().any(|o| o.conn.is_running())
    }
}

/// Saves the connection once its password is kept; the window comes back
/// when something is wrong.
fn saved(db: &mut Database, ctx: &Context, mut e: Edit, connect: bool, kept: Result<(), String>) {
    match kept.and_then(|()| save(db, &e)) {
        Err(m) => {
            e.error = Some(m);
            db.edit = Some(e);
        }
        Ok(id) => {
            db.current = Some(id.clone());
            if connect {
                db.connect(ctx, &id, None);
            }
        }
    }
}

/// The server, address or tunnel is another than before.
fn moved(db: &mut Database, config: &Config) -> bool {
    let at = |c: &Config| (c.kind, c.host.clone(), c.port(), c.ssh.clone());
    let before = db.saved(&config.id).map(|s| s.config);
    before.is_some_and(|b| at(&b) != at(config))
}

/// The account and the label of the password that goes into the credential
/// store, when one does.
fn to_keep(db: &mut Database, e: &Edit) -> Result<Option<(String, String)>, String> {
    let config = e.checked()?;
    let keep = config.kind != Kind::Sqlite && e.save_password;
    // a password saved for one server is not sent to another
    if e.had_password && keep && e.password.is_empty() && moved(db, &config) {
        return Err("The server changed: type its password again.".into());
    }
    let label = format!("NotepadEX database {}", config.title());
    Ok((keep && !e.password.is_empty()).then(|| (saved::account(&config.id), label)))
}

/// Saves what the connection window has; returns the connection's id.
fn save(db: &mut Database, e: &Edit) -> Result<String, String> {
    let config = e.checked()?;
    let id = config.id.clone();
    let account = saved::account(&id);
    let server = config.kind != Kind::Sqlite;
    let keep = server && e.save_password;
    let moved = moved(db, &config);
    if e.had_password && !keep {
        secrets::apart(move || secrets::delete_password(&account));
    }
    db.disconnect(&id);
    db.failed.remove(&id);
    if moved || !server {
        db.passwords.remove(&id);
    }
    if server && !e.password.is_empty() {
        db.passwords.insert(id.clone(), e.password.clone());
    }
    let new = Saved {
        config,
        password_saved: keep && (e.had_password || !e.password.is_empty()),
    };
    db.update(|s| {
        match s
            .connections
            .iter_mut()
            .find(|c| c.config.id == new.config.id)
        {
            Some(c) => *c = new,
            None => s.connections.push(new),
        }
    });
    Ok(id)
}

// ----- the panel ---------------------------------------------------------------

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let t = app.theme;
    let doc = document(app).map(|i| app.tabs[i].id);
    let mut acts = Vec::new();
    let db = &mut app.database;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| bar(db, ui, doc, &mut acts));
    let body = ui.available_rect_before_wrap();
    ui.painter()
        .hline(body.x_range(), body.top(), egui::Stroke::new(1.0, t.line));
    let body = Rect::from_min_max(body.min + vec2(0.0, 2.0), body.max);
    // the tree beside the results, or above them in a narrow dock
    let wide = body.width() > 520.0;
    let size = if wide { body.width() } else { body.height() };
    let first = db.split.unwrap_or(if wide { 240.0 / size } else { 0.4 });
    let first = (first * size).clamp(60.0, (size - 80.0).max(60.0));
    let (a, line, b) = if wide {
        let x = body.left() + first;
        (
            Rect::from_min_max(body.min, pos2(x, body.bottom())),
            Rect::from_min_max(pos2(x, body.top()), pos2(x + 1.0, body.bottom())),
            Rect::from_min_max(pos2(x + 5.0, body.top()), body.max),
        )
    } else {
        let y = body.top() + first;
        (
            Rect::from_min_max(body.min, pos2(body.right(), y)),
            Rect::from_min_max(pos2(body.left(), y), pos2(body.right(), y + 1.0)),
            Rect::from_min_max(pos2(body.left(), y + 5.0), body.max),
        )
    };
    ui.scope_builder(egui::UiBuilder::new().max_rect(a), |ui| {
        ui.set_clip_rect(a.intersect(ui.clip_rect()));
        tree(db, ui, &t, &mut acts);
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(b), |ui| {
        ui.set_clip_rect(b.intersect(ui.clip_rect()));
        results_ui(db, ui, &t, &mut acts);
    });
    let id = ui.scope_id().with("db_split");
    let resp = ui.interact(line.expand(3.0), id, Sense::DRAG);
    let hot = resp.hovered() || resp.dragged();
    if hot {
        ctx.set_cursor_icon(if wide {
            egui::CursorIcon::ResizeHorizontal
        } else {
            egui::CursorIcon::ResizeVertical
        });
    }
    ui.painter()
        .rect_filled(line, 0.0, if hot { t.accent } else { t.line });
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
        let at = if wide {
            p.x - body.left()
        } else {
            p.y - body.top()
        };
        db.split = Some((at / size.max(1.0)).clamp(0.1, 0.9));
    }
    for a in acts {
        act(app, &ctx, a);
    }
}

fn rows_label(n: usize) -> String {
    if n >= usize::MAX / 2 {
        crate::native_lang::ui("All rows").into_owned()
    } else {
        crate::said!("{n} rows")
    }
}

/// The bar at the top: the connection, Run and Stop.
fn bar(db: &mut Database, ui: &mut Ui, doc: Option<u64>, acts: &mut Vec<Act>) {
    let target = db.target(doc);
    let list: Vec<(String, String)> = db
        .settings()
        .connections
        .iter()
        .map(|c| (c.config.id.clone(), c.config.title()))
        .collect();
    let title = |id: &str| {
        let found = list.iter().find(|(i, _)| i == id);
        found.map_or("", |(_, t)| t.as_str())
    };
    let running = db.is_running();
    ui.horizontal_wrapped(|ui| {
        ui.scroll_menu_button("New ⏷", |ui| {
            for (label, a) in [
                ("New Connection...", Act::New),
                ("Open SQLite File...", Act::OpenFile),
                ("New SQLite File...", Act::CreateFile),
            ] {
                if ui.button(label).clicked() {
                    acts.push(a);
                }
            }
        });
        let shown = target.as_deref().map_or("Choose a connection", title);
        egui::ComboBox::from_id_salt("db_target")
            .width(180.0)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (id, name) in &list {
                    let on = target.as_deref() == Some(id);
                    if ui.selectable_label(on, name).clicked() {
                        acts.push(Act::Pick(id.clone()));
                    }
                }
            })
            .response
            .on_hover_text("The connection this document's SQL runs on");
        let ready = target.is_some() && doc.is_some();
        if ui
            .add_enabled(ready, egui::Button::new("Run"))
            .on_hover_text(crate::shortcuts::shown("Run the selection, or the statement at the caret (Ctrl+Shift+Enter in a SQL document)"))
            .clicked()
        {
            acts.push(Act::Run(false));
        }
        if ui
            .add_enabled(ready, egui::Button::new("Run All"))
            .on_hover_text("Run every statement of the document")
            .clicked()
        {
            acts.push(Act::Run(true));
        }
        let config = target.as_deref().and_then(|id| db.saved(id)).map(|s| s.config);
        if config.as_ref().is_some_and(|c| c.production) {
            let colour = ui.visuals().error_fg_color;
            ui.label(RichText::new("Production").strong().color(colour))
                .on_hover_text("NotepadEX asks before each statement that changes something");
        }
        let kind = config.map(|c| c.kind);
        ui.add_enabled_ui(ready, |ui| {
            ui.scroll_menu_button("Explain ⏷", |ui| {
                if ui
                    .button("Show Plan")
                    .on_hover_text("How the database runs the statement at the caret, without running it")
                    .clicked()
                {
                    acts.push(Act::ExplainCaret(false));
                }
                if ui
                    .add_enabled(
                        kind.is_some_and(nex_db::can_measure),
                        egui::Button::new("Run and Measure"),
                    )
                    .on_hover_text("Runs the query, and shows how long each step took")
                    .on_disabled_hover_text("SQLite does not measure the steps of a plan.")
                    .clicked()
                {
                    acts.push(Act::ExplainCaret(true));
                }
            });
        });
        let used = target.clone().filter(|_| kind.is_some());
        ui.add_enabled_ui(used.is_some(), |ui| {
            ui.scroll_menu_button("Design ⏷", |ui| {
                let Some(id) = used else { return };
                let writable = !db.read_only(&id);
                if ui
                    .add_enabled(writable, egui::Button::new("New Table..."))
                    .on_disabled_hover_text("The connection is read-only.")
                    .clicked()
                {
                    acts.push(Act::NewTable(id.clone(), None));
                }
                if ui
                    .button("Show Diagram")
                    .on_hover_text("The tables, and how they are linked")
                    .clicked()
                {
                    acts.push(Act::Diagram(id, None));
                }
            });
        });
        if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
            acts.push(Act::Stop);
        }
        let rows = db.settings().rows;
        egui::ComboBox::from_id_salt("db_rows")
            .width(90.0)
            .selected_text(rows_label(rows))
            .show_ui(ui, |ui| {
                for n in ROW_CHOICES {
                    if ui.selectable_label(rows == n, rows_label(n)).clicked() {
                        acts.push(Act::Rows(n));
                    }
                }
            })
            .response
            .on_hover_text("The most rows shown of a statement");
        if running {
            ui.busy();
        }
        if let Some(id) = target.filter(|id| db.open.get(id).is_some_and(|o| o.in_transaction)) {
            ui.label(RichText::new("Transaction open").strong());
            for word in ["Commit", "Rollback"] {
                if ui.add_enabled(!running, egui::Button::new(word)).clicked() {
                    acts.push(Act::Execute(
                        id.clone(),
                        vec![Statement {
                            text: word.to_uppercase(),
                            at: None,
                        }],
                    ));
                }
            }
        }
    });
}

/// A row of the tree.
struct Row {
    depth: usize,
    /// `None`: nothing to open.
    expanded: Option<bool>,
    text: String,
    /// Shown after it, weaker.
    note: String,
    key: Vec<String>,
    what: What,
}

#[derive(Clone, Copy, PartialEq)]
enum What {
    Connection,
    Schema,
    Table,
    View,
    Column {
        primary: bool,
    },
    /// An index or a foreign key.
    Extra,
    Note,
    Error,
    /// Reads the file without the locked-down process.
    Unprotected,
}

/// What that does.
const UNPROTECTED: &str = "Reads database files inside NotepadEX itself until you close it. Do \
                           this only for files you trust.";

/// The rows of the tree; tables that are open have their columns asked for.
fn tree_rows(db: &mut Database) -> Vec<Row> {
    let mut out = Vec::new();
    let needle = db.tree_filter.trim().to_lowercase();
    let list: Vec<Saved> = db.settings().connections.clone();
    for s in list {
        let id = s.config.id.clone();
        let key = vec![id.clone()];
        let on = db.expanded.contains(&key);
        let failed = db.failed.get(&id).cloned();
        let note = match db.open.get(&id) {
            Some(Open {
                server: Some(v), ..
            }) => v.clone(),
            Some(_) => "connecting…".into(),
            None if failed.is_some() => "not connected".into(),
            None => String::new(),
        };
        let marks = [
            (s.config.read_only, " read-only"),
            (s.config.production, " production"),
        ];
        let marks: String = marks.iter().filter(|m| m.0).map(|m| m.1).collect();
        let note = format!("{note}{marks}").trim().to_string();
        out.push(Row {
            depth: 0,
            expanded: Some(on),
            text: s.config.title(),
            note,
            key: key.clone(),
            what: What::Connection,
        });
        if !on {
            continue;
        }
        let line = |depth, text: String, what| Row {
            depth,
            expanded: None,
            text,
            note: String::new(),
            key: Vec::new(),
            what,
        };
        let Some(o) = db.open.get_mut(&id) else {
            if let Some(e) = failed {
                out.push(line(1, one_line(&e, 200), What::Error));
                if s.config.kind == Kind::Sqlite && nex_db::refused() {
                    let mut row = line(1, "Open Without Protection".into(), What::Unprotected);
                    row.key = vec![id.clone(), String::new()];
                    out.push(row);
                }
            }
            continue;
        };
        if let Some(e) = &o.schema_error {
            out.push(line(1, one_line(e, 200), What::Error));
        }
        let schemas = o.schema.clone().unwrap_or_default();
        // a file with only its own schema needs no level for it
        let flat = schemas.len() == 1;
        for n in &schemas {
            let key = vec![id.clone(), n.name.clone()];
            let open = flat || db.expanded.contains(&key);
            if !flat {
                out.push(Row {
                    depth: 1,
                    expanded: Some(open),
                    text: n.name.clone(),
                    note: n.tables.len().to_string(),
                    key: key.clone(),
                    what: What::Schema,
                });
            }
            if !open {
                continue;
            }
            let depth = if flat { 1 } else { 2 };
            if n.tables.is_empty() {
                out.push(line(
                    depth,
                    crate::native_lang::ui("No tables").into_owned(),
                    What::Note,
                ));
            }
            for t in &n.tables {
                if !needle.is_empty() && !t.name.to_lowercase().contains(&needle) {
                    continue;
                }
                let mut key = key.clone();
                key.push(t.name.clone());
                let open = db.expanded.contains(&key);
                out.push(Row {
                    depth,
                    expanded: Some(open),
                    text: t.name.clone(),
                    note: String::new(),
                    key: key.clone(),
                    what: match t.kind {
                        TableKind::Table => What::Table,
                        TableKind::View => What::View,
                    },
                });
                if !open {
                    continue;
                }
                o.details(&n.name, &t.name);
                match o.details.get(&(n.name.clone(), t.name.clone())) {
                    None => out.push(line(
                        depth + 1,
                        crate::native_lang::ui("Loading…").into_owned(),
                        What::Note,
                    )),
                    Some(Err(e)) => out.push(line(depth + 1, one_line(e, 200), What::Error)),
                    Some(Ok(d)) => {
                        for c in &d.columns {
                            let mut key = key.clone();
                            key.push(c.name.clone());
                            let null = if c.not_null || c.primary { "" } else { " null" };
                            out.push(Row {
                                depth: depth + 1,
                                expanded: None,
                                text: c.name.clone(),
                                note: format!("{}{null}", c.ty),
                                key,
                                what: What::Column { primary: c.primary },
                            });
                        }
                        for (label, list) in
                            [("index", &d.indexes), ("foreign key", &d.foreign_keys)]
                        {
                            for i in list {
                                let mut r = line(depth + 1, i.clone(), What::Extra);
                                r.note = label.into();
                                out.push(r);
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

const ROW_H: f32 = 21.0;

fn tree(db: &mut Database, ui: &mut Ui, t: &crate::theme::Theme, acts: &mut Vec<Act>) {
    if db.settings().connections.is_empty() {
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.label("No connections yet.");
            if ui.button("Open SQLite File...").clicked() {
                acts.push(Act::OpenFile);
            }
            if ui.button("New Connection...").clicked() {
                acts.push(Act::New);
            }
        });
        return;
    }
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut db.tree_filter)
                    .hint_text("Filter tables")
                    .desired_width(f32::INFINITY),
            );
        });
    let rows = tree_rows(db);
    egui::ScrollArea::vertical()
        .id_salt("db_tree")
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for r in &rows[range] {
                tree_row(db, ui, t, r, acts);
            }
        });
}

fn tree_row(
    db: &mut Database,
    ui: &mut Ui,
    t: &crate::theme::Theme,
    row: &Row,
    acts: &mut Vec<Act>,
) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let selected = !row.key.is_empty() && db.selected.as_ref() == Some(&row.key);
    crate::a11y::item(&resp, &format!("{} {}", row.text, row.note), selected);
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    if selected {
        p.rect_filled(r, 0.0, t.selection);
    } else if resp.hovered() {
        p.rect_filled(r, 0.0, t.hot_bg);
    }
    let x = r.left() + 6.0 + row.depth as f32 * 12.0;
    let y = r.center().y;
    if let Some(open) = row.expanded {
        crate::explorer::chevron(&p, pos2(x + 5.0, y), open, t.text);
    }
    icon(&p, pos2(x + 20.0, y), row.what, db, &row.key, t);
    let colour = match row.what {
        What::Error => t.error,
        What::Note | What::Extra => t.dim_text,
        _ => t.text,
    };
    let font = FontId::proportional(13.0);
    let end = p.text(
        pos2(x + 32.0, y),
        Align2::LEFT_CENTER,
        &row.text,
        font,
        colour,
    );
    p.text(
        pos2(end.right() + 8.0, y),
        Align2::LEFT_CENTER,
        &row.note,
        FontId::proportional(11.5),
        t.dim_text,
    );
    let resp = match row.what {
        What::Error | What::Extra | What::Column { .. } => {
            resp.on_hover_text(format!("{} {}", row.text, row.note))
        }
        What::Unprotected => resp.on_hover_text(UNPROTECTED),
        _ => resp,
    };
    if row.key.is_empty() {
        return;
    }
    let id = &row.key[0];
    let is_table = matches!(row.what, What::Table | What::View);
    let on_chevron = resp
        .interact_pointer_pos()
        .is_some_and(|p| p.x < x + 13.0 && row.expanded.is_some());
    if resp.clicked() || resp.secondary_clicked() {
        db.selected = Some(row.key.clone());
    }
    if row.what == What::Unprotected {
        if resp.clicked() {
            nex_db::without_protection();
            acts.push(Act::Connect(id.clone()));
        }
        return;
    }
    // a click opens a connection or schema, a double click a table
    if resp.clicked() && (on_chevron || matches!(row.what, What::Connection | What::Schema)) {
        if row.what == What::Connection && !db.open.contains_key(id) {
            acts.push(Act::Connect(id.clone()));
            db.expanded.insert(row.key.clone());
        } else if !db.expanded.remove(&row.key) {
            db.expanded.insert(row.key.clone());
        }
    }
    if resp.double_clicked() && is_table && !on_chevron {
        acts.push(Act::Browse(
            id.clone(),
            row.key[1].clone(),
            row.key[2].clone(),
        ));
    }
    let kind = db.open.get(id).map(|o| o.kind);
    if is_table {
        // for "Show Definition"
        if let Some(o) = db.open.get_mut(id).filter(|_| resp.secondary_clicked()) {
            o.details(&row.key[1], &row.key[2]);
        }
    }
    let connected = db.open.contains_key(id);
    let writable = resp.context_menu_opened() && !db.read_only(id);
    let known = is_table
        && db
            .open
            .get(id)
            .and_then(|o| o.details.get(&(row.key[1].clone(), row.key[2].clone())))
            .is_some_and(Result::is_ok);
    resp.scroll_context_menu(|ui| {
        let mut item = |ui: &mut Ui, on: bool, label: &str, a: Act| {
            if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                acts.push(a);
            }
        };
        match row.what {
            What::Connection => {
                if connected {
                    item(ui, true, "Disconnect", Act::Disconnect(id.clone()));
                } else {
                    item(ui, true, "Connect", Act::Connect(id.clone()));
                }
                item(ui, connected, "Refresh", Act::Refresh(id.clone()));
                item(
                    ui,
                    true,
                    "New SQL Document",
                    Act::NewDocument(id.clone(), String::new()),
                );
                ui.separator();
                item(
                    ui,
                    writable,
                    "New Table...",
                    Act::NewTable(id.clone(), None),
                );
                item(ui, true, "Show Diagram", Act::Diagram(id.clone(), None));
                ui.separator();
                item(ui, true, "Edit Connection...", Act::Edit(id.clone()));
                item(ui, true, "Remove Connection...", Act::Remove(id.clone()));
            }
            What::Schema => {
                let schema = Some(row.key[1].clone());
                item(
                    ui,
                    writable,
                    "New Table...",
                    Act::NewTable(id.clone(), schema.clone()),
                );
                item(ui, true, "Show Diagram", Act::Diagram(id.clone(), schema));
                if ui.button("Copy Name").clicked() {
                    ui.ctx().copy_text(row.text.clone());
                }
            }
            What::Table | What::View => {
                let (schema, table) = (row.key[1].clone(), row.key[2].clone());
                let kind = kind.unwrap_or_default();
                let design =
                    |task| Act::Design(id.clone(), schema.clone(), table.clone(), task, None);
                let (change, delete) = (design(Task::Change), design(Task::Drop));
                item(
                    ui,
                    true,
                    "Show Rows",
                    Act::Browse(id.clone(), schema.clone(), table.clone()),
                );
                let select = format!(
                    "SELECT * FROM {};\n",
                    sql::quote_table(&schema, &table, kind)
                );
                item(
                    ui,
                    true,
                    "New SELECT Statement",
                    Act::NewDocument(id.clone(), select),
                );
                item(
                    ui,
                    known,
                    "Show Definition",
                    Act::Definition(id.clone(), schema, table),
                );
                if row.what == What::Table {
                    ui.separator();
                    item(ui, writable, "Design Table...", change);
                    item(ui, writable, "Drop Table...", delete);
                    ui.separator();
                }
                if ui.button("Copy Name").clicked() {
                    ui.ctx().copy_text(row.text.clone());
                }
            }
            _ => {
                if ui.button("Copy Name").clicked() {
                    ui.ctx().copy_text(row.text.clone());
                }
            }
        }
    });
}

/// The small picture of a row: drawn, so that it needs no font.
fn icon(
    p: &egui::Painter,
    c: egui::Pos2,
    what: What,
    db: &Database,
    key: &[String],
    t: &crate::theme::Theme,
) {
    let line = |colour| egui::Stroke::new(1.2, colour);
    match what {
        What::Connection => {
            let on = db.open.get(&key[0]).is_some_and(|o| o.server.is_some());
            let colour = if on { t.accent } else { t.dim_text };
            // a cylinder
            let s = line(colour);
            let top =
                |y: f32| egui::epaint::EllipseShape::stroke(c + vec2(0.0, y), vec2(5.0, 2.0), s);
            p.add(top(-4.5));
            p.vline(c.x - 5.0, c.y - 4.5..=c.y + 4.5, s);
            p.vline(c.x + 5.0, c.y - 4.5..=c.y + 4.5, s);
            for y in [0.0, 4.5] {
                p.add(egui::Shape::line(
                    vec![
                        c + vec2(-5.0, y),
                        c + vec2(-3.0, y + 1.5),
                        c + vec2(3.0, y + 1.5),
                        c + vec2(5.0, y),
                    ],
                    s,
                ));
            }
        }
        What::Table | What::View => {
            let colour = if what == What::Table {
                t.link
            } else {
                t.dim_text
            };
            let r = Rect::from_center_size(c, vec2(11.0, 10.0));
            p.rect_stroke(r, 1.0, line(colour), egui::StrokeKind::Inside);
            p.hline(r.x_range(), r.top() + 3.5, line(colour));
            p.vline(r.left() + 4.0, r.y_range(), line(colour));
        }
        What::Schema => {
            let r = Rect::from_center_size(c, vec2(10.0, 8.0));
            p.rect_stroke(r, 2.0, line(t.dim_text), egui::StrokeKind::Inside);
        }
        // the primary key's columns are filled
        What::Column { primary: true } => {
            p.circle_filled(c, 3.5, t.accent);
        }
        What::Column { primary: false } => {
            p.circle_stroke(c, 3.0, line(t.dim_text));
        }
        _ => {}
    }
}

/// The tabs of results and Messages, and the one shown.
fn results_ui(db: &mut Database, ui: &mut Ui, t: &crate::theme::Theme, acts: &mut Vec<Act>) {
    egui::ScrollArea::horizontal()
        .id_salt("db_tabs")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(db.active.is_none(), "Messages")
                    .clicked()
                {
                    db.active = None;
                }
                for tab in &db.tabs {
                    let on = db.active == Some(tab.id);
                    let resp = ui
                        .selectable_label(on, &tab.title)
                        .on_hover_text(one_line(&tab.sql, 300));
                    if resp.clicked() {
                        db.active = Some(tab.id);
                    }
                    let close = ui.small_button("×");
                    crate::a11y::button(&close, &crate::said!("Close {}", tab.title));
                    if close.clicked() || resp.middle_clicked() {
                        acts.push(Act::CloseTab(tab.id));
                    }
                }
            });
        });
    ui.separator();
    let active = db.active;
    let reviewed = db.review.as_ref().map(|r| r.tab);
    let Some(tab) = db.tabs.iter_mut().find(|x| Some(x.id) == active) else {
        messages(db, ui, t, acts);
        return;
    };
    if let Some(p) = &tab.plan {
        if let Some(text) = super::plan::show(ui, tab.id, p, tab.seconds, t) {
            acts.push(Act::NewDocument(tab.conn.clone(), text));
        }
        return;
    }
    // the SQL in review is of the changes as they are
    let editable = tab.browse.is_some()
        && tab.locked.is_none()
        && !tab.busy
        && reviewed != Some(tab.id)
        && !tab.set.columns.is_empty();
    let changed = tab.changed();
    ui.horizontal_wrapped(|ui| {
        let id = tab.id;
        match &mut tab.browse {
            Some(b) => {
                ui.label("WHERE");
                let field = egui::TextEdit::singleline(&mut b.typed)
                    .hint_text("a condition, then Enter")
                    .desired_width(220.0);
                let r = ui
                    .add_enabled(!changed, field)
                    .on_disabled_hover_text(results::CHANGES_FIRST);
                if r.lost_focus() && b.typed != b.filter {
                    b.filter = b.typed.clone();
                    b.page = 0;
                    acts.push(Act::Reload(id));
                }
                if ui
                    .add_enabled(!changed, egui::Button::new("Refresh"))
                    .on_disabled_hover_text(results::CHANGES_FIRST)
                    .clicked()
                {
                    acts.push(Act::Reload(id));
                }
                let more = tab.set.truncated;
                for (label, on, next) in [("Previous", b.page > 0, false), ("Next", more, true)] {
                    if ui
                        .add_enabled(on && !tab.busy && !changed, egui::Button::new(label))
                        .clicked()
                    {
                        b.page = if next { b.page + 1 } else { b.page - 1 };
                        acts.push(Act::Reload(id));
                    }
                }
            }
            None => {
                ui.label("Filter:");
                ui.add(egui::TextEdit::singleline(&mut tab.filter).desired_width(140.0));
            }
        }
        let table = tab.browse.is_some();
        ui.scroll_menu_button("Export ⏷", |ui| {
            for f in Format::ALL {
                ui.scroll_menu_button(f.label(), |ui| {
                    let mut item = |ui: &mut Ui, label: &str, to: Target| {
                        if ui.button(label).clicked() {
                            acts.push(Act::Export(id, f, to));
                        }
                    };
                    item(ui, "Shown Rows to File...", Target::File);
                    if table {
                        item(ui, "All Rows to File...", Target::WholeTable);
                    }
                    item(ui, "Shown Rows to Clipboard", Target::Clipboard);
                    item(ui, "Shown Rows to New Document", Target::Document);
                });
            }
        });
        if table && !tab.set.columns.is_empty() {
            let add = ui.add_enabled(editable, egui::Button::new("Add Row"));
            let add = match &tab.locked {
                Some(why) => add.on_disabled_hover_text(why),
                None => add,
            };
            if add.clicked() {
                tab.add_row();
            }
        }
        if changed {
            let n = tab.changes.len();
            let label = crate::said!("Commit Changes ({n})...");
            if ui
                .add_enabled(editable, egui::Button::new(label))
                .on_hover_text("Look at the SQL of the changes, then run it")
                .clicked()
            {
                acts.push(Act::Review(id));
            }
            if ui
                .add_enabled(editable, egui::Button::new("Discard..."))
                .clicked()
            {
                acts.push(Act::Discard(id));
            }
        }
        if editable && !tab.keyed() {
            ui.weak("No primary key").on_hover_text(
                "Rows can only be added: without a primary key a row cannot be told from others.",
            );
        }
        if tab.busy {
            ui.busy();
        } else if !tab.set.columns.is_empty() {
            let mut s = tab.summary();
            if !tab.filter.is_empty() {
                s = format!("{s}, {} match", tab.order().len());
            }
            ui.weak(s);
        }
    });
    if let Some(e) = &tab.error {
        ui.colored_label(t.error, e);
    }
    // a window shows it too
    if let Some(m) = &tab.note {
        ui.colored_label(t.error, m);
    }
    match results::grid(ui, tab, t, editable) {
        Some(results::Act::Reload) => acts.push(Act::Reload(tab.id)),
        Some(results::Act::ShowValue(name, text)) => db.value = Some((name, text)),
        None => {}
    }
}

fn messages(db: &Database, ui: &mut Ui, t: &crate::theme::Theme, acts: &mut Vec<Act>) {
    if db.log.is_empty() {
        ui.weak("Double-click a table to see its rows, or run the SQL of a document.");
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("db_log")
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for l in &db.log {
                let colour = match l.level {
                    Level::Info => t.dim_text,
                    Level::Good => t.text,
                    Level::Error => t.error,
                };
                let text = RichText::new(&l.text).monospace().color(colour);
                match l.at {
                    // a click goes to the statement
                    Some((tab, at)) => {
                        let label = egui::Label::new(text).wrap().sense(Sense::click());
                        let r = ui.add(label).on_hover_text("Go to the statement");
                        if r.clicked() {
                            acts.push(Act::Go(tab, at));
                        }
                    }
                    None => {
                        ui.add(egui::Label::new(text).wrap());
                    }
                }
            }
        });
}

/// Has the test below read database files.
#[cfg(test)]
pub fn start_process() {
    let test = "database::desktop::tests::process";
    nex_db::start_with(&[test, "--exact", "--ignored", "--nocapture"]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a test: this program as the process that reads database files.
    #[test]
    #[ignore = "the process that the others start"]
    fn process() {
        std::process::exit(nex_db::serve());
    }

    #[test]
    fn runs_the_selection_or_the_statement_at_the_caret() {
        let text = "select 'é';\nselect 2;\nselect 3;";
        let k = Kind::Sqlite;
        let at = |sel, caret, all| statements(text, sel, caret, all, k);
        assert_eq!(at(None, 13, false), [("select 2".to_string(), 12)]);
        assert_eq!(at(Some((13, 13)), 13, false).len(), 1);
        assert_eq!(at(None, 0, true).len(), 3);
        assert_eq!(at(Some((13, 14)), 13, true).len(), 3);
        // a part of a statement runs as it is selected
        assert_eq!(
            at(Some((19, 28)), 28, false),
            [("2".to_string(), 19), ("select".to_string(), 22)]
        );
        assert!(statements(" -- x", None, 0, false, k).is_empty());
    }

    /// Waits for the connection `id` to have nothing to do.
    fn settle(db: &mut Database, id: &str, done: impl Fn(&Database) -> bool) {
        for _ in 0..500 {
            while let Some(e) = db.open.get_mut(id).and_then(|o| o.conn.poll()) {
                db.event(id, e);
            }
            if done(db) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no answer");
    }

    #[test]
    fn a_file_is_browsed_and_queried() {
        let dir = std::env::temp_dir().join(format!("nex-database-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.db");
        nex_db::create_sqlite(&path).unwrap();
        let mut db = Database {
            settings: Some(Settings {
                connections: vec![Saved {
                    config: Config {
                        id: "x".into(),
                        path: path.display().to_string(),
                        ..Default::default()
                    },
                    password_saved: false,
                }],
                rows: 5,
            }),
            ..Default::default()
        };
        // the only connection is the one to run on
        assert_eq!(db.target(None).as_deref(), Some("x"));
        let ctx = Context::default();
        assert!(db.connect(&ctx, "x", None));
        settle(&mut db, "x", |d| d.open["x"].schema.is_some());
        let script = "create table t(id integer primary key, n); with recursive c(i) as (select 1 union all select i+1 from c where i < 450) insert into t select i, 1000 - i from c; select n from t; select nope";
        let list: Vec<Statement> = statements(script, None, 0, true, Kind::Sqlite)
            .into_iter()
            .map(|(text, at)| Statement {
                text,
                at: Some((7, at)),
            })
            .collect();
        let o = db.open.get_mut("x").unwrap();
        let run = o.conn.run(
            list.iter().map(|s| s.text.clone()).collect(),
            Limit::rows(5),
        );
        o.jobs.insert(run, Job::Script(list));
        // the tree follows the CREATE
        settle(&mut db, "x", |d| {
            let o = &d.open["x"];
            o.jobs.is_empty() && o.schema.as_ref().is_some_and(|s| !s[0].tables.is_empty())
        });
        assert_eq!(db.tabs.len(), 1);
        assert_eq!(db.tabs[0].set.rows.len(), 5);
        let error = db.log.last().unwrap();
        assert!(error.level == Level::Error && error.text.contains("nope"));
        // the word the error is about
        assert_eq!(error.at, Some((7, script.find("nope").unwrap())));
        assert!(db.log.iter().any(|l| l.text.contains("450 rows changed")));

        // the third page of the table, by its key
        let mut t = Tab::new(99, "t".into(), "x".into(), Kind::Sqlite);
        t.browse = Some(Browse {
            schema: "main".into(),
            table: "t".into(),
            page: 2,
            ..Default::default()
        });
        db.tabs.push(t);
        db.load(99);
        let tab = |d: &Database| d.tabs.iter().position(|t| t.id == 99).unwrap();
        settle(&mut db, "x", |d| !d.tabs[tab(d)].busy);
        let t = &db.tabs[tab(&db)];
        assert_eq!(t.browse.as_ref().unwrap().key, ["id"]);
        assert_eq!(t.set.rows.len(), 50);
        assert_eq!(t.set.rows[0][0], nex_db::Value::Int(401));
        assert!(!t.set.truncated && t.error.is_none());

        // its columns in the tree
        db.expanded
            .insert(vec!["x".into(), "main".into(), "t".into()]);
        let rows = tree_rows(&mut db);
        let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["a.db", "t", "id", "n"]);
        assert!(rows[2].what == What::Column { primary: true });
        db.disconnect("x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_server_asks_for_its_password() {
        let mut db = Database {
            settings: Some(Settings {
                connections: vec![Saved {
                    config: Config {
                        id: "s".into(),
                        kind: Kind::Postgres,
                        ..Default::default()
                    },
                    password_saved: false,
                }],
                rows: 5,
            }),
            ..Default::default()
        };
        assert!(!db.connect(&Context::default(), "s", Some(Act::Stop)));
        assert!(db.ask.is_some() && db.after_ask.is_some());
        assert!(db.open.is_empty());
    }
}

//! The language-server features beyond completion and hover, in the
//! editor: find references, rename, code actions, formatting (and format
//! on save), signature help, the document's and the project's symbols
//! (palette `@` and `#`, Function List), inlay hints, code lenses,
//! semantic highlighting, document highlights, folding ranges, expand and
//! shrink selection, call and type hierarchy (crate::hierarchy), document
//! links, linked editing, document colours, imports that follow a renamed
//! file and a project-wide problems list.
//!
//! As in zedex, results with several places (references,
//! problems) open in a list (here the Search results panel), a single
//! place is jumped to, and edits from the server (rename, code actions,
//! formatting) apply to open documents and open the other files they
//! touch, unsaved, so they can be reviewed and undone.

use crate::app::App;
use crate::hits::{FileHits, Hit};
use crate::lsp::{from_lsp, to_lsp, *};
use crate::lsp_ui::SemanticSpan;
use crate::status_popup;
use nex_core::Document;
use nex_lsp::features::{
    CodeAction, CodeLens, ColorInfo, ColorPresentation, FileChange, FormatOptions, LspCommand,
    Symbol, WorkspaceEdit,
};
use nex_lsp::{
    Answer, Command, CompletionItem, Consent, Diagnostic, Location, Query, Range, TextEdit,
    Triggers, Way,
};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Seconds the document must rest before hints, tokens, lenses and
/// folding ranges are asked again.
const SETTLE: f64 = 0.35;
/// Seconds the caret must rest before its symbol is highlighted.
const CARET_SETTLE: f64 = 0.25;
/// Seconds the caret must rest before what is linked with it is asked.
const LINKED_SETTLE: f64 = 0.06;
/// Seconds a save waits for format on save.
const FORMAT_TIMEOUT: f64 = 2.0;

/// Options from `lsp.json` (top level), toggled from the palette.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub format_on_save: bool,
    pub inlay_hints: bool,
    pub semantic_tokens: bool,
    pub code_lens: bool,
    pub document_highlights: bool,
    pub folding: bool,
    pub linked_editing: bool,
    pub document_colors: bool,
    pub update_imports: bool,
}

impl Default for Options {
    fn default() -> Self {
        // zedex's defaults
        Options {
            format_on_save: false,
            inlay_hints: false,
            semantic_tokens: false,
            code_lens: false,
            document_highlights: true,
            folding: true,
            linked_editing: true,
            document_colors: true,
            update_imports: true,
        }
    }
}

impl Options {
    pub fn from_config(c: &nex_lsp::Config) -> Options {
        let d = Options::default();
        let get = |k: &str, default: bool| c.options.get(k).copied().unwrap_or(default);
        Options {
            format_on_save: get("format_on_save", d.format_on_save),
            inlay_hints: get("inlay_hints", d.inlay_hints),
            semantic_tokens: get("semantic_tokens", d.semantic_tokens),
            code_lens: get("code_lens", d.code_lens),
            document_highlights: get("document_highlights", d.document_highlights),
            folding: get("folding_ranges", d.folding),
            linked_editing: get("linked_edits", d.linked_editing),
            document_colors: get("document_colors", d.document_colors),
            update_imports: get("update_imports_on_rename", d.update_imports),
        }
    }
}

pub(crate) enum Pending {
    Goto {
        what: &'static str,
    },
    References {
        name: String,
    },
    PrepareRename {
        tab: u64,
        word: String,
    },
    Rename,
    CodeActions {
        tab: u64,
        lenses: Vec<CodeLens>,
        /// Organize Imports: run the first one.
        run_first: bool,
    },
    Run,
    Format {
        tab: u64,
        revision: u64,
        then_save: bool,
    },
    Signature {
        tab: u64,
        open: usize,
        /// The command asked, not typing.
        command: bool,
    },
    Inlay {
        tab: u64,
        revision: u64,
    },
    Lenses {
        tab: u64,
        revision: u64,
    },
    Semantic {
        tab: u64,
        revision: u64,
    },
    Folding {
        tab: u64,
        revision: u64,
    },
    Highlights {
        tab: u64,
        revision: u64,
    },
    Selection {
        tab: u64,
    },
    /// The Hierarchy panel's root, and the levels below.
    HierarchyRoot {
        asked: u64,
    },
    HierarchyLevel {
        asked: u64,
    },
    /// What a completion item (list and index) left out.
    Resolve {
        item: (u64, usize),
    },
    /// The import of a completion that was accepted already, in this line.
    LateImport {
        tab: u64,
        line: u32,
    },
    Linked {
        tab: u64,
        revision: u64,
        caret: usize,
    },
    Colors {
        tab: u64,
        revision: u64,
    },
    ColorPresentations {
        color: [f32; 4],
    },
    /// What changes with a file renamed.
    FileRename {
        from: PathBuf,
        to: PathBuf,
    },
    Outline {
        tab: u64,
        revision: u64,
    },
    WorkspaceSymbols {
        query: String,
    },
    Links {
        tab: u64,
        caret: usize,
    },
}

impl State {
    /// The document `tab` gets another server, which was asked nothing yet.
    pub fn server_changed(&mut self, tab: u64) {
        self.auto.remove(&tab);
    }
}

impl Pending {
    /// Asked by a command (not automatically while typing or resting).
    fn asked(&self) -> bool {
        matches!(
            self,
            Pending::Goto { .. }
                | Pending::References { .. }
                | Pending::Rename
                | Pending::Run
                | Pending::PrepareRename { .. }
                | Pending::Selection { .. }
                | Pending::Links { .. }
        )
    }
}

/// Per tab: what was last asked automatically.
#[derive(Default)]
struct Auto {
    revision: u64,
    changed_at: f64,
    sent: Option<u64>,
    caret: usize,
    caret_at: f64,
    highlight_sent: Option<(u64, usize)>,
    linked_sent: Option<(u64, usize)>,
    outline_sent: Option<u64>,
}

/// An entry of the code action list.
#[derive(Clone)]
enum Item {
    Action(CodeAction),
    Lens(CodeLens),
}

struct ActionList {
    tab: u64,
    items: Vec<Item>,
    selected: usize,
}

struct RenameBox {
    tab: u64,
    pos: usize,
    name: String,
    focus: bool,
}

/// Edit Color at Caret.
struct ColorBox {
    tab: u64,
    revision: u64,
    range: Range,
    server: u64,
    color: [f32; 4],
    /// The colour the ways to write were asked for last.
    asked: Option<[f32; 4]>,
    ways: Vec<ColorPresentation>,
}

/// What the user is asked to let NotepadEX install.
pub enum Offered {
    Server(String),
    /// Prettier, for a document that waits to be formatted with it.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Prettier(crate::formatters::Waiting),
}

impl Offered {
    fn name(&self) -> &str {
        match self {
            Offered::Server(server) => server,
            Offered::Prettier(_) => "Prettier",
        }
    }
}

/// Something NotepadEX would install, once the user says so.
struct Offer {
    of: Offered,
    text: String,
    /// Its popup opens without a click.
    open: bool,
}

/// A question a server asks, by its number.
struct Question {
    id: u64,
    server: String,
    text: String,
    choices: Vec<String>,
}

/// Expand Selection: tab, ranges innermost first, where the selection is.
type SelectionWalk = (u64, Vec<(usize, usize)>, usize);

/// Where a palette symbol goes.
#[derive(Clone)]
struct Target {
    path: Option<PathBuf>,
    tab: u64,
    range: Range,
}

/// Problems by file, then server.
type Problems = BTreeMap<PathBuf, BTreeMap<String, Vec<Diagnostic>>>;

#[derive(Default)]
pub struct State {
    pub options: Options,
    pending: HashMap<u64, Pending>,
    pub triggers: HashMap<u64, Triggers>,
    /// Problems by file, then server.
    problems: Problems,
    actions: Option<ActionList>,
    rename: Option<RenameBox>,
    color: Option<ColorBox>,
    questions: VecDeque<Question>,
    /// They wait in the status bar, one at a time.
    offers: VecDeque<Offer>,
    /// The status bar has no room for them.
    offers_squeezed: bool,
    /// Where servers that are not installed come from.
    pub zed: crate::zed_servers::State,
    /// The colours last shown, by tab, as the server gave them.
    colors: HashMap<u64, (u64, Vec<ColorInfo>)>,
    auto: HashMap<u64, Auto>,
    /// The symbols the palette lists (`@` / `#`) and where they go.
    palette_targets: Vec<Target>,
    palette_asked: Option<String>,
    /// The labels extensions are making for the palette's symbols, and
    /// the symbols' depths.
    palette_labels: Option<(crate::ext_labels::LabelSlot, Vec<u32>)>,
    /// Tab outlines (Function List), with the revision they are for.
    pub outlines: HashMap<u64, (u64, Vec<Symbol>)>,
    /// Saves waiting for format on save: tab and deadline.
    saving: Vec<(u64, f64)>,
    /// Expand Selection: the ranges around the caret, innermost first, and
    /// how far out the selection is.
    selection: Option<SelectionWalk>,
    /// What other threads make of long answers.
    #[cfg(not(target_arch = "wasm32"))]
    late: Vec<Late>,
    /// The answer of each kind that came last, by tab.
    newest: HashMap<(u64, &'static str), u64>,
    /// How many answers came: the number of the last.
    answers: u64,
}

/// Answers of fewer entries are dealt with at once.
#[cfg(not(target_arch = "wasm32"))]
const FEW: usize = 200;

/// A long answer on its way to the editor's view.
#[cfg(not(target_arch = "wasm32"))]
struct Late {
    of: (u64, &'static str),
    number: u64,
    /// The text of the document it is about.
    revision: u64,
    done: std::sync::mpsc::Receiver<Show>,
}

/// Puts something in the view.
#[cfg(not(target_arch = "wasm32"))]
type Show = Box<dyn FnOnce(&mut crate::lsp_ui::LspView) + Send>;

/// Has `show` put in the view what `make` makes of an answer with `count`
/// entries; of a long one it is made on another thread, so that typing
/// goes on. `of`: the tab, and the kind of answer, of which a newer one
/// takes the place of those still on their way.
pub fn behind<T: Send + 'static>(
    app: &mut App,
    ctx: &egui::Context,
    of: (u64, &'static str),
    count: usize,
    make: impl FnOnce() -> T + Send + 'static,
    show: impl FnOnce(&mut crate::lsp_ui::LspView, T) + Send + 'static,
) {
    let Some(i) = tab_index(app, of.0) else {
        return;
    };
    let st = state(app, ctx);
    st.answers += 1;
    let number = st.answers;
    st.newest.insert(of, number);
    #[cfg(not(target_arch = "wasm32"))]
    if count >= FEW {
        let (send, done) = std::sync::mpsc::channel::<Show>();
        let revision = app.tabs[i].doc.revision();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let made = make();
            let _ = send.send(Box::new(move |view| show(view, made)));
            wake.request_repaint();
        });
        state(app, ctx).late.push(Late {
            of,
            number,
            revision,
            done,
        });
        return;
    }
    let _ = (count, number);
    show(&mut app.tabs[i].view.lsp, make());
}

/// Forgets what is on its way to the view of `tab`: its server stopped.
pub fn drop_late(app: &mut App, ctx: &egui::Context, tab: u64) {
    state(app, ctx).newest.retain(|(id, _), _| *id != tab);
}

/// Shows what the other threads have ready.
pub fn take_late(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::mpsc::TryRecvError;
        let mut waiting = Vec::new();
        for late in std::mem::take(&mut state(app, ctx).late) {
            let show = match late.done.try_recv() {
                Ok(show) => show,
                Err(TryRecvError::Empty) => {
                    waiting.push(late);
                    continue;
                }
                Err(TryRecvError::Disconnected) => continue,
            };
            let newest = state(app, ctx).newest.get(&late.of) == Some(&late.number);
            let tab = tab_index(app, late.of.0).map(|i| &mut app.tabs[i]);
            if let Some(t) = tab.filter(|t| newest && t.doc.revision() == late.revision) {
                show(&mut t.view.lsp);
            }
        }
        state(app, ctx).late = waiting;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

struct Caps {
    inlay_hints: bool,
    code_lens: bool,
    semantic_tokens: bool,
    folding: bool,
    highlights: bool,
    symbols: bool,
    linked: bool,
    colors: bool,
}

fn offers(app: &mut App, ctx: &egui::Context, tab: u64, capability: &str) -> bool {
    state(app, ctx)
        .triggers
        .get(&tab)
        .is_some_and(|t| t.offers(capability))
}

fn now(ctx: &egui::Context) -> f64 {
    ctx.input(|i| i.time)
}

fn tab_index(app: &App, tab: u64) -> Option<usize> {
    app.tabs.iter().position(|t| t.id == tab)
}

fn running_tab(app: &mut App, ctx: &egui::Context) -> Option<(usize, u64)> {
    if app.tabs.is_empty() {
        return None;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let tab = app.tabs[index].id;
    server_running(app, tab).then(|| {
        let _ = ctx;
        (index, tab)
    })
}

/// Sends `query` about `tab` and remembers what to do with the answer.
pub(crate) fn ask(app: &mut App, ctx: &egui::Context, tab: u64, query: Query, then: Pending) {
    let n = native(app, ctx);
    let request = n.manager.request_id();
    n.manager.send(Command::Query {
        doc: tab,
        request,
        query,
    });
    n.features.pending.insert(request, then);
}

fn state<'a>(app: &'a mut App, ctx: &egui::Context) -> &'a mut State {
    &mut native(app, ctx).features
}

fn format_options(app: &App) -> FormatOptions {
    let indent = crate::lang_prefs::active_indent(app);
    FormatOptions {
        tab_size: indent.size as u32,
        insert_spaces: indent.spaces,
    }
}

// ---- commands ----------------------------------------------------------

/// The palette commands of this module; false for any other.
pub fn command(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    if !(CMD_LSP_FIRST..=CMD_LSP_LAST).contains(&id) {
        return false;
    }
    // toggles work without a server
    let toggled = {
        let o = &mut state(app, ctx).options;
        match id {
            CMD_LSP_TOGGLE_INLAY => Some(("Inlay hints", {
                o.inlay_hints = !o.inlay_hints;
                o.inlay_hints
            })),
            CMD_LSP_TOGGLE_SEMANTIC => Some(("Semantic highlighting", {
                o.semantic_tokens = !o.semantic_tokens;
                o.semantic_tokens
            })),
            CMD_LSP_TOGGLE_LENS => Some(("Code lenses", {
                o.code_lens = !o.code_lens;
                o.code_lens
            })),
            CMD_LSP_TOGGLE_LINKED => Some(("Linked editing", {
                o.linked_editing = !o.linked_editing;
                o.linked_editing
            })),
            CMD_LSP_TOGGLE_COLORS => Some(("Document colors", {
                o.document_colors = !o.document_colors;
                o.document_colors
            })),
            _ => None,
        }
    };
    if let Some((what, on)) = toggled {
        // what was drawn goes; what is wanted is asked again
        for t in &mut app.tabs {
            t.view.lsp.virtual_text.clear();
            t.view.lsp.semantic = None;
            t.view.lsp.linked = None;
            t.view.lsp.colors.clear();
        }
        for a in state(app, ctx).auto.values_mut() {
            a.sent = None;
            a.linked_sent = None;
        }
        app.notify(ctx, format!("{what} {}", if on { "on" } else { "off" }));
        return true;
    }
    if id == CMD_LSP_HIERARCHY {
        app.panels.toggle(crate::panels::Panel::Hierarchy);
        return true;
    }
    if id == CMD_LSP_PROBLEMS {
        show_problems(app, ctx);
        return true;
    }
    let Some((index, tab)) = running_tab(app, ctx) else {
        app.notify(ctx, "No language server runs for this document");
        return true;
    };
    let doc = &app.tabs[index].doc;
    let caret = doc.sel.caret;
    let pos = to_lsp(doc, caret);
    let (wa, wb) = doc.word_at(caret);
    let word = doc.slice(wa, wb);
    let selection = Range {
        start: to_lsp(doc, doc.sel.start()),
        end: to_lsp(doc, doc.sel.end()),
    };
    let whole = Range {
        start: to_lsp(doc, 0),
        end: to_lsp(doc, doc.len_chars()),
    };
    let revision = doc.revision();
    match id {
        CMD_LSP_DECLARATION => ask(
            app,
            ctx,
            tab,
            Query::Declaration(pos),
            Pending::Goto {
                what: "declaration",
            },
        ),
        CMD_LSP_TYPE_DEFINITION => ask(
            app,
            ctx,
            tab,
            Query::TypeDefinition(pos),
            Pending::Goto {
                what: "type definition",
            },
        ),
        CMD_LSP_IMPLEMENTATION => ask(
            app,
            ctx,
            tab,
            Query::Implementation(pos),
            Pending::Goto {
                what: "implementation",
            },
        ),
        CMD_LSP_REFERENCES => ask(
            app,
            ctx,
            tab,
            Query::References {
                pos,
                include_declaration: true,
            },
            Pending::References { name: word },
        ),
        CMD_LSP_RENAME => ask(
            app,
            ctx,
            tab,
            Query::PrepareRename(pos),
            Pending::PrepareRename { tab, word },
        ),
        CMD_LSP_CODE_ACTIONS => code_actions_with_lenses(app, ctx),
        CMD_LSP_ORGANIZE_IMPORTS => ask(
            app,
            ctx,
            tab,
            Query::CodeActions {
                range: whole,
                only: vec!["source.organizeImports".into()],
            },
            Pending::CodeActions {
                tab,
                lenses: Vec::new(),
                run_first: true,
            },
        ),
        CMD_LSP_FORMAT => {
            let options = format_options(app);
            ask(
                app,
                ctx,
                tab,
                Query::Format(options),
                Pending::Format {
                    tab,
                    revision,
                    then_save: false,
                },
            );
        }
        CMD_LSP_FORMAT_SELECTION => {
            let options = format_options(app);
            ask(
                app,
                ctx,
                tab,
                Query::FormatRange {
                    range: selection,
                    options,
                },
                Pending::Format {
                    tab,
                    revision,
                    then_save: false,
                },
            );
        }
        CMD_LSP_SIGNATURE => ask(
            app,
            ctx,
            tab,
            Query::SignatureHelp(pos),
            Pending::Signature {
                tab,
                open: caret,
                command: true,
            },
        ),
        CMD_LSP_EXPAND_SELECTION | CMD_LSP_SHRINK_SELECTION => {
            let expand = id == CMD_LSP_EXPAND_SELECTION;
            let sel = {
                let d = &app.tabs[index].doc;
                (d.sel.start(), d.sel.end())
            };
            let st = state(app, ctx);
            // walking a list asked before, while the selection is one of it
            if let Some((t, ranges, at)) = st.selection.as_mut() {
                if *t == tab && ranges.get(*at) == Some(&sel) {
                    let next = if expand {
                        (*at + 1).min(ranges.len() - 1)
                    } else {
                        at.saturating_sub(1)
                    };
                    *at = next;
                    let (a, b) = ranges[next];
                    let t = &mut app.tabs[index];
                    t.doc.select(a, b);
                    t.view.reveal_caret = true;
                    return true;
                }
            }
            if expand {
                ask(
                    app,
                    ctx,
                    tab,
                    Query::SelectionRanges(pos),
                    Pending::Selection { tab },
                );
            }
        }
        CMD_LSP_INCOMING_CALLS => hierarchy_at_caret(app, ctx, Way::Callers),
        CMD_LSP_OUTGOING_CALLS => hierarchy_at_caret(app, ctx, Way::Callees),
        CMD_LSP_SUPERTYPES => hierarchy_at_caret(app, ctx, Way::Supertypes),
        CMD_LSP_SUBTYPES => hierarchy_at_caret(app, ctx, Way::Subtypes),
        CMD_LSP_COLOR => {
            let doc = &app.tabs[index].doc;
            let found = app
                .lsp
                .native
                .as_ref()
                .and_then(|n| n.features.colors.get(&tab))
                .filter(|(rev, _)| *rev == revision)
                .and_then(|(_, colors)| {
                    colors.iter().find(|c| {
                        from_lsp(doc, c.range.start) <= caret && caret <= from_lsp(doc, c.range.end)
                    })
                })
                .cloned();
            match found {
                Some(c) => {
                    state(app, ctx).color = Some(ColorBox {
                        tab,
                        revision,
                        range: c.range,
                        server: c.server,
                        color: c.color,
                        asked: None,
                        ways: Vec::new(),
                    })
                }
                None => app.notify(ctx, "No color at the caret"),
            }
        }
        CMD_LSP_OPEN_LINK => ask(
            app,
            ctx,
            tab,
            Query::DocumentLinks,
            Pending::Links { tab, caret },
        ),
        CMD_LSP_DOCUMENT_SYMBOLS => app.palette.show("@"),
        CMD_LSP_WORKSPACE_SYMBOLS => app.palette.show("#"),
        _ => return false,
    }
    true
}

/// The hierarchy of what is at the caret, in the Hierarchy panel.
pub fn hierarchy_at_caret(app: &mut App, ctx: &egui::Context, way: Way) {
    let Some((index, tab)) = running_tab(app, ctx) else {
        app.notify(ctx, "No language server runs for this document");
        return;
    };
    let doc = &app.tabs[index].doc;
    let pos = to_lsp(doc, doc.sel.caret);
    crate::hierarchy::show(app, ctx, tab, pos, way);
}

/// `lsp.json`'s `format_on_save` (or its palette toggle).
pub fn server_format_on_save(app: &mut App, ctx: &egui::Context) -> bool {
    state(app, ctx).options.format_on_save
}

/// Edit > Format on Save was switched off: `lsp.json`'s goes with it, until
/// the next start.
pub fn stop_format_on_save(app: &mut App, ctx: &egui::Context) {
    state(app, ctx).options.format_on_save = false;
}

/// The language server of tab `index` formats documents.
pub fn can_format(app: &mut App, ctx: &egui::Context, index: usize) -> bool {
    let tab = app.tabs[index].id;
    (server_running(app, tab) || crate::lsp::resting(app, tab))
        && offers(app, ctx, tab, "documentFormattingProvider")
}

/// The language server of tab `index` formats it (and the tab is saved
/// after, with `then_save`). False when no server can.
pub fn format_with_server(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    then_save: bool,
) -> bool {
    if !can_format(app, ctx, index) {
        return false;
    }
    let tab = app.tabs[index].id;
    let revision = app.tabs[index].doc.revision();
    let options = {
        let saved = app.active;
        app.active = index;
        let o = format_options(app);
        app.active = saved;
        o
    };
    if then_save {
        let deadline = now(ctx) + FORMAT_TIMEOUT;
        state(app, ctx).saving.push((tab, deadline));
    }
    ask(
        app,
        ctx,
        tab,
        Query::Format(options),
        Pending::Format {
            tab,
            revision,
            then_save,
        },
    );
    true
}

// ---- once a frame ------------------------------------------------------

/// Asks what the active document shows (hints, tokens, lenses, folding,
/// highlights, outline) once it rests, and keeps the palette's symbols
/// current.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let t = now(ctx);
    // saves whose formatting did not come in time
    let late: Vec<u64> = {
        let st = state(app, ctx);
        let late = st
            .saving
            .iter()
            .filter(|(_, d)| *d <= t)
            .map(|(tab, _)| *tab)
            .collect();
        st.saving.retain(|(_, d)| *d > t);
        late
    };
    for tab in late {
        if let Some(i) = tab_index(app, tab) {
            app.save_in_background(i, false);
        }
    }
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    {
        let st = state(app, ctx);
        st.auto.retain(|id, _| ids.contains(id));
        st.outlines.retain(|id, _| ids.contains(id));
        st.triggers.retain(|id, _| ids.contains(id));
        st.colors.retain(|id, _| ids.contains(id));
        st.newest.retain(|(id, _), _| ids.contains(id));
    }
    popups(app, ctx);
    let Some((index, tab)) = running_tab(app, ctx) else {
        return;
    };
    let (revision, caret, len) = {
        let d = &app.tabs[index].doc;
        (d.revision(), d.sel.caret, d.len_chars())
    };
    let has = |app: &mut App, k: &str| offers(app, ctx, tab, k);
    // answers about all of a large document would take too long
    let small = crate::lsp::asks_whole(&app.tabs[index].doc);
    let caps = Caps {
        inlay_hints: small && has(app, "inlayHintProvider"),
        code_lens: small && has(app, "codeLensProvider"),
        semantic_tokens: small && has(app, "semanticTokensProvider"),
        folding: small && has(app, "foldingRangeProvider"),
        highlights: has(app, "documentHighlightProvider"),
        symbols: has(app, "documentSymbolProvider"),
        linked: has(app, "linkedEditingRangeProvider"),
        colors: small && has(app, "colorProvider"),
    };
    // the caret is in ranges that still hold: nothing to ask
    let linked = app.tabs[index].view.lsp.linked.as_ref().is_some_and(|l| {
        l.revision == revision && l.ranges.iter().any(|r| r.0 <= caret && caret <= r.1)
    });
    let options = state(app, ctx).options;
    let (due, highlight_due, outline_due, linked_due, wait) = {
        let a = state(app, ctx).auto.entry(tab).or_default();
        if a.revision != revision {
            a.revision = revision;
            a.changed_at = t;
        }
        if a.caret != caret {
            a.caret = caret;
            a.caret_at = t;
        }
        let rested = t - a.changed_at >= SETTLE;
        let due = rested && a.sent != Some(revision);
        if due {
            a.sent = Some(revision);
        }
        let caret_rested = t - a.caret_at >= CARET_SETTLE && rested;
        let highlight_due = caret_rested && a.highlight_sent != Some((revision, caret));
        if highlight_due {
            a.highlight_sent = Some((revision, caret));
        }
        let outline_due = rested && a.outline_sent != Some(revision);
        // sooner than the others: the next key may already edit the name
        let linked_due = !linked
            && t - a.caret_at.max(a.changed_at) >= LINKED_SETTLE
            && a.linked_sent != Some((revision, caret));
        if linked_due {
            a.linked_sent = Some((revision, caret));
        }
        // when the next of these is due; nothing once all were asked for
        let settled = a.changed_at + SETTLE;
        let wait = [
            (a.sent != Some(revision), settled),
            (
                a.highlight_sent != Some((revision, caret)),
                settled.max(a.caret_at + CARET_SETTLE),
            ),
            (
                !linked && a.linked_sent != Some((revision, caret)),
                a.caret_at.max(a.changed_at) + LINKED_SETTLE,
            ),
        ]
        .into_iter()
        .filter(|(open, _)| *open)
        .map(|(_, at)| (at - t).max(0.0))
        .reduce(f64::min);
        (due, highlight_due, outline_due, linked_due, wait)
    };
    if let Some(wait) = wait {
        // a little late rather than a frame too early
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait + 0.005));
    }
    let doc = &app.tabs[index].doc;
    let whole = Range {
        start: to_lsp(doc, 0),
        end: to_lsp(doc, len),
    };
    let pos = to_lsp(doc, caret);
    if due {
        if options.inlay_hints && caps.inlay_hints {
            ask(
                app,
                ctx,
                tab,
                Query::InlayHints(whole),
                Pending::Inlay { tab, revision },
            );
        }
        if options.code_lens && caps.code_lens {
            ask(
                app,
                ctx,
                tab,
                Query::CodeLenses,
                Pending::Lenses { tab, revision },
            );
        }
        if options.semantic_tokens && caps.semantic_tokens {
            ask(
                app,
                ctx,
                tab,
                Query::SemanticTokens,
                Pending::Semantic { tab, revision },
            );
        }
        if options.folding && caps.folding {
            ask(
                app,
                ctx,
                tab,
                Query::FoldingRanges,
                Pending::Folding { tab, revision },
            );
        }
    }
    if due && options.document_colors && caps.colors {
        ask(
            app,
            ctx,
            tab,
            Query::DocumentColors,
            Pending::Colors { tab, revision },
        );
    }
    if linked_due && options.linked_editing && caps.linked {
        ask(
            app,
            ctx,
            tab,
            Query::LinkedEditing(pos),
            Pending::Linked {
                tab,
                revision,
                caret,
            },
        );
    }
    if highlight_due && options.document_highlights && caps.highlights {
        ask(
            app,
            ctx,
            tab,
            Query::DocumentHighlight(pos),
            Pending::Highlights { tab, revision },
        );
    }
    // the outline, for the Function List and the palette's `@`
    let wants_outline = app.panels.is_open(crate::panels::Panel::FunctionList)
        || app.breadcrumbs.show
        || (app.palette.open && app.palette.query.starts_with('@'));
    if wants_outline && outline_due && caps.symbols {
        state(app, ctx).auto.entry(tab).or_default().outline_sent = Some(revision);
        ask(
            app,
            ctx,
            tab,
            Query::DocumentSymbols,
            Pending::Outline { tab, revision },
        );
    }
    palette_symbols(app, ctx, tab, revision);
}

/// Servers know more than when they were last asked: ask again.
pub fn refresh(app: &mut App, ctx: &egui::Context) {
    let st = state(app, ctx);
    for a in st.auto.values_mut() {
        a.sent = None;
        a.outline_sent = None;
        a.highlight_sent = None;
        a.linked_sent = None;
    }
    st.palette_asked = None;
}

/// Keeps `app.palette.symbols` in step with its `@` / `#` query.
fn palette_symbols(app: &mut App, ctx: &egui::Context, tab: u64, revision: u64) {
    palette_labels(app, ctx);
    let query = app.palette.query.clone();
    let mode = query.chars().next();
    if !app.palette.open || !matches!(mode, Some('@') | Some('#')) {
        state(app, ctx).palette_asked = None;
        return;
    }
    if mode == Some('@') {
        // the syntax tree's outline, when the language has one
        if crate::breadcrumbs::palette_is_local(app) {
            state(app, ctx).palette_asked = None;
            return;
        }
        let outline = state(app, ctx)
            .outlines
            .get(&tab)
            .filter(|(r, _)| *r == revision)
            .map(|(_, s)| s.clone());
        match outline {
            Some(symbols) => {
                let key = format!("@{revision}");
                if state(app, ctx).palette_asked.as_deref() != Some(key.as_str()) {
                    set_palette_symbols(app, ctx, tab, &symbols);
                    state(app, ctx).palette_asked = Some(key);
                }
            }
            None => app.palette.symbols = None,
        }
        return;
    }
    let q = query[1..].trim().to_string();
    if state(app, ctx).palette_asked.as_deref() == Some(query.as_str()) {
        return;
    }
    state(app, ctx).palette_asked = Some(query.clone());
    if q.is_empty() {
        app.palette.symbols = Some(Vec::new());
        return;
    }
    ask(
        app,
        ctx,
        tab,
        Query::WorkspaceSymbols(q.clone()),
        Pending::WorkspaceSymbols { query: q },
    );
}

fn set_palette_symbols(app: &mut App, ctx: &egui::Context, tab: u64, symbols: &[Symbol]) {
    let entries = symbols
        .iter()
        .map(|s| crate::palette::SymbolEntry {
            label: format!("{}{}", "  ".repeat(s.depth as usize), s.name),
            detail: match (&s.path, &s.container) {
                (Some(p), _) => format!(
                    "{}  {}",
                    nex_lsp::features::symbol_kind_name(s.kind),
                    p.display()
                ),
                (None, Some(c)) => {
                    format!("{}  in {c}", nex_lsp::features::symbol_kind_name(s.kind))
                }
                (None, None) => nex_lsp::features::symbol_kind_name(s.kind).to_string(),
            },
        })
        .collect();
    let targets = symbols
        .iter()
        .map(|s| Target {
            path: s.path.clone(),
            tab,
            range: s.selection,
        })
        .collect();
    state(app, ctx).palette_targets = targets;
    app.palette.symbols = Some(entries);
    // an extension's labels for them, as zedex's project symbols show
    let slot =
        tab_index(app, tab).and_then(|i| crate::ext_labels::for_symbols(app, i, symbols, ctx));
    let depths = symbols.iter().map(|s| s.depth).collect();
    state(app, ctx).palette_labels = slot.zip(Some(depths));
}

/// Puts the labels extensions made in place of the palette's symbol
/// names, once they are made.
fn palette_labels(app: &mut App, ctx: &egui::Context) {
    let st = state(app, ctx);
    let Some(labels) = st
        .palette_labels
        .as_ref()
        .and_then(|(slot, _)| crate::ext_labels::take(slot))
    else {
        return;
    };
    let Some((_, depths)) = st.palette_labels.take() else {
        return;
    };
    let Some(entries) = app.palette.symbols.as_mut() else {
        return;
    };
    if entries.len() != labels.len() {
        return;
    }
    for ((e, label), depth) in entries.iter_mut().zip(&labels).zip(depths) {
        if let Some(t) = label.as_ref().and_then(crate::ext_labels::text) {
            e.label = format!("{}{}", "  ".repeat(depth as usize), t);
        }
    }
}

/// The palette's `@` / `#` row `i` was chosen.
pub fn go_to_palette_symbol(app: &mut App, ctx: &egui::Context, i: usize) {
    let Some(t) = state(app, ctx).palette_targets.get(i).cloned() else {
        return;
    };
    match t.path {
        Some(path) => go_to(app, &path, t.range),
        None => {
            if let Some(index) = tab_index(app, t.tab) {
                app.activate(index);
                select_range(app, index, t.range);
            }
        }
    }
}

/// The language server's outline of tab `index`'s document, when it has
/// one for the text as it is.
pub fn outline_symbols(app: &App, index: usize) -> Option<Vec<Symbol>> {
    let n = app.lsp.native.as_ref()?;
    let tab = &app.tabs[index];
    let (rev, symbols) = n.features.outlines.get(&tab.id)?;
    (*rev == tab.doc.revision()).then(|| symbols.clone())
}

// ---- answers -----------------------------------------------------------

/// Handles an answer; false when it was not for this module.
pub fn answer(app: &mut App, ctx: &egui::Context, request: u64, answer: Answer) -> bool {
    let Some(p) = state(app, ctx).pending.remove(&request) else {
        return false;
    };
    // the panel says itself what is wrong
    let hierarchy = |a: Answer| match a {
        Answer::Hierarchy(items) => Ok(items),
        Answer::Error(e) => Err(crate::said!("Language server: {e}")),
        _ => Err("The language server of this document does not offer this.".into()),
    };
    match p {
        Pending::HierarchyRoot { asked } => {
            crate::hierarchy::roots(app, ctx, asked, hierarchy(answer));
            return true;
        }
        Pending::HierarchyLevel { asked } => {
            if let Some(e) = crate::hierarchy::level(app, asked, hierarchy(answer)) {
                app.notify(ctx, e);
            }
            return true;
        }
        _ => {}
    }
    if let Answer::Error(e) = &answer {
        // automatic requests fail quietly
        if p.asked() {
            app.notify(ctx, crate::said!("Language server: {e}"));
        }
        if let Pending::Format {
            tab,
            then_save: true,
            ..
        } = p
        {
            save_now(app, ctx, tab);
        }
        return true;
    }
    match (p, answer) {
        (Pending::Goto { what }, Answer::Locations(locations)) => {
            show_locations(app, ctx, what, &crate::said!("Go to {what}"), locations)
        }
        (Pending::References { name }, Answer::Locations(locations)) => {
            let title = crate::said!("References to \"{name}\"");
            show_locations(app, ctx, "reference", &title, locations)
        }
        (Pending::PrepareRename { tab, word }, a) => {
            let name = match a {
                Answer::PrepareRename(None) => {
                    app.notify(ctx, "This symbol cannot be renamed");
                    return true;
                }
                Answer::PrepareRename(Some((_, name))) if !name.is_empty() => name,
                // the server takes any position, or offers no preparation
                _ => word,
            };
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            let pos = app.tabs[i].doc.sel.caret;
            state(app, ctx).rename = Some(RenameBox {
                tab,
                pos,
                name,
                focus: true,
            });
        }
        (Pending::Rename, Answer::Edit(edit)) => {
            if edit.is_empty() {
                app.notify(ctx, "Nothing to rename");
            } else {
                let files = apply_workspace_edit(app, &edit);
                app.notify(
                    ctx,
                    format!(
                        "Renamed in {files} file{}",
                        if files == 1 { "" } else { "s" }
                    ),
                );
            }
        }
        (
            Pending::CodeActions {
                tab,
                lenses,
                run_first,
            },
            a,
        ) => {
            let actions = match a {
                Answer::CodeActions(a) => a,
                _ => Vec::new(),
            };
            let mut items: Vec<Item> = actions
                .into_iter()
                .filter(|a| a.disabled.is_none())
                .map(Item::Action)
                .collect();
            if run_first {
                match items.into_iter().next() {
                    Some(Item::Action(a)) => run_action(app, ctx, tab, a),
                    _ => app.notify(ctx, "Nothing to organize"),
                }
                return true;
            }
            // the code lenses of the caret's line
            if let Some(i) = tab_index(app, tab) {
                let line = app.tabs[i].doc.line_of(app.tabs[i].doc.sel.caret) as u32;
                items.extend(
                    lenses
                        .into_iter()
                        .filter(|l| l.range.start.line == line && l.command.is_some())
                        .map(Item::Lens),
                );
            }
            if items.is_empty() {
                app.notify(ctx, "No code actions here");
            } else {
                state(app, ctx).actions = Some(ActionList {
                    tab,
                    items,
                    selected: 0,
                });
            }
        }
        (Pending::Run, _) => {}
        (
            Pending::Format {
                tab,
                revision,
                then_save,
            },
            Answer::TextEdits(edits),
        ) => {
            if let Some(i) = tab_index(app, tab) {
                // only onto the text it was asked for
                if app.tabs[i].doc.revision() == revision && !edits.is_empty() {
                    apply_text_edits(&mut app.tabs[i].doc, &edits);
                }
            }
            if then_save {
                save_now(app, ctx, tab);
            }
        }
        (Pending::Format { tab, then_save, .. }, _) => {
            if then_save {
                save_now(app, ctx, tab);
            }
        }
        (Pending::Signature { tab, open, command }, Answer::SignatureHelp(help)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            // a function only the language's list knows
            if help.is_none() && crate::lsp::builtin_running(app, tab) {
                if command && app.active == i {
                    crate::autocomplete::calltip(app);
                }
                let tip = &app.tabs[i].view.lsp.calltip;
                if tip.as_ref().is_some_and(|t| t.local.is_some()) {
                    return true;
                }
            }
            let view = &mut app.tabs[i].view.lsp;
            view.calltip = help.map(|h| {
                let param = h.active_parameter();
                crate::lsp_ui::CallTip {
                    open: view.calltip.as_ref().map_or(open, |c| c.open),
                    signatures: h.signatures.into_iter().map(|s| s.label).collect(),
                    current: h.active_signature,
                    param,
                    local: None,
                }
            });
        }
        (Pending::Inlay { tab, revision }, Answer::InlayHints(hints)) => {
            let count = hints.len();
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            if app.tabs[i].doc.revision() != revision {
                return true;
            }
            let make = move || -> Vec<(usize, String)> {
                let mut by_line: BTreeMap<usize, Vec<String>> = BTreeMap::new();
                for h in &hints {
                    let label = h.label.trim().to_string();
                    if !label.is_empty() {
                        by_line
                            .entry(h.position.line as usize)
                            .or_default()
                            .push(label);
                    }
                }
                let join = |(l, v): (usize, Vec<String>)| (l, v.join("  "));
                by_line.into_iter().map(join).collect()
            };
            behind(app, ctx, (tab, "inlay hints"), count, make, |view, new| {
                view.virtual_text.retain(|(_, t)| t.starts_with('\u{25B8}'));
                view.virtual_text.extend(new);
                view.virtual_text.sort_by_key(|(l, _)| *l);
            });
        }
        (Pending::Lenses { tab, revision }, Answer::CodeLenses(lenses)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            if app.tabs[i].doc.revision() != revision {
                return true;
            }
            let titles: Vec<(usize, String)> = lenses
                .iter()
                .filter_map(|l| {
                    Some((
                        l.range.start.line as usize,
                        l.command.as_ref()?.title.clone(),
                    ))
                })
                .collect();
            let make = move || -> Vec<(usize, String)> {
                let mut by_line: BTreeMap<usize, Vec<String>> = BTreeMap::new();
                for (line, title) in titles {
                    by_line.entry(line).or_default().push(title);
                }
                let join =
                    |(l, v): (usize, Vec<String>)| (l, format!("\u{25B8} {}", v.join(" | ")));
                by_line.into_iter().map(join).collect()
            };
            // lens titles start with a marker; inlay hints keep their place
            behind(
                app,
                ctx,
                (tab, "lenses"),
                lenses.len(),
                make,
                |view, new| {
                    view.virtual_text
                        .retain(|(_, t)| !t.starts_with('\u{25B8}'));
                    view.virtual_text.extend(new);
                    view.virtual_text.sort_by_key(|(l, _)| *l);
                },
            );
            native(app, ctx).lenses.insert(tab, lenses);
        }
        (Pending::Semantic { tab, revision }, Answer::SemanticTokens(tokens)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            let doc = &app.tabs[i].doc;
            if doc.revision() != revision {
                return true;
            }
            let places = doc.places();
            let count = tokens.len();
            let make = move || Arc::new(semantic_spans(&places, &tokens));
            behind(
                app,
                ctx,
                (tab, "semantic tokens"),
                count,
                make,
                |view, spans| {
                    view.semantic = Some(spans);
                },
            );
        }
        (Pending::Folding { tab, revision }, Answer::FoldingRanges(ranges)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            if app.tabs[i].doc.revision() != revision || ranges.is_empty() {
                return true;
            }
            let r = ranges
                .iter()
                .map(|f| (f.start_line as usize, f.end_line as usize))
                .collect();
            app.tabs[i].view.lsp.folding = Some((revision, Arc::new(r)));
        }
        (Pending::Highlights { tab, revision }, Answer::Highlights(h)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            let doc = &app.tabs[i].doc;
            if doc.revision() != revision {
                return true;
            }
            // a lone occurrence is not worth marking
            let ranges: Vec<(usize, usize)> = if h.len() > 1 {
                h.iter()
                    .map(|x| (from_lsp(doc, x.range.start), from_lsp(doc, x.range.end)))
                    .filter(|(a, b)| b > a)
                    .collect()
            } else {
                Vec::new()
            };
            app.tabs[i].view.lsp.highlights = ranges;
        }
        (Pending::Selection { tab }, Answer::SelectionRanges(ranges)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            let doc = &app.tabs[i].doc;
            let sel = (doc.sel.start(), doc.sel.end());
            let mut list: Vec<(usize, usize)> = ranges
                .iter()
                .map(|r| (from_lsp(doc, r.start), from_lsp(doc, r.end)))
                .collect();
            list.dedup();
            // the first range bigger than the selection
            let at = list
                .iter()
                .position(|&(a, b)| a <= sel.0 && b >= sel.1 && (a, b) != sel);
            let Some(at) = at else { return true };
            if sel.0 != sel.1 {
                list.insert(at, sel);
            } else {
                list.insert(0, sel);
            }
            let at = list.iter().position(|r| *r == sel).unwrap_or(0) + 1;
            let (a, b) = list[at.min(list.len() - 1)];
            let t = &mut app.tabs[i];
            t.doc.select(a, b);
            t.view.reveal_caret = true;
            state(app, ctx).selection = Some((tab, list, at));
        }
        (Pending::Resolve { item }, Answer::Completion(full)) => {
            completion_resolved(app, item, *full);
        }
        (Pending::LateImport { tab, line }, Answer::Completion(full)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            // above the line that was typed in nothing moved since
            let edits: Vec<TextEdit> = full
                .additional_edits
                .into_iter()
                .filter(|e| e.range.end.line <= line && e.range.start.line < line.max(1))
                .collect();
            if !edits.is_empty() {
                apply_beside(&mut app.tabs[i].doc, &edits);
            }
        }
        (
            Pending::Linked {
                tab,
                revision,
                caret,
            },
            Answer::LinkedRanges(ranges),
        ) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            let t = &mut app.tabs[i];
            if t.doc.revision() != revision {
                return true;
            }
            let ranges: Vec<(usize, usize)> = ranges
                .iter()
                .map(|r| (from_lsp(&t.doc, r.start), from_lsp(&t.doc, r.end)))
                .collect();
            let text = |r: &(usize, usize)| t.doc.slice(r.0, r.1);
            let linked = ranges.len() > 1
                && ranges.iter().any(|r| r.0 <= caret && caret <= r.1)
                && ranges.iter().all(|r| text(r) == text(&ranges[0]));
            t.view.lsp.linked = linked.then_some(crate::lsp_ui::Linked { revision, ranges });
        }
        (Pending::Colors { tab, revision }, Answer::Colors(colors)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            let t = &mut app.tabs[i];
            if t.doc.revision() != revision {
                return true;
            }
            t.view.lsp.colors = colors
                .iter()
                .map(|c| crate::lsp_ui::ColorMark {
                    start: from_lsp(&t.doc, c.range.start),
                    end: from_lsp(&t.doc, c.range.end),
                    color: color32(c.color),
                })
                .collect();
            state(app, ctx).colors.insert(tab, (revision, colors));
        }
        (Pending::ColorPresentations { color }, Answer::ColorPresentations(ways)) => {
            if let Some(b) = &mut state(app, ctx).color {
                if b.asked == Some(color) {
                    b.ways = ways;
                }
            }
        }
        (Pending::FileRename { from, to }, Answer::Edit(edit)) => {
            let edit = edit.renamed(&from, &to);
            if !edit.is_empty() {
                let files = apply_workspace_edit(app, &edit);
                app.notify(
                    ctx,
                    format!(
                        "Updated {files} file{} for the new name (not saved yet)",
                        if files == 1 { "" } else { "s" }
                    ),
                );
            }
        }
        (Pending::Outline { tab, revision }, Answer::Symbols(symbols)) => {
            state(app, ctx).outlines.insert(tab, (revision, symbols));
        }
        (Pending::WorkspaceSymbols { query }, Answer::Symbols(symbols)) => {
            // only while the palette still asks for it
            if app.palette.query.get(1..).map(str::trim) == Some(query.as_str()) {
                let tab = app.tabs[app.active.min(app.tabs.len() - 1)].id;
                set_palette_symbols(app, ctx, tab, &symbols);
            }
        }
        (Pending::Links { tab, caret }, Answer::Links(links)) => {
            let Some(i) = tab_index(app, tab) else {
                return true;
            };
            let doc = &app.tabs[i].doc;
            let hit = links.into_iter().find(|l| {
                from_lsp(doc, l.range.start) <= caret && caret <= from_lsp(doc, l.range.end)
            });
            match hit.and_then(|l| l.target) {
                Some(t) => match nex_lsp::path_from_uri(&t) {
                    Some(path) => app.open_path(&path),
                    None => {
                        let _ = crate::platform::open_url(ctx, &t);
                    }
                },
                None => app.notify(ctx, "No link at the caret"),
            }
        }
        (p, Answer::Unsupported) if p.asked() => {
            app.notify(ctx, "The language server does not offer this");
        }
        _ => {}
    }
    true
}

fn save_now(app: &mut App, ctx: &egui::Context, tab: u64) {
    let st = state(app, ctx);
    let waiting = st.saving.iter().any(|(t, _)| *t == tab);
    st.saving.retain(|(t, _)| *t != tab);
    if waiting {
        if let Some(i) = tab_index(app, tab) {
            app.save_in_background(i, false);
        }
    }
}

/// Signature help while typing: asked on the servers' trigger characters.
pub fn typed(app: &mut App, ctx: &egui::Context, index: usize, c: char) {
    let tab = app.tabs[index].id;
    let triggers = state(app, ctx)
        .triggers
        .get(&tab)
        .cloned()
        .unwrap_or_default();
    let doc = &app.tabs[index].doc;
    let caret = doc.sel.caret;
    let open_tip = app.tabs[index].view.lsp.calltip.is_some();
    let sig = triggers.signature_help.contains(&c)
        || (open_tip && triggers.signature_retrigger.contains(&c))
        || (open_tip && c == ',');
    if sig {
        let pos = to_lsp(doc, caret);
        let open = caret.saturating_sub(1);
        ask(
            app,
            ctx,
            tab,
            Query::SignatureHelp(pos),
            Pending::Signature {
                tab,
                open,
                command: false,
            },
        );
    }
    // zedex leaves these to their own indentation
    let language = language_of(app, index).name;
    let formats = !matches!(language, "c" | "cpp" | "verilog");
    if formats && triggers.format_on_type.contains(&c) && !app.tabs[index].doc.has_multiple() {
        let pos = to_lsp(&app.tabs[index].doc, caret);
        let revision = app.tabs[index].doc.revision();
        let saved = app.active;
        app.active = index;
        let options = format_options(app);
        app.active = saved;
        ask(
            app,
            ctx,
            tab,
            Query::FormatOnType {
                pos,
                ch: c,
                options,
            },
            Pending::Format {
                tab,
                revision,
                then_save: false,
            },
        );
    }
}

// ---- edits -------------------------------------------------------------

/// Applies LSP text edits to `doc` as one undo step; the caret keeps its
/// place in the text around it.
pub fn apply_text_edits(doc: &mut Document, edits: &[TextEdit]) {
    let mut spans: Vec<(usize, usize, usize, &str)> = edits
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let a = from_lsp(doc, e.range.start);
            let b = from_lsp(doc, e.range.end).max(a);
            (a, b, i, e.new_text.as_str())
        })
        .collect();
    // from the end, so that earlier positions stay valid; edits at one
    // place go in in their order
    spans.sort_by_key(|x| std::cmp::Reverse((x.0, x.2)));
    let caret = doc.sel.caret;
    let mut shift: isize = 0;
    doc.begin_undo_group();
    for &(a, b, _, text) in &spans {
        let n = text.chars().count();
        if b <= caret {
            shift += n as isize - (b - a) as isize;
        }
        doc.replace_range(a, b, text);
    }
    doc.end_undo_group();
    let to = (caret as isize + shift).clamp(0, doc.len_chars() as isize) as usize;
    doc.set_caret(to, false);
}

/// [`apply_text_edits`] above what is being typed: the selections stay on
/// their text.
pub fn apply_beside(doc: &mut Document, edits: &[TextEdit]) {
    let before = (doc.sel, doc.extra.clone(), doc.sel.caret);
    apply_text_edits(doc, edits);
    let by = doc.sel.caret as isize - before.2 as isize;
    let moved = |p: usize| (p as isize + by).max(0) as usize;
    let moved = |s: nex_core::Selection| nex_core::Selection {
        anchor: moved(s.anchor),
        caret: moved(s.caret),
    };
    doc.set_selections(moved(before.0), before.1.into_iter().map(moved).collect());
}

/// Applies a workspace edit: open documents are edited in place, other
/// files are opened and edited (unsaved). Returns the number of files.
pub fn apply_workspace_edit(app: &mut App, edit: &WorkspaceEdit) -> usize {
    crate::saving::wait_all(app);
    let active = app.active;
    let only_edits = (edit.changes.iter()).all(|c| matches!(c, FileChange::Edit { .. }));
    let mut files = 0;
    for change in &edit.changes {
        match change {
            FileChange::Edit { path, edits } => {
                if edits.is_empty() {
                    continue;
                }
                if let Some(i) = tab_with(app, path) {
                    apply_text_edits(&mut app.tabs[i].doc, edits);
                    files += 1;
                    continue;
                }
                // a file that is then renamed or deleted is edited first
                if !only_edits {
                    crate::opening::open_now(app, path);
                    if let Some(i) = tab_with(app, path) {
                        apply_text_edits(&mut app.tabs[i].doc, edits);
                        files += 1;
                    }
                    continue;
                }
                let edits = edits.clone();
                let edit = move |app: &mut App| {
                    let i = crate::views::document_index(app, app.active);
                    apply_text_edits(&mut app.tabs[i].doc, &edits);
                };
                crate::opening::open_behind(app, path, Box::new(edit));
                files += 1;
            }
            FileChange::Create { path } => {
                if !crate::drives::answers(path) {
                    continue;
                }
                if !nex_core::fs::exists(path) {
                    if let Some(dir) = path.parent() {
                        let _ = nex_core::fs::create_dir_all(dir);
                    }
                    let _ = nex_core::fs::create_new(path);
                }
                files += 1;
            }
            FileChange::Rename { from, to } => {
                if !crate::drives::answers(from) || !crate::drives::answers(to) {
                    continue;
                }
                if nex_core::fs::rename(from, to).is_ok() {
                    for t in &mut app.tabs {
                        if t.doc.path.as_deref() == Some(from.as_path()) {
                            app.watch.renamed(t.id, to);
                            t.doc.path = Some(to.clone());
                        }
                    }
                }
                files += 1;
            }
            FileChange::Delete { path } => {
                if !crate::drives::answers(path) {
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                let _ = std::fs::remove_file(path);
                #[cfg(target_arch = "wasm32")]
                let _ = nex_core::fs::remove(path);
                files += 1;
            }
        }
    }
    if active < app.tabs.len() {
        app.activate(active);
    }
    files
}

/// The tab of `path`.
fn tab_with(app: &App, path: &Path) -> Option<usize> {
    let find = |app: &App| {
        app.tabs
            .iter()
            .position(|t| t.doc.path.as_deref() == Some(path))
    };
    // the web app can have two documents of one name: the active one, whose
    // server answered, comes first
    if app
        .tabs
        .get(app.active)
        .is_some_and(|t| t.doc.path.as_deref() == Some(path))
    {
        return Some(app.active);
    }
    find(app)
}

fn select_range(app: &mut App, index: usize, r: Range) {
    let t = &mut app.tabs[index];
    let a = from_lsp(&t.doc, r.start);
    let b = from_lsp(&t.doc, r.end);
    t.doc.select(a, b.max(a));
    t.view.reveal_caret = true;
    t.view.focus = true;
}

pub(crate) fn go_to(app: &mut App, path: &Path, r: Range) {
    if let Some(i) = tab_with(app, path) {
        app.activate(i);
        select_range(app, i, r);
        return;
    }
    // (in the web app it may be another document that is in front)
    let at = path.to_path_buf();
    app.open_path_then(path, move |app| {
        let i = if crate::platform::IS_WEB {
            tab_with(app, &at)
        } else {
            Some(app.active)
        };
        if let Some(i) = i {
            select_range(app, i, r);
        }
    });
}

/// One place: jump there. Several: list them in the Search results panel.
#[cfg(target_arch = "wasm32")]
fn show_locations(
    app: &mut App,
    ctx: &egui::Context,
    what: &str,
    title: &str,
    locations: Vec<Location>,
) {
    // the lines of files that are not open have to be read first
    let mut paths: Vec<PathBuf> = locations.iter().map(|l| l.path.clone()).collect();
    paths.sort();
    paths.dedup();
    if locations.len() < 2 {
        paths.clear();
    }
    let (ctx, what, title) = (ctx.clone(), what.to_string(), title.to_string());
    crate::platform::with_files(app, paths, move |app| {
        list_locations(app, &ctx, &what, &title, locations)
    });
}

#[cfg(not(target_arch = "wasm32"))]
use list_locations as show_locations;

fn list_locations(
    app: &mut App,
    ctx: &egui::Context,
    what: &str,
    title: &str,
    locations: Vec<Location>,
) {
    match locations.len() {
        0 => app.notify(ctx, crate::said!("No {what} found")),
        1 if what != "reference" => {
            let l = &locations[0];
            go_to(app, &l.path.clone(), l.range);
        }
        _ => {
            let mut by_file: BTreeMap<PathBuf, Vec<Range>> = BTreeMap::new();
            for l in locations {
                by_file.entry(l.path).or_default().push(l.range);
            }
            let files: Vec<FileHits> = by_file
                .into_iter()
                .map(|(path, ranges)| file_hits(app, path, ranges, |_| String::new()))
                .collect();
            let n: usize = files.iter().map(|f| f.hits.len()).sum();
            let header = format!(
                "{title} ({n} {what}{} in {} file{})",
                if n == 1 { "" } else { "s" },
                files.len(),
                if files.len() == 1 { "" } else { "s" }
            );
            if what != "reference" {
                crate::find_ops::show_results(app, header, files);
            } else if !crate::find_ops::show_results_editable(app, header, files) {
                app.notify(ctx, KEPT_EDITS);
            }
        }
    }
}

/// Why a list opened only in the Search results list.
const KEPT_EDITS: &str =
    "Listed in Search results; the results being edited stay open until saved or discarded";

/// The hits of one file: each range's line text (from its tab, or read
/// from disk) with the range marked, and `suffix` after it.
fn file_hits(
    app: &App,
    path: PathBuf,
    mut ranges: Vec<Range>,
    suffix: impl Fn(usize) -> String,
) -> FileHits {
    ranges.sort_by_key(|r| r.start);
    let tab = app
        .tabs
        .iter()
        .find(|t| t.doc.path.as_deref() == Some(path.as_path()));
    let loaded;
    let doc: &Document = match tab {
        Some(t) => &t.doc,
        None => {
            let bytes = crate::drives::read(&path).unwrap_or_default();
            loaded = Document::from_bytes(&bytes);
            &loaded
        }
    };
    let lines = doc.len_lines();
    let hits = ranges
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let line = (r.start.line as usize).min(lines.saturating_sub(1));
            let start = doc.line_start(line);
            let a = from_lsp(doc, r.start).saturating_sub(start);
            let b = if r.end.line == r.start.line {
                from_lsp(doc, r.end).saturating_sub(start)
            } else {
                doc.line_end(line) - start
            };
            Hit {
                line,
                cols: (a, b.max(a)),
                text: format!("{}{}", doc.line_text(line), suffix(i)).into(),
                more: Vec::new(),
            }
        })
        .collect();
    FileHits {
        name: path.display().to_string(),
        tab: tab.map(|t| t.id),
        path: Some(path),
        hits,
        collapsed: false,
        notes: Vec::new(),
    }
}

/// Keeps what servers report for any file, for the problems list.
pub fn file_diagnostics(
    app: &mut App,
    ctx: &egui::Context,
    server: String,
    path: PathBuf,
    items: Vec<Diagnostic>,
) {
    let p = &mut state(app, ctx).problems;
    let entry = p.entry(path.clone()).or_default();
    if items.is_empty() {
        entry.remove(&server);
        if entry.is_empty() {
            p.remove(&path);
        }
    } else {
        entry.insert(server, items);
    }
}

/// Count of errors and warnings over the project, for the status bar.
pub fn problem_counts(app: &App) -> Option<(usize, usize)> {
    let problems = app.lsp.native.as_ref().map(|n| &n.features.problems);
    #[cfg(not(target_arch = "wasm32"))]
    let (mut e, mut w) = crate::build_errors::counts(app, &|path| reported_lines(problems, path));
    #[cfg(target_arch = "wasm32")]
    let (mut e, mut w) = (0, 0);
    for servers in problems.into_iter().flat_map(|p| p.values()) {
        for d in servers.values().flatten() {
            match d.severity {
                nex_lsp::Severity::Error => e += 1,
                nex_lsp::Severity::Warning => w += 1,
                _ => {}
            }
        }
    }
    (e + w > 0).then_some((e, w))
}

/// The lines of a file with something a server reports, and what kind.
#[cfg(not(target_arch = "wasm32"))]
fn reported_lines(
    problems: Option<&Problems>,
    path: &Path,
) -> std::collections::HashSet<(u32, u8)> {
    let servers = problems.and_then(|p| p.get(path)).into_iter();
    let all = servers.flat_map(|s| s.values()).flatten();
    all.map(|d| (d.range.start.line, d.severity as u8))
        .collect()
}

fn show_problems(app: &mut App, ctx: &egui::Context) {
    let native = app.lsp.native.as_ref();
    #[allow(unused_mut)]
    let mut problems = native.map_or_else(Problems::new, |n| n.features.problems.clone());
    #[cfg(not(target_arch = "wasm32"))]
    {
        let built = crate::build_errors::problems(app, &|p| reported_lines(Some(&problems), p));
        for (path, list) in built {
            let servers = problems.entry(path).or_default();
            // apart from the servers, by a name none has
            servers.insert(String::new(), list);
        }
    }
    let mut files = Vec::new();
    let (mut errors, mut warnings) = (0, 0);
    for (path, servers) in problems {
        let mut list: Vec<Diagnostic> = servers.into_values().flatten().collect();
        list.sort_by_key(|d| (d.range.start, d.severity));
        for d in &list {
            match d.severity {
                nex_lsp::Severity::Error => errors += 1,
                nex_lsp::Severity::Warning => warnings += 1,
                _ => {}
            }
        }
        let ranges = list.iter().map(|d| d.range).collect();
        let notes: Vec<String> = list.iter().map(problem_text).collect();
        let mut fh = file_hits(app, path, ranges, |i| format!("    \u{2190} {}", notes[i]));
        // the messages, for the editable excerpts
        fh.notes = list
            .iter()
            .zip(fh.hits.iter())
            .zip(notes)
            .map(|((d, h), text)| crate::multibuffer::Note {
                line: h.line,
                severity: d.severity as u8,
                text,
            })
            .collect();
        files.push(fh);
    }
    let header = format!(
        "Problems ({errors} error{}, {warnings} warning{} in {} file{})",
        if errors == 1 { "" } else { "s" },
        if warnings == 1 { "" } else { "s" },
        files.len(),
        if files.len() == 1 { "" } else { "s" }
    );
    if files.is_empty() {
        crate::find_ops::show_results(app, header, files);
    } else if !crate::find_ops::show_results_editable(app, header, files) {
        app.notify(ctx, KEPT_EDITS);
    }
}

/// A diagnostic as its tooltip shows it: source, message, rule, and the
/// places that explain it.
pub fn diagnostic_tip(d: &Diagnostic) -> String {
    let mut tip = match &d.source {
        Some(s) => format!("{s}: {}", d.message),
        None => d.message.clone(),
    };
    if let Some(c) = &d.code {
        tip.push_str(&format!(" [{c}]"));
    }
    for (l, text) in &d.related {
        let file = l.path.file_name().unwrap_or_default().to_string_lossy();
        tip.push_str(&format!("\n  {file}:{}: {text}", l.range.start.line + 1));
    }
    tip
}

/// `error: message (source)`: a diagnostic's first line.
fn problem_text(d: &Diagnostic) -> String {
    let sev = match d.severity {
        nex_lsp::Severity::Error => "error",
        nex_lsp::Severity::Warning => "warning",
        nex_lsp::Severity::Information => "info",
        nex_lsp::Severity::Hint => "hint",
    };
    let msg = d.message.lines().next().unwrap_or_default();
    match &d.source {
        Some(s) => format!("{sev}: {msg} ({s})"),
        None => format!("{sev}: {msg}"),
    }
}

// ---- semantic tokens ----------------------------------------------------

/// The highlight name whose colour a semantic token type takes.
pub fn capture_for(token_type: &str, modifiers: &[String]) -> Option<&'static str> {
    Some(match token_type {
        "function" => "function",
        "method" => "function.method",
        "macro" => "function.macro",
        "type" | "class" | "struct" | "enum" | "interface" | "typeParameter" | "typeAlias" => {
            "type"
        }
        "namespace" | "module" => "namespace",
        "parameter" => "variable.parameter",
        "property" | "field" => "property",
        "enumMember" => "constant",
        "variable" if modifiers.iter().any(|m| m == "readonly" || m == "constant") => "constant",
        "decorator" | "attribute" | "attributeBracket" => "attribute",
        "keyword" | "selfKeyword" => "keyword",
        "lifetime" => "lifetime",
        "label" => "label",
        "comment" => "comment",
        _ => return None,
    })
}

fn semantic_spans(
    doc: &nex_core::Places,
    tokens: &[nex_lsp::features::SemanticToken],
) -> Vec<SemanticSpan> {
    let lines = doc.len_lines();
    tokens
        .iter()
        .filter_map(|t| {
            let capture = capture_for(&t.token_type, &t.modifiers)?;
            let line = t.line as usize;
            if line >= lines {
                return None;
            }
            let start = doc.utf16_to_pos(line, 0);
            let a = doc.utf16_to_pos(line, t.start as usize) - start;
            let b = doc.utf16_to_pos(line, (t.start + t.length) as usize) - start;
            (b > a).then_some(SemanticSpan {
                line,
                start: a,
                end: b,
                capture,
            })
        })
        .collect()
}

// ---- popups ------------------------------------------------------------

fn popups(app: &mut App, ctx: &egui::Context) {
    action_list(app, ctx);
    rename_box(app, ctx);
    color_box(app, ctx);
    question_box(app, ctx);
    offer_box(app, ctx);
    crate::zed_servers::frame(app, ctx);
}

fn color32(c: [f32; 4]) -> egui::Color32 {
    let [r, g, b, a] = c.map(|v| (v * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Edit Color at Caret: a colour picker, and the ways the server knows to
/// write the colour.
fn color_box(app: &mut App, ctx: &egui::Context) {
    let Some(mut b) = state(app, ctx).color.take() else {
        return;
    };
    // the text changed: the range is not the colour's any more
    let Some(i) = tab_index(app, b.tab).filter(|&i| app.tabs[i].doc.revision() == b.revision)
    else {
        return;
    };
    let mut open = true;
    let mut chosen = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("Color")) {
        open = false;
    }
    egui::Window::new("Color")
        .id(egui::Id::unique("Color"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
        .show(ctx, |ui| {
            let mut c = egui::Rgba::from(color32(b.color)).to_srgba_unmultiplied();
            let mut picked = egui::ecolor::Hsva::from_srgba_unmultiplied(c);
            if egui::color_picker::color_picker_hsva_2d(
                ui,
                &mut picked,
                egui::color_picker::Alpha::OnlyBlend,
            ) {
                c = picked.to_srgba_unmultiplied();
                b.color = c.map(|v| v as f32 / 255.0);
            }
            ui.separator();
            for (n, w) in b.ways.iter().enumerate() {
                if ui.button(&w.label).clicked() {
                    chosen = Some(n);
                }
            }
        });
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return;
    }
    if let Some(n) = chosen {
        apply_text_edits(&mut app.tabs[i].doc, &b.ways[n].edits);
        return;
    }
    if !open {
        return;
    }
    if b.asked != Some(b.color) && !ctx.input(|i| i.pointer.any_down()) {
        b.asked = Some(b.color);
        let query = Query::ColorPresentations {
            range: b.range,
            color: b.color,
            server: b.server,
        };
        let then = Pending::ColorPresentations { color: b.color };
        ask(app, ctx, b.tab, query, then);
    }
    state(app, ctx).color = Some(b);
}

/// `window/showMessageRequest`.
pub fn question(
    app: &mut App,
    ctx: &egui::Context,
    id: u64,
    server: String,
    text: String,
    choices: Vec<String>,
) {
    state(app, ctx).questions.push_back(Question {
        id,
        server,
        text,
        choices,
    });
}

/// Asks before something is installed, in the status bar. `offer` says which
/// version of what, and from where; with `open` it does not wait for a
/// click.
pub fn ask_install(app: &mut App, ctx: &egui::Context, of: Offered, offer: &str, open: bool) {
    let what = match &of {
        Offered::Server(_) => "A file you opened has a language server that is not installed.",
        Offered::Prettier(_) => "Prettier formats this file, and is not installed.",
    };
    let text = format!(
        "{what} NotepadEX would install {offer}. It is a program that runs on your computer."
    );
    drop_offer(app, ctx, of.name());
    let offers = &mut state(app, ctx).offers;
    let new = Offer { of, text, open };
    if open {
        offers.push_front(new);
    } else {
        offers.push_back(new);
    }
    ctx.request_repaint();
}

/// `name` is not offered any more: it is being installed, or offered anew.
pub fn drop_offer(app: &mut App, ctx: &egui::Context, name: &str) {
    state(app, ctx).offers.retain(|o| o.of.name() != name);
}

/// The first offer in the status bar: a click opens it.
pub fn install_field(app: &mut App, ui: &mut egui::Ui) {
    let asked = |app: &App| {
        let offers = &app.lsp.native.as_ref()?.features.offers;
        offers.front().map(|o| o.of.name().to_string())
    };
    let asked = asked(app);
    offer_field(app, ui);
    // what the document lacks, though its offer was declined or there is
    // none
    crate::zed_servers::field(app, ui, asked.as_deref());
}

fn offer_field(app: &mut App, ui: &mut egui::Ui) {
    let t = app.theme;
    let Some(s) = app.lsp.native.as_mut().map(|n| &mut n.features) else {
        return;
    };
    let Some(offer) = s.offers.front_mut() else {
        return;
    };
    let text = crate::said!("Install {}?", offer.of.name());
    let width = status_popup::field_width(ui, &text);
    s.offers_squeezed = ui.available_width() < width;
    if s.offers_squeezed {
        return;
    }
    let resp = status_popup::field(ui, &t, &text, width, 0.0);
    if std::mem::take(&mut offer.open) {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
    }
    if resp.clicked() {
        crate::zed_servers::opened(app);
    }
    let mut pressed = Pressed::default();
    status_popup::show(&resp, |ui| {
        status_popup::heading(ui, &text);
        pressed = offer_ui(app, ui, true);
        pressed.closes()
    });
    let ctx = ui.ctx().clone();
    pressed.take_effect(app, &ctx);
}

/// What was pressed in an offer: an answer, or another way to get the
/// server.
#[derive(Default)]
struct Pressed {
    answer: Option<Consent>,
    other: Option<(crate::zed_servers::Missing, crate::zed_servers::Action)>,
}

impl Pressed {
    fn closes(&self) -> bool {
        use crate::zed_servers::Action;
        let other = self.other.as_ref();
        self.answer.is_some() || other.is_some_and(|(_, a)| !matches!(a, Action::Extension(..)))
    }

    fn take_effect(self, app: &mut App, ctx: &egui::Context) {
        if let Some(answer) = self.answer {
            answer_offer(app, ctx, answer);
        }
        if let Some((missing, action)) = self.other {
            crate::zed_servers::act(app, ctx, &missing, action);
        }
    }
}

/// The first offer; `asked`: the user opened it.
fn offer_ui(app: &mut App, ui: &mut egui::Ui, asked: bool) -> Pressed {
    let mut pressed = Pressed::default();
    let first = |app: &App| {
        let offer = app.lsp.native.as_ref()?.features.offers.front()?;
        let server = match &offer.of {
            Offered::Server(server) => Some(server.clone()),
            Offered::Prettier(_) => None,
        };
        Some((offer.text.clone(), server))
    };
    let Some((text, server)) = first(app) else {
        return pressed;
    };
    ui.label(&text);
    let buttons = vec![
        ("Install", Consent::Install, true),
        ("Not Now", Consent::NotNow, true),
        ("Don't Ask Again", Consent::Never, true),
    ];
    pressed.answer = status_popup::buttons(ui, buttons);
    if let Some(server) = server {
        let missing = crate::zed_servers::Missing::offered(app, &server);
        let action = crate::zed_servers::ways(app, ui, &missing, !asked);
        pressed.other = action.map(|a| (missing, a));
    }
    pressed
}

fn answer_offer(app: &mut App, ctx: &egui::Context, answer: Consent) {
    let n = native(app, ctx);
    match n.features.offers.pop_front().map(|o| o.of) {
        Some(Offered::Server(server)) => {
            n.manager.send(Command::InstallAnswer { server, answer });
        }
        Some(Offered::Prettier(waiting)) => {
            crate::formatters::prettier_answer(app, ctx, waiting, answer);
        }
        None => {}
    }
}

/// The offer as a window: there is no status bar, or no room in it.
fn offer_box(app: &mut App, ctx: &egui::Context) {
    let hidden = app
        .dialogs
        .preference_page("General")
        .checked("IDC_CHECK_HIDESTATUSBAR");
    let s = state(app, ctx);
    if !(hidden || s.offers_squeezed) || !s.questions.is_empty() {
        return;
    }
    let Some(offer) = s.offers.front() else {
        return;
    };
    let id = egui::Id::unique("install_offer");
    let title = crate::said!("Install {}?", offer.of.name());
    let mut open = !crate::os_window::escaped(ctx, id);
    let mut pressed = Pressed::default();
    if !offer.open {
        crate::tab_order::by_itself(ctx, id);
    }
    egui::Window::new(title)
        .id(id)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), status_popup::WIDTH));
            pressed = offer_ui(app, ui, false);
        });
    if !open {
        pressed.answer = Some(Consent::NotNow);
    }
    pressed.take_effect(app, ctx);
}

fn question_box(app: &mut App, ctx: &egui::Context) {
    let n = native(app, ctx);
    let Some(q) = n.features.questions.front() else {
        return;
    };
    let mut open = true;
    let mut choice = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("lsp_question")) {
        open = false;
    }
    crate::tab_order::by_itself(ctx, egui::Id::unique("lsp_question"));
    egui::Window::new(&q.server)
        .id(egui::Id::unique("lsp_question"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 420.0));
            ui.label(&q.text);
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for (i, c) in q.choices.iter().enumerate() {
                    if ui.button(c).clicked() {
                        choice = Some(i);
                    }
                }
            });
        });
    if choice.is_some() || !open {
        let Some(q) = n.features.questions.pop_front() else {
            return;
        };
        let question = q.id;
        n.manager.send(Command::Reply { question, choice });
    }
}

// ---- completion and renamed files --------------------------------------

/// Asks what a completion item left out, for the list on screen.
pub fn resolve_completion(
    app: &mut App,
    ctx: &egui::Context,
    tab: u64,
    of: (u64, usize),
    item: CompletionItem,
) {
    let query = Query::ResolveCompletion(Box::new(item));
    ask(app, ctx, tab, query, Pending::Resolve { item: of });
}

/// An item went into `line`: its command runs, and with `late` its import
/// is asked for.
pub fn completion_accepted(
    app: &mut App,
    ctx: &egui::Context,
    tab: u64,
    line: u32,
    mut item: CompletionItem,
    late: bool,
) {
    let (command, server) = (item.command.take(), item.server);
    if late {
        let query = Query::ResolveCompletion(Box::new(item));
        ask(app, ctx, tab, query, Pending::LateImport { tab, line });
    }
    if let Some(command) = command {
        run_command(app, ctx, tab, server, command);
    }
}

/// A file or folder has a new name: the servers say what refers to the old
/// one.
pub fn file_renamed(app: &mut App, from: &Path, to: &Path) {
    let Some(n) = app.lsp.native.as_mut() else {
        return;
    };
    let folder = crate::drives::is_dir(to) == Some(true);
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    let update = n.features.options.update_imports;
    if update {
        let request = n.manager.request_id();
        n.manager.send(Command::WillRename {
            request,
            from: from.clone(),
            to: to.clone(),
            folder,
        });
        let then = Pending::FileRename {
            from: from.clone(),
            to: to.clone(),
        };
        n.features.pending.insert(request, then);
    }
    n.manager.send(Command::Renamed {
        from,
        to,
        folder,
        update,
    });
}

fn action_list(app: &mut App, ctx: &egui::Context) {
    let Some(list) = app
        .lsp
        .native
        .as_mut()
        .and_then(|n| n.features.actions.take())
    else {
        return;
    };
    let mut list = list;
    let mut chosen = None;
    let mut close = false;
    ctx.input_mut(|i| {
        let n = list.items.len();
        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
            list.selected = (list.selected + 1) % n;
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
            list.selected = (list.selected + n - 1) % n;
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
            chosen = Some(list.selected);
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
            close = true;
        }
    });
    egui::Window::new("Code Actions")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
        .show(ctx, |ui| {
            for (i, item) in list.items.iter().enumerate() {
                let (title, tag) = match item {
                    Item::Action(a) => (
                        a.title.as_str(),
                        match a.kind.as_deref() {
                            Some(k) if k.starts_with("quickfix") => "fix",
                            Some(k) if k.starts_with("refactor") => "refactor",
                            Some(k) if k.starts_with("source") => "source",
                            _ => "",
                        },
                    ),
                    Item::Lens(l) => (l.command.as_ref().map_or("", |c| c.title.as_str()), "lens"),
                };
                let preferred = matches!(item, Item::Action(a) if a.preferred);
                let label = if preferred {
                    format!("\u{2605} {title}")
                } else {
                    title.to_string()
                };
                ui.horizontal(|ui| {
                    if ui.selectable_label(i == list.selected, label).clicked() {
                        chosen = Some(i);
                    }
                    if !tag.is_empty() {
                        ui.weak(tag);
                    }
                });
            }
            ui.weak("Enter runs, Esc closes");
        });
    if let Some(i) = chosen {
        let tab = list.tab;
        match list.items[i].clone() {
            Item::Action(a) => run_action(app, ctx, tab, a),
            Item::Lens(l) => {
                if let Some(command) = l.command {
                    run_command(app, ctx, tab, l.server, command);
                }
            }
        }
    } else if !close {
        state(app, ctx).actions = Some(list);
    }
}

fn run_action(app: &mut App, ctx: &egui::Context, tab: u64, action: CodeAction) {
    ask(app, ctx, tab, Query::RunCodeAction(action), Pending::Run);
}

fn run_command(app: &mut App, ctx: &egui::Context, tab: u64, server: u64, command: LspCommand) {
    ask(
        app,
        ctx,
        tab,
        Query::ExecuteCommand { server, command },
        Pending::Run,
    );
}

fn rename_box(app: &mut App, ctx: &egui::Context) {
    let Some(mut b) = app
        .lsp
        .native
        .as_mut()
        .and_then(|n| n.features.rename.take())
    else {
        return;
    };
    let mut go = false;
    let mut close = false;
    egui::Window::new("Rename Symbol")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
        .show(ctx, |ui| {
            ui.label("New name:");
            let r = ui.add(
                egui::TextEdit::singleline(&mut b.name)
                    .desired_width(crate::narrow::field(ui.ctx(), 320.0)),
            );
            if b.focus {
                r.request_focus();
                b.focus = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
            ui.horizontal(|ui| {
                if ui.button("Rename").clicked() {
                    go = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        });
    if go && !b.name.trim().is_empty() {
        if let Some(i) = tab_index(app, b.tab) {
            let pos = to_lsp(&app.tabs[i].doc, b.pos);
            ask(
                app,
                ctx,
                b.tab,
                Query::Rename {
                    pos,
                    new_name: b.name.trim().to_string(),
                },
                Pending::Rename,
            );
        }
    } else if !close && !go {
        state(app, ctx).rename = Some(b);
    }
}

/// The code lenses last shown for a tab, for Code Actions.
pub fn lenses_of(app: &App, tab: u64) -> Vec<CodeLens> {
    app.lsp
        .native
        .as_ref()
        .and_then(|n| n.lenses.get(&tab).cloned())
        .unwrap_or_default()
}

/// Code Actions: also offers the caret line's lenses.
pub fn code_actions_with_lenses(app: &mut App, ctx: &egui::Context) {
    let Some((index, tab)) = running_tab(app, ctx) else {
        return;
    };
    let doc = &app.tabs[index].doc;
    let range = Range {
        start: to_lsp(doc, doc.sel.start()),
        end: to_lsp(doc, doc.sel.end()),
    };
    let lenses = lenses_of(app, tab);
    ask(
        app,
        ctx,
        tab,
        Query::CodeActions {
            range,
            only: Vec::new(),
        },
        Pending::CodeActions {
            tab,
            lenses,
            run_first: false,
        },
    );
}

/// The edits a server asks for (`workspace/applyEdit`).
pub fn server_edit(app: &mut App, ctx: &egui::Context, label: Option<String>, edit: WorkspaceEdit) {
    if edit.is_empty() {
        return;
    }
    let files = apply_workspace_edit(app, &edit);
    if let Some(l) = label {
        app.notify(
            ctx,
            format!("{l} ({files} file{})", if files == 1 { "" } else { "s" }),
        );
    }
}

/// `window/showDocument`.
pub fn show_document(app: &mut App, path: PathBuf, selection: Option<Range>) {
    match selection {
        Some(r) => go_to(app, &path, r),
        None => match tab_with(app, &path) {
            Some(_) => {}
            None => app.open_path(&path),
        },
    }
}

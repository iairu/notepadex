//! The language-server features beyond completion, hover and diagnostics:
//! what the editor can ask ([`Query`]), what comes back ([`Answer`]) and
//! how both look on the wire.
//!
//! The set follows zedex's `project::lsp_command` (one command type per
//! request: references, rename, code actions, formatting, signature help,
//! document and workspace symbols, inlay hints, semantic tokens, document
//! highlights, folding and selection ranges, call and type hierarchy, code
//! lenses, document links, linked editing, document colours, declaration,
//! type definition and implementation). Like the rest of this crate the values are plain data:
//! positions are LSP positions and paths are file paths.

use crate::manager::{parse_locations, parse_pos, parse_range, pos_json, Location};
use crate::manager::{CompletionItem, Position, Range, TextEdit};
use crate::uri::{path_from_uri, path_to_uri};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A request about a document. Positions and ranges are in the document.
#[derive(Debug, Clone, PartialEq)]
pub enum Query {
    Definition(Position),
    Declaration(Position),
    TypeDefinition(Position),
    Implementation(Position),
    References {
        pos: Position,
        include_declaration: bool,
    },
    /// Other occurrences of the symbol under the caret.
    DocumentHighlight(Position),
    /// Whether the symbol here can be renamed, and its current name.
    PrepareRename(Position),
    Rename {
        pos: Position,
        new_name: String,
    },
    /// Quick fixes and refactors for `range`; `only` limits the kinds
    /// ("quickfix", "source.organizeImports"...).
    CodeActions {
        range: Range,
        only: Vec<String>,
    },
    /// Resolves (when needed) and runs an action returned before: its
    /// edit comes back as [`Answer::Edit`], its command runs on the server.
    RunCodeAction(CodeAction),
    /// Runs a server command (a code lens's, for example).
    ExecuteCommand {
        server: u64,
        command: LspCommand,
    },
    Format(FormatOptions),
    FormatRange {
        range: Range,
        options: FormatOptions,
    },
    /// Formatting after typing `ch` at `pos` (a `}` or `;`, say).
    FormatOnType {
        pos: Position,
        ch: char,
        options: FormatOptions,
    },
    SignatureHelp(Position),
    DocumentSymbols,
    WorkspaceSymbols(String),
    InlayHints(Range),
    SemanticTokens,
    FoldingRanges,
    /// Ranges around `pos`, innermost first (expand selection).
    SelectionRanges(Position),
    /// The function (or with `types` the type) here, as the root of a
    /// call or type hierarchy.
    PrepareHierarchy {
        pos: Position,
        types: bool,
    },
    /// One level below `item`: its callers, its callees, the types above
    /// or below it.
    Hierarchy {
        item: Box<HierarchyItem>,
        way: Way,
    },
    CodeLenses,
    DocumentLinks,
    /// Ranges that are edited together with the one here (the two names of
    /// an HTML element).
    LinkedEditing(Position),
    /// The colours written in the document.
    DocumentColors,
    /// How `color` can be written in place of `range`.
    ColorPresentations {
        range: Range,
        color: [f32; 4],
        server: u64,
    },
    /// What a completion item left out: its documentation and the edits
    /// elsewhere in the document (a missing import).
    ResolveCompletion(Box<CompletionItem>),
}

/// Which way a hierarchy goes from an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Way {
    Callers,
    Callees,
    Supertypes,
    Subtypes,
}

impl Way {
    pub fn is_types(self) -> bool {
        matches!(self, Way::Supertypes | Way::Subtypes)
    }

    fn method(self) -> &'static str {
        match self {
            Way::Callers => "callHierarchy/incomingCalls",
            Way::Callees => "callHierarchy/outgoingCalls",
            Way::Supertypes => "typeHierarchy/supertypes",
            Way::Subtypes => "typeHierarchy/subtypes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    pub tab_size: u32,
    pub insert_spaces: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        FormatOptions {
            tab_size: 4,
            insert_spaces: true,
        }
    }
}

/// What came back for a [`Query`].
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Locations(Vec<Location>),
    Highlights(Vec<Highlight>),
    /// The range of the name and the name, `None` when it cannot be
    /// renamed.
    PrepareRename(Option<(Range, String)>),
    /// Edits to apply (rename, code action, formatting of a document).
    Edit(WorkspaceEdit),
    CodeActions(Vec<CodeAction>),
    /// Formatting edits for the document the query was about.
    TextEdits(Vec<TextEdit>),
    SignatureHelp(Option<SignatureHelp>),
    Symbols(Vec<Symbol>),
    InlayHints(Vec<InlayHint>),
    SemanticTokens(Vec<SemanticToken>),
    FoldingRanges(Vec<FoldingRange>),
    SelectionRanges(Vec<Range>),
    Hierarchy(Vec<HierarchyItem>),
    CodeLenses(Vec<CodeLens>),
    Links(Vec<DocumentLink>),
    LinkedRanges(Vec<Range>),
    Colors(Vec<ColorInfo>),
    ColorPresentations(Vec<ColorPresentation>),
    Completion(Box<CompletionItem>),
    /// A command ran; nothing to show.
    Done,
    /// No server of the document offers the feature.
    Unsupported,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkspaceEdit {
    pub changes: Vec<FileChange>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FileChange {
    Edit { path: PathBuf, edits: Vec<TextEdit> },
    Create { path: PathBuf },
    Rename { from: PathBuf, to: PathBuf },
    Delete { path: PathBuf },
}

impl WorkspaceEdit {
    pub fn is_empty(&self) -> bool {
        self.changes.iter().all(|c| match c {
            FileChange::Edit { edits, .. } => edits.is_empty(),
            _ => false,
        })
    }

    /// The edit as it is after `from` (a file or a folder) was renamed to
    /// `to`: a server that was told of the rename still names the old path.
    pub fn renamed(mut self, from: &Path, to: &Path) -> WorkspaceEdit {
        for c in &mut self.changes {
            if let FileChange::Edit { path, .. } = c {
                if let Ok(rest) = path.strip_prefix(from) {
                    *path = if rest.as_os_str().is_empty() {
                        to.to_path_buf()
                    } else {
                        to.join(rest)
                    };
                }
            }
        }
        self
    }

    /// Number of text edits over all files.
    pub fn edit_count(&self) -> usize {
        self.changes
            .iter()
            .map(|c| match c {
                FileChange::Edit { edits, .. } => edits.len(),
                _ => 1,
            })
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LspCommand {
    pub title: String,
    pub command: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeAction {
    pub title: String,
    pub kind: Option<String>,
    pub preferred: bool,
    /// Why it cannot be used now, when the server says so.
    pub disabled: Option<String>,
    pub edit: Option<WorkspaceEdit>,
    pub command: Option<LspCommand>,
    /// The server that offered it (actions go back to the same one).
    pub server: u64,
    /// The action as the server sent it, for `codeAction/resolve`.
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    pub label: String,
    pub documentation: Option<String>,
    /// Char ranges of the parameters inside `label`.
    pub parameters: Vec<(usize, usize)>,
    pub active_parameter: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SignatureHelp {
    pub signatures: Vec<Signature>,
    pub active_signature: usize,
}

impl SignatureHelp {
    /// The parameter to emphasise in the active signature.
    pub fn active_parameter(&self) -> Option<(usize, usize)> {
        let s = self.signatures.get(self.active_signature)?;
        s.parameters.get(s.active_parameter?).copied()
    }
}

/// A symbol of a document (an outline entry) or of the workspace.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub detail: Option<String>,
    /// LSP `SymbolKind` (5 class, 6 method, 12 function, 13 variable...).
    pub kind: u32,
    /// The file, for workspace symbols and hierarchy items; `None` means
    /// the document asked about.
    pub path: Option<PathBuf>,
    /// The whole symbol.
    pub range: Range,
    /// Its name.
    pub selection: Range,
    pub container: Option<String>,
    /// Nesting in the outline, 0 at the top.
    pub depth: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub range: Range,
    /// 1 text, 2 read, 3 write.
    pub kind: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlayHint {
    pub position: Position,
    pub label: String,
    /// 1 type, 2 parameter.
    pub kind: Option<u8>,
    pub padding_left: bool,
    pub padding_right: bool,
    pub tooltip: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SemanticToken {
    pub line: u32,
    /// UTF-16 column and length.
    pub start: u32,
    pub length: u32,
    /// The legend's name of its type ("function", "variable"...).
    pub token_type: String,
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FoldingRange {
    pub start_line: u32,
    pub end_line: u32,
    /// "comment", "imports" or "region".
    pub kind: Option<String>,
}

/// A function or type of a hierarchy.
#[derive(Debug, Clone, PartialEq)]
pub struct HierarchyItem {
    pub symbol: Symbol,
    /// Where the calls are: in this item for a caller, in the item it was
    /// asked for for a callee.
    pub from_ranges: Vec<Range>,
    /// The server that knows it (its own hierarchy is asked there).
    pub server: u64,
    /// The item as the server sent it.
    pub raw: Value,
}

/// A colour written in the document, as red, green, blue and alpha from 0
/// to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorInfo {
    pub range: Range,
    pub color: [f32; 4],
    pub server: u64,
}

/// A way to write a colour (`#ff0000`, `rgb(255, 0, 0)`).
#[derive(Debug, Clone, PartialEq)]
pub struct ColorPresentation {
    pub label: String,
    pub edits: Vec<TextEdit>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeLens {
    pub range: Range,
    pub command: Option<LspCommand>,
    pub server: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentLink {
    pub range: Range,
    pub target: Option<String>,
}

impl Query {
    /// The server capability that must be present for the query.
    pub fn capability(&self) -> &'static str {
        match self {
            Query::Definition(_) => "definitionProvider",
            Query::Declaration(_) => "declarationProvider",
            Query::TypeDefinition(_) => "typeDefinitionProvider",
            Query::Implementation(_) => "implementationProvider",
            Query::References { .. } => "referencesProvider",
            Query::DocumentHighlight(_) => "documentHighlightProvider",
            Query::PrepareRename(_) | Query::Rename { .. } => "renameProvider",
            Query::CodeActions { .. } | Query::RunCodeAction(_) => "codeActionProvider",
            Query::ExecuteCommand { .. } => "executeCommandProvider",
            Query::Format(_) => "documentFormattingProvider",
            Query::FormatRange { .. } => "documentRangeFormattingProvider",
            Query::FormatOnType { .. } => "documentOnTypeFormattingProvider",
            Query::SignatureHelp(_) => "signatureHelpProvider",
            Query::DocumentSymbols => "documentSymbolProvider",
            Query::WorkspaceSymbols(_) => "workspaceSymbolProvider",
            Query::InlayHints(_) => "inlayHintProvider",
            Query::SemanticTokens => "semanticTokensProvider",
            Query::FoldingRanges => "foldingRangeProvider",
            Query::SelectionRanges(_) => "selectionRangeProvider",
            Query::PrepareHierarchy { types: false, .. } => "callHierarchyProvider",
            Query::PrepareHierarchy { types: true, .. } => "typeHierarchyProvider",
            Query::Hierarchy { way, .. } if way.is_types() => "typeHierarchyProvider",
            Query::Hierarchy { .. } => "callHierarchyProvider",
            Query::CodeLenses => "codeLensProvider",
            Query::DocumentLinks => "documentLinkProvider",
            Query::LinkedEditing(_) => "linkedEditingRangeProvider",
            Query::DocumentColors | Query::ColorPresentations { .. } => "colorProvider",
            Query::ResolveCompletion(_) => "completionProvider",
        }
    }

    /// The server that has to answer, for a query about something it sent.
    pub fn server(&self) -> Option<u64> {
        match self {
            Query::RunCodeAction(a) => Some(a.server),
            Query::ExecuteCommand { server, .. } | Query::ColorPresentations { server, .. } => {
                Some(*server)
            }
            Query::Hierarchy { item, .. } => Some(item.server),
            Query::ResolveCompletion(item) => Some(item.server),
            _ => None,
        }
    }

    /// Method and parameters of the (first) request for the document
    /// `uri`; `None` for queries the worker handles itself.
    pub fn request(&self, uri: &str) -> Option<(&'static str, Value)> {
        let doc = json!({"uri": uri});
        let at = |p: &Position| json!({"textDocument": doc, "position": pos_json(*p)});
        let fmt = |o: &FormatOptions| {
            json!({"tabSize": o.tab_size, "insertSpaces": o.insert_spaces,
                   "trimTrailingWhitespace": true, "insertFinalNewline": false})
        };
        Some(match self {
            Query::Definition(p) => ("textDocument/definition", at(p)),
            Query::Declaration(p) => ("textDocument/declaration", at(p)),
            Query::TypeDefinition(p) => ("textDocument/typeDefinition", at(p)),
            Query::Implementation(p) => ("textDocument/implementation", at(p)),
            Query::References {
                pos,
                include_declaration,
            } => {
                let mut v = at(pos);
                v["context"] = json!({"includeDeclaration": include_declaration});
                ("textDocument/references", v)
            }
            Query::DocumentHighlight(p) => ("textDocument/documentHighlight", at(p)),
            Query::PrepareRename(p) => ("textDocument/prepareRename", at(p)),
            Query::Rename { pos, new_name } => {
                let mut v = at(pos);
                v["newName"] = json!(new_name);
                ("textDocument/rename", v)
            }
            Query::CodeActions { range, only } => {
                let mut context = json!({"diagnostics": [], "triggerKind": 1});
                if !only.is_empty() {
                    context["only"] = json!(only);
                }
                (
                    "textDocument/codeAction",
                    json!({"textDocument": doc, "range": range_json(range), "context": context}),
                )
            }
            Query::RunCodeAction(_) | Query::ExecuteCommand { .. } => return None,
            Query::Format(o) => (
                "textDocument/formatting",
                json!({"textDocument": doc, "options": fmt(o)}),
            ),
            Query::FormatRange { range, options } => (
                "textDocument/rangeFormatting",
                json!({"textDocument": doc, "range": range_json(range), "options": fmt(options)}),
            ),
            Query::FormatOnType { pos, ch, options } => {
                let mut v = at(pos);
                v["ch"] = json!(ch.to_string());
                v["options"] = fmt(options);
                ("textDocument/onTypeFormatting", v)
            }
            Query::SignatureHelp(p) => {
                let mut v = at(p);
                v["context"] = json!({"triggerKind": 1, "isRetrigger": false});
                ("textDocument/signatureHelp", v)
            }
            Query::DocumentSymbols => ("textDocument/documentSymbol", json!({"textDocument": doc})),
            Query::WorkspaceSymbols(q) => ("workspace/symbol", json!({"query": q})),
            Query::InlayHints(r) => (
                "textDocument/inlayHint",
                json!({"textDocument": doc, "range": range_json(r)}),
            ),
            Query::SemanticTokens => (
                "textDocument/semanticTokens/full",
                json!({"textDocument": doc}),
            ),
            Query::FoldingRanges => ("textDocument/foldingRange", json!({"textDocument": doc})),
            Query::SelectionRanges(p) => (
                "textDocument/selectionRange",
                json!({"textDocument": doc, "positions": [pos_json(*p)]}),
            ),
            Query::PrepareHierarchy { pos, types: false } => {
                ("textDocument/prepareCallHierarchy", at(pos))
            }
            Query::PrepareHierarchy { pos, types: true } => {
                ("textDocument/prepareTypeHierarchy", at(pos))
            }
            Query::Hierarchy { item, way } => (way.method(), json!({"item": item.raw})),
            Query::CodeLenses => ("textDocument/codeLens", json!({"textDocument": doc})),
            Query::DocumentLinks => ("textDocument/documentLink", json!({"textDocument": doc})),
            Query::LinkedEditing(p) => ("textDocument/linkedEditingRange", at(p)),
            Query::DocumentColors => ("textDocument/documentColor", json!({"textDocument": doc})),
            Query::ColorPresentations {
                range,
                color: [r, g, b, a],
                ..
            } => (
                "textDocument/colorPresentation",
                json!({"textDocument": doc, "range": range_json(range),
                       "color": {"red": r, "green": g, "blue": b, "alpha": a}}),
            ),
            Query::ResolveCompletion(item) => ("completionItem/resolve", item.raw.clone()),
        })
    }

    /// Turns the server's result into an answer. `server` is the
    /// connection that answered; `legend` its semantic token legend.
    pub fn answer(&self, v: &Value, server: u64, legend: &Legend) -> Answer {
        match self {
            Query::Definition(_)
            | Query::Declaration(_)
            | Query::TypeDefinition(_)
            | Query::Implementation(_)
            | Query::References { .. } => Answer::Locations(parse_locations(v)),
            Query::DocumentHighlight(_) => Answer::Highlights(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|h| Highlight {
                        range: parse_range(&h["range"]),
                        kind: h["kind"].as_u64().unwrap_or(1) as u8,
                    })
                    .collect(),
            ),
            Query::PrepareRename(_) => Answer::PrepareRename(parse_prepare_rename(v)),
            Query::Rename { .. } => Answer::Edit(parse_workspace_edit(v)),
            Query::CodeActions { .. } => Answer::CodeActions(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|a| parse_code_action(a, server))
                    .collect(),
            ),
            Query::Format(_) | Query::FormatRange { .. } | Query::FormatOnType { .. } => {
                Answer::TextEdits(parse_text_edits(v))
            }
            Query::SignatureHelp(_) => Answer::SignatureHelp(parse_signature_help(v)),
            Query::DocumentSymbols | Query::WorkspaceSymbols(_) => {
                Answer::Symbols(parse_symbols(v))
            }
            Query::InlayHints(_) => Answer::InlayHints(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(parse_inlay_hint)
                    .collect(),
            ),
            Query::SemanticTokens => Answer::SemanticTokens(decode_tokens(&v["data"], legend)),
            Query::FoldingRanges => Answer::FoldingRanges(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| FoldingRange {
                        start_line: f["startLine"].as_u64().unwrap_or(0) as u32,
                        end_line: f["endLine"].as_u64().unwrap_or(0) as u32,
                        kind: f["kind"].as_str().map(str::to_owned),
                    })
                    .collect(),
            ),
            Query::SelectionRanges(_) => {
                let mut out = Vec::new();
                let mut r = v.get(0);
                while let Some(x) = r.filter(|x| x.is_object()) {
                    out.push(parse_range(&x["range"]));
                    r = x.get("parent");
                }
                Answer::SelectionRanges(out)
            }
            Query::CodeLenses => Answer::CodeLenses(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| CodeLens {
                        range: parse_range(&l["range"]),
                        command: parse_command(&l["command"]),
                        server,
                    })
                    .collect(),
            ),
            Query::DocumentLinks => Answer::Links(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| DocumentLink {
                        range: parse_range(&l["range"]),
                        target: l["target"].as_str().map(str::to_owned),
                    })
                    .collect(),
            ),
            Query::PrepareHierarchy { .. } => Answer::Hierarchy(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| parse_hierarchy_item(i, &Value::Null, server))
                    .collect(),
            ),
            Query::Hierarchy { item, way } => Answer::Hierarchy(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| match way {
                        Way::Callers => parse_hierarchy_item(&c["from"], &c["fromRanges"], server),
                        Way::Callees => parse_hierarchy_item(&c["to"], &c["fromRanges"], server),
                        _ => parse_hierarchy_item(c, &Value::Null, server),
                    })
                    .map(|mut below| {
                        // vtsls marks only the root as its own, and fails
                        // on items without the mark
                        if below.raw["data"].is_null() && !item.raw["data"].is_null() {
                            below.raw["data"] = item.raw["data"].clone();
                        }
                        below
                    })
                    .collect(),
            ),
            Query::LinkedEditing(_) => Answer::LinkedRanges(
                v["ranges"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(parse_range)
                    .collect(),
            ),
            Query::DocumentColors => Answer::Colors(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let part =
                            |k: &str, d: f64| c["color"][k].as_f64().unwrap_or(d).clamp(0.0, 1.0);
                        ColorInfo {
                            range: parse_range(&c["range"]),
                            color: [
                                part("red", 0.0) as f32,
                                part("green", 0.0) as f32,
                                part("blue", 0.0) as f32,
                                part("alpha", 1.0) as f32,
                            ],
                            server,
                        }
                    })
                    .collect(),
            ),
            Query::ColorPresentations { range, .. } => Answer::ColorPresentations(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| {
                        let label = p["label"].as_str().unwrap_or_default().to_string();
                        // without an edit the label itself is written
                        let mut edits = match p.get("textEdit").filter(|e| e.is_object()) {
                            Some(e) => parse_text_edits(&json!([e])),
                            None => vec![TextEdit {
                                range: *range,
                                new_text: label.clone(),
                            }],
                        };
                        edits.extend(parse_text_edits(&p["additionalTextEdits"]));
                        ColorPresentation { label, edits }
                    })
                    .collect(),
            ),
            Query::ResolveCompletion(_) => {
                Answer::Completion(Box::new(crate::manager::parse_completion(v, server)))
            }
            // commands are answered by the worker
            Query::RunCodeAction(_) | Query::ExecuteCommand { .. } => Answer::Done,
        }
    }
}

pub fn range_json(r: &Range) -> Value {
    json!({"start": pos_json(r.start), "end": pos_json(r.end)})
}

/// `MarkupContent`, `MarkedString` or a list of them, as plain text.
pub fn markup_text(v: &Value) -> Option<String> {
    let t = crate::manager::markup_to_text(v);
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

pub fn parse_text_edits(v: &Value) -> Vec<TextEdit> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|e| TextEdit {
            range: parse_range(&e["range"]),
            new_text: e["newText"].as_str().unwrap_or_default().to_string(),
        })
        .collect()
}

pub fn parse_workspace_edit(v: &Value) -> WorkspaceEdit {
    let mut changes = Vec::new();
    if let Some(dc) = v.get("documentChanges").and_then(Value::as_array) {
        for c in dc {
            let path = |k: &str| c[k].as_str().and_then(path_from_uri);
            match c["kind"].as_str() {
                Some("create") => {
                    changes.extend(path("uri").map(|path| FileChange::Create { path }))
                }
                Some("delete") => {
                    changes.extend(path("uri").map(|path| FileChange::Delete { path }))
                }
                Some("rename") => {
                    if let (Some(from), Some(to)) = (path("oldUri"), path("newUri")) {
                        changes.push(FileChange::Rename { from, to });
                    }
                }
                _ => {
                    if let Some(path) = c["textDocument"]["uri"].as_str().and_then(path_from_uri) {
                        changes.push(FileChange::Edit {
                            path,
                            edits: parse_text_edits(&c["edits"]),
                        });
                    }
                }
            }
        }
    } else if let Some(map) = v.get("changes").and_then(Value::as_object) {
        let mut files: Vec<_> = map.iter().collect();
        files.sort_by(|a, b| a.0.cmp(b.0));
        for (uri, edits) in files {
            if let Some(path) = path_from_uri(uri) {
                changes.push(FileChange::Edit {
                    path,
                    edits: parse_text_edits(edits),
                });
            }
        }
    }
    WorkspaceEdit { changes }
}

pub fn parse_command(v: &Value) -> Option<LspCommand> {
    Some(LspCommand {
        title: v["title"].as_str().unwrap_or_default().to_string(),
        command: v.get("command")?.as_str()?.to_string(),
        arguments: v.get("arguments").cloned().unwrap_or(Value::Null),
    })
}

pub fn parse_code_action(a: &Value, server: u64) -> CodeAction {
    // a bare Command is an action that only runs a command
    if a["command"].is_string() {
        return CodeAction {
            title: a["title"].as_str().unwrap_or_default().to_string(),
            kind: None,
            preferred: false,
            disabled: None,
            edit: None,
            command: parse_command(a),
            server,
            raw: a.clone(),
        };
    }
    CodeAction {
        title: a["title"].as_str().unwrap_or_default().to_string(),
        kind: a["kind"].as_str().map(str::to_owned),
        preferred: a["isPreferred"].as_bool().unwrap_or(false),
        disabled: a["disabled"]["reason"].as_str().map(str::to_owned),
        edit: a
            .get("edit")
            .filter(|e| e.is_object())
            .map(parse_workspace_edit),
        command: parse_command(&a["command"]),
        server,
        raw: a.clone(),
    }
}

fn parse_prepare_rename(v: &Value) -> Option<(Range, String)> {
    if v.is_null() {
        return None;
    }
    if v.get("defaultBehavior").is_some() {
        return Some((Range::default(), String::new()));
    }
    if let Some(r) = v.get("range") {
        let name = v["placeholder"].as_str().unwrap_or_default().to_string();
        return Some((parse_range(r), name));
    }
    v.get("start").map(|_| (parse_range(v), String::new()))
}

/// Char range of `needle` in `hay`, or of hay's UTF-16 offsets `[a, b]`.
fn label_range(label: &str, p: &Value) -> Option<(usize, usize)> {
    match &p["label"] {
        Value::String(s) => {
            let at = label.find(s.as_str())?;
            let start = label[..at].chars().count();
            Some((start, start + s.chars().count()))
        }
        Value::Array(a) if a.len() == 2 => {
            let a0 = a[0].as_u64()? as u32;
            let a1 = a[1].as_u64()? as u32;
            Some((
                crate::position::from_lsp_col(label, a0, false),
                crate::position::from_lsp_col(label, a1, false),
            ))
        }
        _ => None,
    }
}

fn parse_signature_help(v: &Value) -> Option<SignatureHelp> {
    let sigs = v.get("signatures")?.as_array()?;
    if sigs.is_empty() {
        return None;
    }
    let outer_param = v["activeParameter"].as_u64().map(|n| n as usize);
    let signatures = sigs
        .iter()
        .map(|s| {
            let label = s["label"].as_str().unwrap_or_default().to_string();
            let parameters = s["parameters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| label_range(&label, p))
                .collect();
            Signature {
                documentation: markup_text(&s["documentation"]),
                active_parameter: s["activeParameter"]
                    .as_u64()
                    .map(|n| n as usize)
                    .or(outer_param),
                parameters,
                label,
            }
        })
        .collect::<Vec<_>>();
    let active = (v["activeSignature"].as_u64().unwrap_or(0) as usize).min(signatures.len() - 1);
    Some(SignatureHelp {
        signatures,
        active_signature: active,
    })
}

/// `DocumentSymbol[]` (a tree, flattened depth first) or
/// `SymbolInformation[]` / `WorkspaceSymbol[]`.
pub fn parse_symbols(v: &Value) -> Vec<Symbol> {
    fn tree(v: &Value, depth: u32, parent: Option<&str>, out: &mut Vec<Symbol>) {
        for s in v.as_array().into_iter().flatten() {
            let name = s["name"].as_str().unwrap_or_default().to_string();
            if let Some(loc) = s.get("location") {
                // SymbolInformation / WorkspaceSymbol
                let uri = loc["uri"].as_str().unwrap_or_default();
                let range = loc.get("range").map(parse_range).unwrap_or_default();
                out.push(Symbol {
                    detail: None,
                    kind: s["kind"].as_u64().unwrap_or(13) as u32,
                    path: path_from_uri(uri),
                    range,
                    selection: range,
                    container: s["containerName"].as_str().map(str::to_owned),
                    depth: 0,
                    name,
                });
                continue;
            }
            let range = parse_range(&s["range"]);
            out.push(Symbol {
                detail: s["detail"].as_str().map(str::to_owned),
                kind: s["kind"].as_u64().unwrap_or(13) as u32,
                path: None,
                range,
                selection: s.get("selectionRange").map(parse_range).unwrap_or(range),
                container: parent.map(str::to_owned),
                depth,
                name: name.clone(),
            });
            tree(&s["children"], depth + 1, Some(&name), out);
        }
    }
    let mut out = Vec::new();
    tree(v, 0, None, &mut out);
    out
}

/// A `CallHierarchyItem` / `TypeHierarchyItem`.
pub fn parse_item(v: &Value) -> Symbol {
    let range = parse_range(&v["range"]);
    Symbol {
        name: v["name"].as_str().unwrap_or_default().to_string(),
        detail: v["detail"].as_str().map(str::to_owned),
        kind: v["kind"].as_u64().unwrap_or(12) as u32,
        path: v["uri"].as_str().and_then(path_from_uri),
        range,
        selection: v.get("selectionRange").map(parse_range).unwrap_or(range),
        container: None,
        depth: 0,
    }
}

fn parse_hierarchy_item(v: &Value, from_ranges: &Value, server: u64) -> HierarchyItem {
    HierarchyItem {
        symbol: parse_item(v),
        from_ranges: from_ranges
            .as_array()
            .into_iter()
            .flatten()
            .map(parse_range)
            .collect(),
        server,
        raw: v.clone(),
    }
}

/// Whether the server wants to hear of a rename of `path` for file
/// operation `operation` (`willRename`, `didRename`).
pub fn wants_file_operation(caps: &Value, operation: &str, path: &Path, folder: bool) -> bool {
    let filters = &caps["workspace"]["fileOperations"][operation]["filters"];
    filters.as_array().into_iter().flatten().any(|f| {
        if f["scheme"].as_str().is_some_and(|s| s != "file") {
            return false;
        }
        let pattern = &f["pattern"];
        let kind_fits = match pattern["matches"].as_str() {
            Some("file") => !folder,
            Some("folder") => folder,
            _ => true,
        };
        let Some(glob) = pattern["glob"].as_str().filter(|_| kind_fits) else {
            return false;
        };
        globset::GlobBuilder::new(glob)
            .literal_separator(true)
            .case_insensitive(pattern["options"]["ignoreCase"].as_bool() == Some(true))
            .build()
            .is_ok_and(|g| g.compile_matcher().is_match(path))
    })
}

fn parse_inlay_hint(h: &Value) -> InlayHint {
    let label = match &h["label"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["value"].as_str())
            .collect::<String>(),
        _ => String::new(),
    };
    InlayHint {
        position: parse_pos(&h["position"]),
        label,
        kind: h["kind"].as_u64().map(|k| k as u8),
        padding_left: h["paddingLeft"].as_bool().unwrap_or(false),
        padding_right: h["paddingRight"].as_bool().unwrap_or(false),
        tooltip: markup_text(&h["tooltip"]),
    }
}

/// A server's semantic token legend.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Legend {
    pub types: Vec<String>,
    pub modifiers: Vec<String>,
}

impl Legend {
    pub fn from_capabilities(caps: &Value) -> Legend {
        let l = &caps["semanticTokensProvider"]["legend"];
        let names = |k: &str| {
            l[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        };
        Legend {
            types: names("tokenTypes"),
            modifiers: names("tokenModifiers"),
        }
    }
}

/// The relative five-number encoding of semantic tokens, made absolute.
pub fn decode_tokens(data: &Value, legend: &Legend) -> Vec<SemanticToken> {
    let nums: Vec<u32> = data
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| n.as_u64().unwrap_or(0) as u32)
        .collect();
    let mut out = Vec::with_capacity(nums.len() / 5);
    let (mut line, mut start) = (0u32, 0u32);
    for t in nums.as_chunks::<5>().0 {
        if t[0] > 0 {
            line += t[0];
            start = t[1];
        } else {
            start += t[1];
        }
        let modifiers = (0..32)
            .filter(|b| t[4] & (1 << b) != 0)
            .filter_map(|b| legend.modifiers.get(b).cloned())
            .collect();
        out.push(SemanticToken {
            line,
            start,
            length: t[2],
            token_type: legend.types.get(t[3] as usize).cloned().unwrap_or_default(),
            modifiers,
        });
    }
    out
}

/// Whether `caps[key]` offers the feature (`true` or an options object).
pub fn supports(caps: &Value, key: &str) -> bool {
    match caps.get(key) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(_) => true,
    }
}

/// Characters that should ask the server again while typing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Triggers {
    pub completion: Vec<char>,
    pub signature_help: Vec<char>,
    pub signature_retrigger: Vec<char>,
    pub format_on_type: Vec<char>,
    /// The capabilities offered (`"renameProvider"`...), by any server.
    pub provides: std::collections::BTreeSet<String>,
}

impl Triggers {
    pub fn offers(&self, capability: &str) -> bool {
        self.provides.contains(capability)
    }

    pub fn from_capabilities(caps: &Value) -> Triggers {
        let chars = |v: &Value| -> Vec<char> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str()?.chars().next())
                .collect()
        };
        let f = &caps["documentOnTypeFormattingProvider"];
        let mut format_on_type = chars(&f["moreTriggerCharacter"]);
        if let Some(c) = f["firstTriggerCharacter"]
            .as_str()
            .and_then(|s| s.chars().next())
        {
            format_on_type.insert(0, c);
        }
        Triggers {
            completion: chars(&caps["completionProvider"]["triggerCharacters"]),
            signature_help: chars(&caps["signatureHelpProvider"]["triggerCharacters"]),
            signature_retrigger: chars(&caps["signatureHelpProvider"]["retriggerCharacters"]),
            format_on_type,
            provides: caps
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, _)| supports(caps, k))
                .map(|(k, _)| k.clone())
                .collect(),
        }
    }

    /// Merged with another server's triggers.
    pub fn merge(&mut self, o: Triggers) {
        self.provides.extend(o.provides);
        for (a, b) in [
            (&mut self.completion, o.completion),
            (&mut self.signature_help, o.signature_help),
            (&mut self.signature_retrigger, o.signature_retrigger),
            (&mut self.format_on_type, o.format_on_type),
        ] {
            for c in b {
                if !a.contains(&c) {
                    a.push(c);
                }
            }
        }
    }
}

/// The client capabilities NotepadEX announces in `initialize`.
pub fn client_capabilities() -> Value {
    let symbol_kinds: Vec<u32> = (1..=26).collect();
    json!({
        "general": {"positionEncodings": ["utf-16"]},
        "textDocument": {
            "synchronization": {"didSave": true, "willSave": false, "dynamicRegistration": false},
            "completion": {
                "completionItem": {
                    "snippetSupport": true,
                    "documentationFormat": ["plaintext", "markdown"],
                    "deprecatedSupport": true,
                    "labelDetailsSupport": true,
                    "insertReplaceSupport": true,
                    "tagSupport": {"valueSet": [1]},
                    "resolveSupport": {"properties": [
                        "documentation", "detail", "additionalTextEdits",
                    ]},
                },
                "contextSupport": true,
            },
            "hover": {"contentFormat": ["plaintext", "markdown"]},
            "signatureHelp": {
                "signatureInformation": {
                    "documentationFormat": ["plaintext", "markdown"],
                    "parameterInformation": {"labelOffsetSupport": true},
                    "activeParameterSupport": true,
                },
                "contextSupport": true,
            },
            "definition": {"linkSupport": true},
            "declaration": {"linkSupport": true},
            "typeDefinition": {"linkSupport": true},
            "implementation": {"linkSupport": true},
            "references": {},
            "documentHighlight": {},
            "documentSymbol": {
                "hierarchicalDocumentSymbolSupport": true,
                "symbolKind": {"valueSet": symbol_kinds},
            },
            // Biome only offers these where the client lets it register them
            "codeAction": {
                "dynamicRegistration": true,
                "codeActionLiteralSupport": {"codeActionKind": {"valueSet": [
                    "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                    "refactor.rewrite", "source", "source.organizeImports", "source.fixAll",
                ]}},
                "isPreferredSupport": true,
                "disabledSupport": true,
                "dataSupport": true,
                "resolveSupport": {"properties": ["edit", "command"]},
            },
            "codeLens": {},
            "documentLink": {"tooltipSupport": false},
            "formatting": {"dynamicRegistration": true},
            "rangeFormatting": {"dynamicRegistration": true},
            "onTypeFormatting": {"dynamicRegistration": true},
            "rename": {"prepareSupport": true},
            "publishDiagnostics": {
                "relatedInformation": true, "versionSupport": false,
                "tagSupport": {"valueSet": [1, 2]},
                "codeDescriptionSupport": true, "dataSupport": true,
            },
            "diagnostic": {
                "relatedDocumentSupport": false, "relatedInformation": true,
                "tagSupport": {"valueSet": [1, 2]},
                "codeDescriptionSupport": true, "dataSupport": true,
            },
            "foldingRange": {"lineFoldingOnly": true},
            "selectionRange": {},
            "callHierarchy": {},
            "typeHierarchy": {},
            "linkedEditingRange": {"dynamicRegistration": true},
            "colorProvider": {"dynamicRegistration": true},
            "inlayHint": {},
            "semanticTokens": {
                "requests": {"full": true, "range": false},
                "tokenTypes": [
                    "namespace", "type", "class", "enum", "interface", "struct",
                    "typeParameter", "parameter", "variable", "property", "enumMember",
                    "event", "function", "method", "macro", "keyword", "modifier",
                    "comment", "string", "number", "regexp", "operator", "decorator",
                ],
                "tokenModifiers": [
                    "declaration", "definition", "readonly", "static", "deprecated",
                    "abstract", "async", "modification", "documentation", "defaultLibrary",
                ],
                "formats": ["relative"],
                "overlappingTokenSupport": false,
                "multilineTokenSupport": false,
            },
        },
        "workspace": {
            "applyEdit": true,
            "workspaceEdit": {
                "documentChanges": true,
                "resourceOperations": ["create", "rename", "delete"],
            },
            "configuration": true,
            "workspaceFolders": true,
            "didChangeConfiguration": {"dynamicRegistration": false},
            "symbol": {"symbolKind": {"valueSet": (1..=26).collect::<Vec<u32>>()}},
            "executeCommand": {},
            "inlayHint": {"refreshSupport": true},
            "semanticTokens": {"refreshSupport": true},
            "codeLens": {"refreshSupport": true},
            "diagnostics": {"refreshSupport": true},
            // rust-analyzer looks for it under this name
            "diagnostic": {"refreshSupport": true},
            "fileOperations": {"willRename": true, "didRename": true},
        },
        // rust-analyzer says when it has loaded a project
        "experimental": {"serverStatusNotification": true},
        "window": {
            "workDoneProgress": true,
            "showDocument": {"support": true},
            "showMessage": {"messageActionItem": {"additionalPropertiesSupport": true}},
        },
    })
}

/// The `textDocument` parameter of a document, for requests made from a
/// hierarchy item or code action.
pub fn text_document(path: &std::path::Path) -> Value {
    json!({"uri": path_to_uri(path)})
}

/// Human name of a `SymbolKind`.
pub fn symbol_kind_name(kind: u32) -> &'static str {
    match kind {
        1 => "file",
        2 => "module",
        3 => "namespace",
        4 => "package",
        5 => "class",
        6 => "method",
        7 => "property",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "function",
        13 => "variable",
        14 => "constant",
        15 => "string",
        16 => "number",
        17 => "boolean",
        18 => "array",
        19 => "object",
        20 => "key",
        21 => "null",
        22 => "enum member",
        23 => "struct",
        24 => "event",
        25 => "operator",
        26 => "type parameter",
        _ => "symbol",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l0: u32, c0: u32, l1: u32, c1: u32) -> Value {
        json!({"start": {"line": l0, "character": c0}, "end": {"line": l1, "character": c1}})
    }

    #[test]
    fn workspace_edits() {
        let e = parse_workspace_edit(&json!({"changes": {
            "file:///b.rs": [{"range": r(0, 0, 0, 1), "newText": "x"}],
            "file:///a.rs": [],
        }}));
        assert_eq!(e.changes.len(), 2);
        assert!(matches!(&e.changes[0], FileChange::Edit { path, .. } if path.ends_with("a.rs")));
        assert_eq!(e.edit_count(), 1);
        let e = parse_workspace_edit(&json!({"documentChanges": [
            {"textDocument": {"uri": "file:///a.rs", "version": 1},
             "edits": [{"range": r(1, 0, 1, 2), "newText": "yy"}]},
            {"kind": "rename", "oldUri": "file:///a.rs", "newUri": "file:///c.rs"},
        ]}));
        assert!(matches!(&e.changes[1], FileChange::Rename { to, .. } if to.ends_with("c.rs")));
    }

    #[test]
    fn signatures() {
        let s = parse_signature_help(&json!({
            "signatures": [{"label": "fn f(a: i32, b: &str)",
                            "parameters": [{"label": "a: i32"}, {"label": [13, 20]}]}],
            "activeSignature": 0, "activeParameter": 1,
        }))
        .unwrap();
        assert_eq!(s.active_parameter(), Some((13, 20)));
        assert_eq!(s.signatures[0].parameters[0], (5, 11));
        assert!(parse_signature_help(&json!({"signatures": []})).is_none());
    }

    #[test]
    fn symbols() {
        let tree = parse_symbols(&json!([
            {"name": "S", "kind": 23, "range": r(0, 0, 5, 1), "selectionRange": r(0, 7, 0, 8),
             "children": [{"name": "f", "kind": 6, "range": r(1, 4, 2, 5),
                           "selectionRange": r(1, 7, 1, 8)}]},
        ]));
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[1].depth, 1);
        assert_eq!(tree[1].container.as_deref(), Some("S"));
        let flat = parse_symbols(&json!([
            {"name": "g", "kind": 12, "location": {"uri": "file:///x.c", "range": r(3, 0, 4, 0)},
             "containerName": "x"},
        ]));
        assert_eq!(flat[0].path.as_deref(), Some(std::path::Path::new("/x.c")));
    }

    #[test]
    fn tokens() {
        let legend = Legend {
            types: vec!["function".into(), "variable".into()],
            modifiers: vec!["declaration".into(), "readonly".into()],
        };
        let t = decode_tokens(
            &json!([1, 2, 3, 0, 1, 0, 5, 1, 1, 2, 2, 0, 4, 0, 0]),
            &legend,
        );
        assert_eq!(t.len(), 3);
        assert_eq!(
            (t[0].line, t[0].start, &*t[0].token_type),
            (1, 2, "function")
        );
        assert_eq!(t[0].modifiers, ["declaration"]);
        assert_eq!(
            (t[1].line, t[1].start, &*t[1].token_type),
            (1, 7, "variable")
        );
        assert_eq!(t[1].modifiers, ["readonly"]);
        assert_eq!((t[2].line, t[2].start), (3, 0));
    }

    #[test]
    fn code_actions() {
        let a = parse_code_action(
            &json!({"title": "Fix", "kind": "quickfix", "isPreferred": true,
                    "edit": {"changes": {"file:///a": []}}}),
            3,
        );
        assert!(a.preferred && a.edit.is_some() && a.server == 3);
        let c = parse_code_action(
            &json!({"title": "Run", "command": "x.run", "arguments": [1]}),
            1,
        );
        assert_eq!(c.command.unwrap().command, "x.run");
    }

    #[test]
    fn hierarchy_items_keep_what_the_server_sent() {
        let item = json!({"name": "f", "kind": 12, "uri": "file:///a.rs", "data": {"id": 7},
                          "range": r(0, 0, 3, 1), "selectionRange": r(0, 3, 0, 4)});
        let root = Query::PrepareHierarchy {
            pos: Position::default(),
            types: false,
        };
        let Answer::Hierarchy(roots) = root.answer(&json!([item]), 4, &Legend::default()) else {
            panic!()
        };
        let q = Query::Hierarchy {
            item: Box::new(roots[0].clone()),
            way: Way::Callers,
        };
        assert_eq!(q.server(), Some(4));
        let (method, params) = q.request("").unwrap();
        assert_eq!(method, "callHierarchy/incomingCalls");
        assert_eq!(params["item"]["data"]["id"], 7);
        let Answer::Hierarchy(callers) = q.answer(
            &json!([{"from": item, "fromRanges": [r(2, 0, 2, 1)]}]),
            4,
            &Legend::default(),
        ) else {
            panic!()
        };
        assert_eq!(callers[0].from_ranges[0].start.line, 2);
        let mut bare = item.clone();
        bare.as_object_mut().unwrap().remove("data");
        let Answer::Hierarchy(callers) = q.answer(&json!([{"from": bare}]), 4, &Legend::default())
        else {
            panic!()
        };
        assert_eq!(callers[0].raw["data"]["id"], 7, "the parent's");
    }

    #[test]
    fn colors() {
        let q = Query::ColorPresentations {
            range: Range::default(),
            color: [1.0, 0.0, 0.0, 1.0],
            server: 1,
        };
        let a = q.answer(
            &json!([{"label": "red"},
                    {"label": "#f00", "textEdit": {"range": r(1, 0, 1, 3), "newText": "#f00"}}]),
            1,
            &Legend::default(),
        );
        let Answer::ColorPresentations(p) = a else {
            panic!()
        };
        assert_eq!(p[0].edits[0].new_text, "red");
        assert_eq!(p[1].edits[0].range.start.line, 1);
    }

    #[test]
    fn file_operations() {
        let caps = json!({"workspace": {"fileOperations": {"willRename": {"filters": [
            {"scheme": "file", "pattern": {"glob": "**/*.{ts,js}", "matches": "file"}},
            {"pattern": {"glob": "**", "matches": "folder"}},
        ]}}}});
        let wants =
            |p: &str, folder| wants_file_operation(&caps, "willRename", Path::new(p), folder);
        assert!(wants("/p/src/a.ts", false));
        assert!(!wants("/p/src/a.rs", false));
        assert!(wants("/p/src", true));
        assert!(!wants_file_operation(
            &caps,
            "didRename",
            Path::new("/p/a.ts"),
            false
        ));

        let edit = |p: &str| WorkspaceEdit {
            changes: vec![FileChange::Edit {
                path: p.into(),
                edits: vec![],
            }],
        };
        let (from, to) = (Path::new("/p/old"), Path::new("/p/new"));
        assert_eq!(edit("/p/old/a.ts").renamed(from, to), edit("/p/new/a.ts"));
        assert_eq!(edit("/p/old").renamed(from, to), edit("/p/new"));
        assert_eq!(edit("/p/older").renamed(from, to), edit("/p/older"));
    }

    #[test]
    fn prepare_rename() {
        assert_eq!(parse_prepare_rename(&Value::Null), None);
        let (_, name) =
            parse_prepare_rename(&json!({"range": r(0, 1, 0, 4), "placeholder": "foo"})).unwrap();
        assert_eq!(name, "foo");
        assert!(parse_prepare_rename(&r(0, 1, 0, 4)).is_some());
    }

    #[test]
    fn triggers() {
        let t = Triggers::from_capabilities(&json!({
            "completionProvider": {"triggerCharacters": [".", ":"]},
            "signatureHelpProvider": {"triggerCharacters": ["(", ","]},
            "documentOnTypeFormattingProvider": {"firstTriggerCharacter": "}",
                                                 "moreTriggerCharacter": [";"]},
        }));
        assert_eq!(t.completion, ['.', ':']);
        assert_eq!(t.format_on_type, ['}', ';']);
        assert!(supports(&json!({"x": {}}), "x"));
        assert!(!supports(&json!({"x": false}), "x"));
    }
}

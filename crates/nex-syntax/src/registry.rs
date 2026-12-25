//! Every grammar NotepadEX can highlight with: the built-in ones and those
//! of installed zedex extensions, with their queries compiled on first use.

use crate::grammars::{self, Grammar};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tree_sitter::{Language, Parser, Query};

/// A grammar with its compiled queries: what a document is highlighted
/// with.
pub struct HighlightConfig {
    /// The grammar's (or the extension language's) name.
    pub name: String,
    pub language: Language,
    pub highlights: Query,
    pub injections: Option<Query>,
    /// The Notepad++ language whose Style Configurator colours apply.
    pub lexer: String,
    /// For each capture of `highlights`: its style key (see
    /// [`Registry::style_key`]), or `None` for captures that only help the
    /// query (`@_name`).
    pub(crate) capture_keys: Vec<Option<u32>>,
    pub(crate) injection_content: Option<u32>,
    pub(crate) injection_language: Option<u32>,
    /// The grammar was loaded from WebAssembly: parsing needs a store.
    pub wasm: bool,
    /// The `outline.scm` query, compiled when first asked for.
    pub(crate) outline_source: String,
    pub(crate) outline: std::sync::OnceLock<Option<crate::outline::OutlineConfig>>,
    /// The `runnables.scm` query, compiled when first asked for.
    pub(crate) runnables_source: String,
    pub(crate) runnables: std::sync::OnceLock<Option<crate::runnables::RunnablesConfig>>,
}

impl HighlightConfig {
    /// The compiled outline query, if the language has one.
    pub fn outline(&self) -> Option<&crate::outline::OutlineConfig> {
        self.outline
            .get_or_init(|| {
                crate::outline::OutlineConfig::new(&self.language, &self.outline_source)
                    .map(|(c, _)| c)
            })
            .as_ref()
    }

    /// The compiled runnables query, if the language has one.
    pub fn runnables(&self) -> Option<&crate::runnables::RunnablesConfig> {
        self.runnables
            .get_or_init(|| {
                crate::runnables::RunnablesConfig::new(&self.language, &self.runnables_source)
                    .map(|(c, _)| c)
            })
            .as_ref()
    }
}

/// A language that an installed extension adds: its `config.toml`, the
/// directory of its queries and the grammar it names.
#[derive(Debug, Clone)]
pub struct ExtensionLanguage {
    pub name: String,
    pub grammar: Option<String>,
    pub path_suffixes: Vec<String>,
    pub dir: PathBuf,
}

/// The grammars and their compiled queries.
pub struct Registry {
    configs: HashMap<String, Option<Arc<HighlightConfig>>>,
    extension_languages: Vec<ExtensionLanguage>,
    /// Grammar name to its `grammars/<name>.wasm` in an extension.
    extension_grammars: HashMap<String, PathBuf>,
    keys: Vec<(Arc<str>, Arc<str>)>,
    key_ids: HashMap<(Arc<str>, Arc<str>), u32>,
    /// What went wrong loading grammars and queries, for the Extensions
    /// Manager and the tests.
    pub errors: Vec<String>,
    #[cfg(feature = "wasm-grammars")]
    engine: tree_sitter::wasmtime::Engine,
    #[cfg(feature = "wasm-grammars")]
    wasm_loader: Option<tree_sitter::WasmStore>,
    /// Built-in grammars whose queries a background thread is compiling
    /// (see [`Registry::builtin_nowait`]).
    #[cfg(not(target_arch = "wasm32"))]
    pending: HashMap<String, std::sync::mpsc::Receiver<Made>>,
    /// A frame is being drawn: a grammar of a part of the text (JavaScript
    /// in HTML) is not waited for (see [`Registry::drawing`]).
    drawing: bool,
    /// Such a part was left out since then.
    left_out: bool,
    /// Called from the background thread when a grammar is ready.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

type Compiled = (
    Result<(Query, Vec<String>), tree_sitter::QueryError>,
    Option<Result<(Query, Vec<String>), tree_sitter::QueryError>>,
);

/// What a background thread makes of a grammar: with the queries for the
/// outline and the runnables, which are asked for as soon as it is there.
#[cfg(not(target_arch = "wasm32"))]
struct Made {
    language: Language,
    compiled: Compiled,
    outline: Option<crate::outline::OutlineConfig>,
    runnables: Option<crate::runnables::RunnablesConfig>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Made {
    fn new(g: &Grammar) -> Made {
        let language = (g.language)();
        std::thread::scope(|s| {
            let others = s.spawn(|| {
                let source = grammars::outline_query(g.name).unwrap_or("");
                let outline = crate::outline::OutlineConfig::new(&language, source);
                let source = grammars::runnables_query(g.name).unwrap_or("");
                let runnables = crate::runnables::RunnablesConfig::new(&language, source);
                (outline.map(|o| o.0), runnables.map(|r| r.0))
            });
            let compiled = compile_queries(&language, g.highlights, g.injections);
            let (outline, runnables) = others.join().unwrap_or_default();
            Made {
                language: language.clone(),
                compiled,
                outline,
                runnables,
            }
        })
    }
}

/// What [`Registry::builtin_nowait`] has.
pub enum Loading {
    /// The grammar's configuration, or `None` when it has none.
    Ready(Option<Arc<HighlightConfig>>),
    /// Its queries are being compiled.
    Pending,
}

/// Compiles the queries of a grammar: the slow part of loading it, which
/// needs no registry, so it can run on another thread.
fn compile_queries(language: &Language, highlights: &str, injections: &str) -> Compiled {
    let highlights = lenient_query(language, highlights);
    let injections = (!injections.trim().is_empty()).then(|| lenient_query(language, injections));
    (highlights, injections)
}

impl Default for Registry {
    fn default() -> Self {
        Registry::new()
    }
}

impl Registry {
    pub fn new() -> Registry {
        Registry {
            configs: HashMap::new(),
            extension_languages: Vec::new(),
            extension_grammars: HashMap::new(),
            keys: Vec::new(),
            key_ids: HashMap::new(),
            errors: Vec::new(),
            #[cfg(feature = "wasm-grammars")]
            engine: tree_sitter::wasmtime::Engine::default(),
            #[cfg(feature = "wasm-grammars")]
            wasm_loader: None,
            #[cfg(not(target_arch = "wasm32"))]
            pending: HashMap::new(),
            drawing: false,
            left_out: false,
            #[cfg(not(target_arch = "wasm32"))]
            wake: None,
        }
    }

    /// What is called (from another thread) when a grammar that
    /// [`builtin_nowait`](Self::builtin_nowait) compiles is ready.
    pub fn set_wake(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.wake = Some(Arc::new(wake));
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "full")))]
        crate::ondemand::set_wake(Arc::new(wake));
        #[cfg(all(target_arch = "wasm32", feature = "full"))]
        let _ = wake;
    }

    /// Like [`builtin`](Self::builtin), but never waits for the queries to
    /// compile (which takes up to a few hundred milliseconds for the big
    /// grammars): they are compiled on a background thread, and until they
    /// are, this is [`Loading::Pending`]. Starting NotepadEX with a
    /// document open shows it at once, and colours it a moment later.
    pub fn builtin_nowait(&mut self, name: &str) -> Loading {
        let Some(grammar) = grammars::by_name(name) else {
            return Loading::Ready(None);
        };
        if let Some(c) = self.configs.get(grammar.name) {
            return Loading::Ready(c.clone());
        }
        #[cfg(target_arch = "wasm32")]
        {
            // a grammar that is fetched when first needed: wait for it
            #[cfg(not(feature = "full"))]
            if grammars::on_demand(grammar.name)
                && matches!(
                    crate::ondemand::get(grammar.name),
                    crate::ondemand::Status::Loading
                )
            {
                return Loading::Pending;
            }
            Loading::Ready(self.builtin(name))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::mpsc::TryRecvError;
            if let Some(rx) = self.pending.get(grammar.name) {
                return match rx.try_recv() {
                    Ok(done) => Loading::Ready(self.finish_pending(grammar, done)),
                    Err(TryRecvError::Empty) => Loading::Pending,
                    Err(TryRecvError::Disconnected) => {
                        self.pending.remove(grammar.name);
                        Loading::Ready(self.builtin(name))
                    }
                };
            }
            let (send, rx) = std::sync::mpsc::channel();
            let wake = self.wake.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("grammar {}", grammar.name))
                .spawn(move || {
                    let _ = send.send(Made::new(grammar));
                    if let Some(wake) = wake {
                        wake();
                    }
                });
            if spawned.is_err() {
                return Loading::Ready(self.builtin(name));
            }
            self.pending.insert(grammar.name.to_string(), rx);
            Loading::Pending
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn finish_pending(&mut self, g: &Grammar, made: Made) -> Option<Arc<HighlightConfig>> {
        self.pending.remove(g.name);
        let config = self
            .finish(g.name, made.language, made.compiled, g.lexer, false)
            .map(|mut c| {
                c.outline = made.outline.into();
                c.runnables = made.runnables.into();
                Arc::new(c)
            });
        self.configs.insert(g.name.to_string(), config.clone());
        config
    }

    /// Takes the grammars that were compiled in the background.
    pub fn receive(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let done: Vec<(String, Made)> = self
                .pending
                .iter()
                .filter_map(|(name, rx)| Some((name.clone(), rx.try_recv().ok()?)))
                .collect();
            for (name, made) in done {
                if let Some(g) = grammars::by_name(&name) {
                    self.finish_pending(g, made);
                }
            }
        }
    }

    /// Whether a grammar is being compiled in the background.
    pub fn loading(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return !self.pending.is_empty();
        #[cfg(target_arch = "wasm32")]
        false
    }

    /// How many grammars were loaded: what was highlighted when there were
    /// fewer may lack the colours of a part in another language.
    pub fn loaded(&self) -> usize {
        self.configs.len()
    }

    /// While `on`, a grammar for a part of the text in another language is
    /// loaded in the background, and the part left without highlights until
    /// it is there. Returns whether one was left out since the last call.
    pub fn drawing(&mut self, on: bool) -> bool {
        self.drawing = on;
        std::mem::take(&mut self.left_out)
    }

    /// [`by_name`](Self::by_name) for a part of the text; an `Err` while its
    /// grammar loads.
    pub(crate) fn injected(&mut self, name: &str) -> Result<Option<Arc<HighlightConfig>>, ()> {
        if self.drawing {
            match self.builtin_nowait(name) {
                Loading::Ready(Some(config)) => return Ok(Some(config)),
                Loading::Ready(None) => {}
                Loading::Pending => {
                    self.left_out = true;
                    return Err(());
                }
            }
        }
        Ok(self.by_name(name))
    }

    /// Forgets the languages and grammars of extensions (before adding
    /// those that are installed and enabled now).
    pub fn clear_extensions(&mut self) {
        self.extension_languages.clear();
        self.extension_grammars.clear();
        self.configs.retain(|k, _| !k.starts_with("ext:"));
    }

    /// Adds a language of an extension (`languages/<name>/`).
    pub fn add_extension_language(&mut self, language: ExtensionLanguage) {
        self.configs
            .remove(&format!("ext:{}", language.name.to_lowercase()));
        self.extension_languages
            .retain(|l| !l.name.eq_ignore_ascii_case(&language.name));
        self.extension_languages.push(language);
    }

    /// Adds the compiled grammar of an extension (`grammars/<name>.wasm`).
    pub fn add_extension_grammar(&mut self, name: &str, wasm: &Path) {
        self.extension_grammars
            .insert(name.to_lowercase(), wasm.to_path_buf());
    }

    pub fn extension_languages(&self) -> &[ExtensionLanguage] {
        &self.extension_languages
    }

    /// The configuration of a built-in grammar, by name or alias.
    pub fn builtin(&mut self, name: &str) -> Option<Arc<HighlightConfig>> {
        let grammar = grammars::by_name(name)?;
        // being compiled in the background: wait for it
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(rx) = self.pending.get(grammar.name) {
            if let Ok(done) = rx.recv() {
                return self.finish_pending(grammar, done);
            }
            self.pending.remove(grammar.name);
        }
        // fetched when first needed: not there yet (and not to be
        // remembered as missing)
        #[cfg(all(target_arch = "wasm32", not(feature = "full")))]
        if grammars::on_demand(grammar.name)
            && matches!(
                crate::ondemand::get(grammar.name),
                crate::ondemand::Status::Loading
            )
        {
            return None;
        }
        self.load(grammar.name.to_string(), |reg| reg.compile_builtin(grammar))
    }

    /// The configuration of the language an extension adds, by the
    /// language's name ("Elixir").
    pub fn extension(&mut self, language_name: &str) -> Option<Arc<HighlightConfig>> {
        // not there yet, and not to be remembered as missing
        if self.extension_loading(language_name) {
            return None;
        }
        let key = format!("ext:{}", language_name.to_lowercase());
        self.load(key, |reg| {
            let lang = reg
                .extension_languages
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(language_name))?
                .clone();
            reg.compile_extension(&lang)
        })
    }

    /// The grammar an extension's language is parsed with, by name.
    fn grammar_name(lang: &ExtensionLanguage) -> String {
        lang.grammar
            .clone()
            .unwrap_or_else(|| lang.name.to_lowercase())
    }

    /// Whether the grammar of the language an extension adds is being
    /// started (the web app, see `sandbox.js`): ask again after the wake.
    pub fn extension_loading(&self, language_name: &str) -> bool {
        #[cfg(all(target_arch = "wasm32", not(feature = "full")))]
        {
            use crate::ondemand::{get, Status};
            let key = format!("ext:{}", language_name.to_lowercase());
            let Some(lang) = self
                .extension_languages
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(language_name))
                .filter(|_| !self.configs.contains_key(&key))
            else {
                return false;
            };
            let name = Self::grammar_name(lang);
            match self.extension_module(&name) {
                Some(Status::Loading) => true,
                Some(Status::Ready(_)) => false,
                // the built-in grammar of that name stands in
                _ => grammars::by_name(&name).is_some_and(|g| {
                    grammars::on_demand(g.name) && matches!(get(g.name), Status::Loading)
                }),
            }
        }
        #[cfg(not(all(target_arch = "wasm32", not(feature = "full"))))]
        {
            let _ = language_name;
            false
        }
    }

    /// The compiled grammar `name` of an extension, in the web app.
    #[cfg(all(target_arch = "wasm32", not(feature = "full")))]
    fn extension_module(&self, name: &str) -> Option<crate::ondemand::Status> {
        let path = self.extension_grammars.get(&name.to_lowercase())?;
        let wasm = nex_core::fs::read(path).ok()?;
        Some(crate::ondemand::of_extension(name, &wasm))
    }

    /// The language of a file whose name ends in `ext`, that an extension
    /// adds.
    pub fn extension_language_of(&self, ext: &str) -> Option<String> {
        self.extension_languages
            .iter()
            .find(|l| {
                l.name.eq_ignore_ascii_case(ext)
                    || l.path_suffixes.iter().any(|s| s.eq_ignore_ascii_case(ext))
            })
            .map(|l| l.name.clone())
    }

    /// A language by any name a document or an injection may use: a
    /// built-in grammar or alias, else an extension's language or grammar.
    pub fn by_name(&mut self, name: &str) -> Option<Arc<HighlightConfig>> {
        if let Some(c) = self.builtin(name) {
            return Some(c);
        }
        let lang = self
            .extension_languages
            .iter()
            .find(|l| {
                l.name.eq_ignore_ascii_case(name)
                    || l.grammar
                        .as_deref()
                        .is_some_and(|g| g.eq_ignore_ascii_case(name))
                    || l.path_suffixes.iter().any(|s| s.eq_ignore_ascii_case(name))
            })
            .map(|l| l.name.clone())?;
        self.extension(&lang)
    }

    fn load(
        &mut self,
        key: String,
        make: impl FnOnce(&mut Registry) -> Option<HighlightConfig>,
    ) -> Option<Arc<HighlightConfig>> {
        if let Some(c) = self.configs.get(&key) {
            return c.clone();
        }
        let config = make(self).map(Arc::new);
        self.configs.insert(key, config.clone());
        config
    }

    fn compile_builtin(&mut self, g: &Grammar) -> Option<HighlightConfig> {
        #[cfg(all(target_arch = "wasm32", not(feature = "full")))]
        if grammars::on_demand(g.name) {
            return match crate::ondemand::get(g.name) {
                crate::ondemand::Status::Ready(l) => self.compile(
                    g.name,
                    l.language.clone(),
                    &l.highlights,
                    &l.injections,
                    g.lexer,
                    false,
                ),
                crate::ondemand::Status::Failed(e) => {
                    self.errors.push(format!("{}: {e}", g.name));
                    None
                }
                crate::ondemand::Status::Loading => None,
            };
        }
        let language = (g.language)();
        self.compile(g.name, language, g.highlights, g.injections, g.lexer, false)
    }

    /// The language of a built-in grammar, unless it is fetched when first
    /// needed and is not there yet.
    fn builtin_language(g: &Grammar) -> Option<Language> {
        #[cfg(all(target_arch = "wasm32", not(feature = "full")))]
        if grammars::on_demand(g.name) {
            return match crate::ondemand::get(g.name) {
                crate::ondemand::Status::Ready(l) => Some(l.language.clone()),
                _ => None,
            };
        }
        Some((g.language)())
    }

    fn compile_extension(&mut self, lang: &ExtensionLanguage) -> Option<HighlightConfig> {
        let read =
            |file: &str| nex_core::fs::read_to_string(&lang.dir.join(file)).unwrap_or_default();
        let highlights = read("highlights.scm");
        let injections = read("injections.scm");
        let grammar_name = Self::grammar_name(lang);
        let builtin = grammars::by_name(&grammar_name);
        let lexer = builtin.map(|g| g.lexer).unwrap_or("");
        // The extension's own grammar first; a built-in grammar of that
        // name can stand in for it (some extensions only bring queries).
        #[cfg(all(target_arch = "wasm32", not(feature = "full")))]
        match self.extension_module(&grammar_name) {
            Some(crate::ondemand::Status::Ready(l)) => {
                let outline = read("outline.scm");
                return self
                    .compile(
                        &lang.name,
                        l.language.clone(),
                        &highlights,
                        &injections,
                        lexer,
                        false,
                    )
                    .map(|c| with_outline(c, &outline, ""))
                    .map(|c| with_runnables(c, &read("runnables.scm"), ""));
            }
            Some(crate::ondemand::Status::Failed(e)) => {
                self.errors.push(format!("{grammar_name}: {e}"));
            }
            _ => {}
        }
        #[cfg(feature = "wasm-grammars")]
        if let Some(path) = self
            .extension_grammars
            .get(&grammar_name.to_lowercase())
            .cloned()
        {
            match self.load_wasm(&grammar_name, &path) {
                Ok(language) => {
                    let outline = read("outline.scm");
                    return self
                        .compile(&lang.name, language, &highlights, &injections, lexer, true)
                        .map(|c| with_outline(c, &outline, ""))
                        .map(|c| with_runnables(c, &read("runnables.scm"), ""));
                }
                Err(e) => self.errors.push(format!("{}: {e}", path.display())),
            }
        }
        let builtin = builtin?;
        let outline = read("outline.scm");
        let config = self.compile(
            &lang.name,
            Registry::builtin_language(builtin)?,
            &highlights,
            &injections,
            lexer,
            false,
        );
        // queries written for another version of the grammar: use ours
        let config = config
            .map(|c| with_outline(c, &outline, builtin.name))
            .map(|c| with_runnables(c, &read("runnables.scm"), builtin.name));
        config.or_else(|| self.compile_builtin(builtin))
    }

    #[cfg(feature = "wasm-grammars")]
    fn load_wasm(&mut self, name: &str, path: &Path) -> Result<Language, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if self.wasm_loader.is_none() {
            self.wasm_loader =
                Some(tree_sitter::WasmStore::new(&self.engine).map_err(|e| e.to_string())?);
        }
        let store = self.wasm_loader.as_mut().expect("just made");
        store.load_language(name, &bytes).map_err(|e| e.to_string())
    }

    fn compile(
        &mut self,
        name: &str,
        language: Language,
        highlights: &str,
        injections: &str,
        lexer: &str,
        wasm: bool,
    ) -> Option<HighlightConfig> {
        let compiled = compile_queries(&language, highlights, injections);
        self.finish(name, language, compiled, lexer, wasm)
    }

    /// Makes the configuration of a grammar from its compiled queries.
    fn finish(
        &mut self,
        name: &str,
        language: Language,
        (highlights, injections): Compiled,
        lexer: &str,
        wasm: bool,
    ) -> Option<HighlightConfig> {
        let highlights = match highlights {
            Ok((q, dropped)) => {
                self.errors.extend(
                    dropped
                        .into_iter()
                        .map(|e| format!("{name} highlights.scm: {e}")),
                );
                q
            }
            Err(e) => {
                self.errors.push(format!("{name} highlights.scm: {e}"));
                return None;
            }
        };
        let injections = match injections {
            None => None,
            Some(Ok((q, dropped))) => {
                self.errors.extend(
                    dropped
                        .into_iter()
                        .map(|e| format!("{name} injections.scm: {e}")),
                );
                Some(q)
            }
            Some(Err(e)) => {
                self.errors.push(format!("{name} injections.scm: {e}"));
                None
            }
        };
        let lexer: Arc<str> = Arc::from(lexer);
        let capture_keys = highlights
            .capture_names()
            .iter()
            .map(|c| {
                if c.starts_with('_') || matches!(*c, "none" | "spell" | "nospell" | "conceal") {
                    None
                } else {
                    Some(self.style_key(&lexer, c))
                }
            })
            .collect();
        let find = |q: &Option<Query>, names: &[&str]| {
            q.as_ref()
                .and_then(|q| names.iter().find_map(|n| q.capture_index_for_name(n)))
        };
        Some(HighlightConfig {
            name: name.to_string(),
            injection_content: find(&injections, &["injection.content", "content"]),
            injection_language: find(&injections, &["injection.language", "language"]),
            language,
            highlights,
            injections,
            lexer: lexer.to_string(),
            capture_keys,
            wasm,
            outline_source: grammars::outline_query(name).unwrap_or("").to_string(),
            outline: std::sync::OnceLock::new(),
            runnables_source: grammars::runnables_query(name).unwrap_or("").to_string(),
            runnables: std::sync::OnceLock::new(),
        })
    }

    /// The number standing for a capture (`keyword.control`) of a
    /// Notepad++ language (`cpp`): what highlights are reported as.
    pub fn style_key(&mut self, lexer: &Arc<str>, capture: &str) -> u32 {
        let k = (lexer.clone(), Arc::<str>::from(capture));
        if let Some(id) = self.key_ids.get(&k) {
            return *id;
        }
        let id = self.keys.len() as u32;
        self.keys.push(k.clone());
        self.key_ids.insert(k, id);
        id
    }

    /// The Notepad++ language and the capture name of a style key.
    pub fn key(&self, id: u32) -> Option<(&str, &str)> {
        self.keys
            .get(id as usize)
            .map(|(l, c)| (l.as_ref(), c.as_ref()))
    }

    /// How many style keys there are: they are numbered from 0.
    pub fn key_count(&self) -> usize {
        self.keys.len()
    }

    /// A parser that can parse `config`'s language.
    pub fn parser(&mut self, config: &HighlightConfig) -> Parser {
        #[allow(unused_mut)]
        let mut parser = Parser::new();
        #[cfg(feature = "wasm-grammars")]
        if config.wasm {
            if let Ok(store) = tree_sitter::WasmStore::new(&self.engine) {
                let _ = parser.set_wasm_store(store);
            }
        }
        let _ = config;
        parser
    }

    /// A parser set to the language that goes by `name` (as in
    /// [`by_name`](Self::by_name)), and the name of its grammar. `None`
    /// also while the web app fetches the grammar.
    pub fn parser_of(&mut self, name: &str) -> Option<(String, Parser)> {
        // a built-in grammar needs none of its queries for that
        if let Some(g) = grammars::by_name(name) {
            if let Some(language) = Registry::builtin_language(g) {
                let mut parser = Parser::new();
                parser.set_language(&language).ok()?;
                return Some((g.name.to_string(), parser));
            }
        }
        let config = self.by_name(name)?;
        let mut parser = self.parser(&config);
        parser.set_language(&config.language).ok()?;
        Some((name.to_lowercase(), parser))
    }
}

/// An extension language's configuration with its own `outline.scm`, or
/// else that of the built-in grammar `fallback` it is parsed with.
fn with_outline(mut c: HighlightConfig, own: &str, fallback: &str) -> HighlightConfig {
    c.outline_source = if own.trim().is_empty() {
        grammars::outline_query(fallback).unwrap_or("").to_string()
    } else {
        own.to_string()
    };
    c
}

/// An extension language's configuration with its own `runnables.scm`,
/// or else that of the built-in grammar `fallback`.
fn with_runnables(mut c: HighlightConfig, own: &str, fallback: &str) -> HighlightConfig {
    c.runnables_source = if own.trim().is_empty() {
        grammars::runnables_query(fallback)
            .unwrap_or("")
            .to_string()
    } else {
        own.to_string()
    };
    c
}

/// Compiles a query, leaving out the patterns that name what the grammar
/// does not have (queries written for another version of it), as long as
/// the rest makes sense. Returns the query and what was left out.
pub fn lenient_query(
    language: &Language,
    source: &str,
) -> Result<(Query, Vec<String>), tree_sitter::QueryError> {
    use tree_sitter::QueryErrorKind as K;
    let mut source = source.to_string();
    let mut dropped = Vec::new();
    loop {
        match Query::new(language, &source) {
            Ok(q) => return Ok((q, dropped)),
            Err(e)
                if dropped.len() < 64
                    && matches!(e.kind, K::NodeType | K::Field | K::Structure) =>
            {
                let Some(range) = top_level_patterns(&source)
                    .into_iter()
                    .find(|r| r.contains(&e.offset))
                else {
                    return Err(e);
                };
                dropped.push(format!("left out (line {}): {}", e.row + 1, e.message));
                // blank it, keeping the line numbers of the rest
                let blank: String = source[range.clone()]
                    .chars()
                    .map(|c| if c == '\n' { '\n' } else { ' ' })
                    .collect();
                source.replace_range(range, &blank);
            }
            Err(e) => return Err(e),
        }
    }
}

/// The byte ranges of the patterns of a query: an S-expression, list,
/// string or name with its captures and quantifiers.
fn top_level_patterns(src: &str) -> Vec<std::ops::Range<usize>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let skip_space = |mut i: usize| loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < b.len() && b[i] == b';' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else {
            return i;
        }
    };
    let skip_string = |mut i: usize| {
        i += 1;
        while i < b.len() && b[i] != b'"' {
            if b[i] == b'\\' {
                i += 1;
            }
            i += 1;
        }
        (i + 1).min(b.len())
    };
    let is_name = |c: u8| c.is_ascii_alphanumeric() || b"_-.?!".contains(&c);
    loop {
        i = skip_space(i);
        if i >= b.len() {
            return out;
        }
        let start = i;
        match b[i] {
            b'(' | b'[' => {
                let mut depth = 0usize;
                while i < b.len() {
                    match b[i] {
                        b'(' | b'[' => depth += 1,
                        b')' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                i += 1;
                                break;
                            }
                        }
                        b'"' => {
                            i = skip_string(i);
                            continue;
                        }
                        b';' => {
                            while i < b.len() && b[i] != b'\n' {
                                i += 1;
                            }
                            continue;
                        }
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'"' => i = skip_string(i),
            _ => {
                i += 1;
                while i < b.len() && is_name(b[i]) {
                    i += 1;
                }
            }
        }
        // captures and quantifiers
        loop {
            let j = skip_space(i);
            if j < b.len() && b[j] == b'@' {
                i = j + 1;
                while i < b.len() && is_name(b[i]) {
                    i += 1;
                }
            } else if j < b.len() && b"*+?".contains(&b[j]) {
                i = j + 1;
            } else {
                break;
            }
        }
        out.push(start..i);
    }
}

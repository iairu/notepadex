//! Labels of completions and symbols from the Wasm code of extensions
//! (`labels-for-completions`, `labels-for-symbols`), as zedex shows them:
//! the extension turns `add` with detail `fn(a: i32) -> i32` into
//! `add(a: i32) -> i32`, its parts coloured as the language's code is.
//! Desktop only: the web app has `ext_labels_web.rs` in its place.

use crate::app::App;
use crate::lsp_ui::StyledLabel;
use nex_ext_host::{CodeLabel, ExtensionInfo, WasmExtension};
use std::sync::{Arc, Mutex};

/// Where a background thread leaves the labels once the extensions
/// answered: one for each item, `None` where no extension has one.
pub type LabelSlot = Arc<Mutex<Option<Vec<Option<CodeLabel>>>>>;

/// Reserved syntax tab: the labels' code is highlighted there.
const LABEL_TAB: u64 = u64::MAX - 0x1abe1;

/// The language servers of extensions with Wasm code that serve tab
/// `index`'s language: server name and extension.
fn servers_of(app: &App, index: usize) -> Vec<(String, ExtensionInfo)> {
    let language = crate::lsp::language_of(app, index).name;
    if language == "normal" {
        return Vec::new();
    }
    app.extensions
        .store
        .language_servers()
        .into_iter()
        .filter(|(ext, _, _)| ext.manifest.has_wasm)
        .filter(|(_, _, langs)| {
            langs
                .iter()
                .any(|l| crate::lsp::language_name_for_extension(l) == language)
        })
        .map(|(ext, server, _)| (server.to_string(), crate::ext_host::info(ext)))
        .collect()
}

/// Asks the extensions for the labels of `n` items in the background.
/// `ask` calls the extension; the first label an extension gives an item
/// is kept. `None` when no extension serves the language.
fn ask(
    servers: Vec<(String, ExtensionInfo)>,
    n: usize,
    ctx: &egui::Context,
    ask: impl Fn(&WasmExtension, &str) -> Result<Vec<Option<CodeLabel>>, String> + Send + 'static,
) -> Option<LabelSlot> {
    if servers.is_empty() || n == 0 {
        return None;
    }
    let slot: LabelSlot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut labels: Vec<Option<CodeLabel>> = vec![None; n];
        for (server, info) in servers {
            let Ok(ext) = crate::ext_host::load(&info) else {
                continue;
            };
            // an extension without labels for this server answers an
            // error or nothing: the server's own labels stay
            let Ok(got) = ask(&ext, &server) else {
                continue;
            };
            for (have, new) in labels.iter_mut().zip(got) {
                if have.is_none() {
                    *have = new;
                }
            }
        }
        if let Ok(mut s) = out.lock() {
            *s = Some(labels);
        }
        ctx.request_repaint();
    });
    Some(slot)
}

/// Labels for `items`, the completions of tab `index`.
pub fn for_completions(
    app: &App,
    index: usize,
    items: &[nex_lsp::CompletionItem],
    ctx: &egui::Context,
) -> Option<LabelSlot> {
    let servers = servers_of(app, index);
    if servers.is_empty() {
        return None;
    }
    let asked: Vec<_> = items.iter().map(completion).collect();
    ask(servers, items.len(), ctx, move |ext, s| {
        ext.labels_for_completions(s, asked.clone())
    })
}

/// Labels for `symbols`, listed for tab `index`.
pub fn for_symbols(
    app: &App,
    index: usize,
    symbols: &[nex_lsp::features::Symbol],
    ctx: &egui::Context,
) -> Option<LabelSlot> {
    let servers = servers_of(app, index);
    if servers.is_empty() {
        return None;
    }
    let asked: Vec<_> = symbols.iter().map(symbol).collect();
    ask(servers, symbols.len(), ctx, move |ext, s| {
        ext.labels_for_symbols(s, asked.clone())
    })
}

/// A label's text without its colours.
pub fn text(label: &CodeLabel) -> Option<String> {
    nex_ext_host::label_text(label).map(|t| t.text)
}

/// The labels, once the extensions answered.
pub fn take(slot: &LabelSlot) -> Option<Vec<Option<CodeLabel>>> {
    slot.lock().ok()?.take()
}

/// Lays out and colours `labels` for tab `index`'s language: the parts
/// taken from the label's code are highlighted as that code, the others
/// by their highlight name.
pub fn style(
    app: &mut App,
    index: usize,
    labels: &[Option<CodeLabel>],
) -> Vec<Option<StyledLabel>> {
    let laid: Vec<_> = labels
        .iter()
        .map(|l| {
            l.as_ref()
                .and_then(nex_ext_host::label_text)
                .map(|t| (l, t))
        })
        .collect();
    let language = crate::lsp::language_of(app, index);
    let theme = app.extensions.store.theme();
    // every label's code a line of one document: one parse for all
    let code: String = labels
        .iter()
        .map(|l| {
            l.as_ref()
                .map(|l| l.code.replace(['\n', '\r'], " "))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let doc = nex_core::Document::from_bytes(code.as_bytes());
    let runs = app
        .syntax
        .lines(LABEL_TAB, language, &doc, theme, 0, labels.len(), &|_| {
            0..usize::MAX
        });
    app.syntax.forget(LABEL_TAB);
    laid.into_iter()
        .enumerate()
        .map(|(i, l)| {
            let (label, t) = l?;
            let label = label.as_ref()?;
            let mut colors = Vec::new();
            let line = runs.get(i).map(Vec::as_slice).unwrap_or(&[]);
            for (text_range, code_range) in &t.code {
                for r in line {
                    // runs are chars of the code: bytes here
                    let a = char_to_byte(&label.code, r.start);
                    let b = char_to_byte(&label.code, r.end);
                    let a = a.max(code_range.start);
                    let b = b.min(code_range.end);
                    if a < b {
                        colors.push((
                            text_range.start + a - code_range.start,
                            text_range.start + b - code_range.start,
                            r.paint.color,
                        ));
                    }
                }
            }
            for (range, name) in &t.literal {
                if let Some(p) = app.syntax.capture_paint(language.name, name, theme) {
                    colors.push((range.start, range.end, p.color));
                }
            }
            colors.sort_by_key(|c| c.0);
            Some(StyledLabel {
                filter: t.text[t.filter.clone()].to_string(),
                text: t.text,
                colors,
            })
        })
        .collect()
}

fn char_to_byte(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(b, _)| b)
}

/// A completion as the extension API has it.
fn completion(item: &nex_lsp::CompletionItem) -> nex_ext_host::Completion {
    nex_ext_host::Completion {
        label: item.label.clone(),
        label_details: None,
        detail: item.detail.clone(),
        kind: item.kind.map(nex_ext_host::completion_kind),
        insert_text_format: None,
    }
}

/// A symbol as the extension API has it.
fn symbol(s: &nex_lsp::features::Symbol) -> nex_ext_host::Symbol {
    nex_ext_host::Symbol {
        kind: nex_ext_host::symbol_kind(s.kind),
        name: s.name.clone(),
        container_name: s.container.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chars_become_bytes() {
        assert_eq!(char_to_byte("aé b", 2), 3);
        assert_eq!(char_to_byte("ab", 5), 2);
    }
}

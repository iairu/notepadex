//! Runnables, as zedex finds them (`runnables.scm` of its languages): the
//! places in a document that a task can run (a test, a `main` function, a
//! script of `package.json`). Each pattern names the node to put the run
//! button by (`@run`) and the kind of task (`(#set! tag rust-test)`); the
//! texts of its other captures are handed to the task as variables.

use std::collections::BTreeMap;
use std::ops::Range;
use streaming_iterator::StreamingIterator;
use tree_sitter::{Language, Query, QueryCursor, Tree};

/// A compiled `runnables.scm`.
pub struct RunnablesConfig {
    pub query: Query,
    run: u32,
}

impl RunnablesConfig {
    /// Compiles `source`, leaving out the patterns the grammar cannot have
    /// (see [`crate::registry::lenient_query`]); `None` without a `@run`.
    pub fn new(language: &Language, source: &str) -> Option<(RunnablesConfig, Vec<String>)> {
        if source.trim().is_empty() {
            return None;
        }
        let (query, dropped) = crate::registry::lenient_query(language, source).ok()?;
        let run = query.capture_index_for_name("run")?;
        Some((RunnablesConfig { query, run }, dropped))
    }
}

/// A place a task can run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Runnable {
    /// The kinds of task (`rust-test`); one pattern can set several.
    pub tags: Vec<String>,
    /// The `@run` node (bytes): its first line gets the run button.
    pub run: Range<usize>,
    /// Its text (zedex's `$ZED_RUNNABLE_SYMBOL`).
    pub symbol: String,
    /// The other captures by name, without a leading `_`
    /// (`$ZED_CUSTOM_<name>`).
    pub captures: BTreeMap<String, String>,
}

/// The runnables of `text` parsed as `tree`, in document order, one per
/// `@run` node and tag set.
pub fn runnables(config: &RunnablesConfig, tree: &Tree, text: &str) -> Vec<Runnable> {
    let bytes = text.as_bytes();
    let names = config.query.capture_names();
    let mut out: Vec<Runnable> = Vec::new();
    // where each `@run` node's are in `out`
    let mut at: std::collections::HashMap<(usize, usize), Vec<usize>> = Default::default();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&config.query, tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        let tags: Vec<String> = config
            .query
            .property_settings(m.pattern_index)
            .iter()
            .filter(|p| &*p.key == "tag")
            .filter_map(|p| p.value.as_deref().map(str::to_string))
            .collect();
        if tags.is_empty() {
            continue;
        }
        let Some(run) = m.captures().iter().find(|c| c.index == config.run) else {
            continue;
        };
        let mut captures = BTreeMap::new();
        for c in m.captures() {
            let name = names[c.index as usize];
            if name == "run" {
                continue;
            }
            if let Ok(t) = c.node.utf8_text(bytes) {
                captures
                    .entry(name.trim_start_matches('_').to_string())
                    .or_insert_with(|| t.to_string());
            }
        }
        let range = run.node.byte_range();
        let symbol = text[range.clone()].to_string();
        let same = at.entry((range.start, range.end)).or_default();
        if let Some(&i) = same.iter().find(|&&i| out[i].tags == tags) {
            // the same place from two patterns: keep what both found
            let r = &mut out[i];
            for (k, v) in captures {
                r.captures.entry(k).or_insert(v);
            }
            continue;
        }
        same.push(out.len());
        out.push(Runnable {
            tags,
            run: range,
            symbol,
            captures,
        });
    }
    out.sort_by_key(|r| r.run.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammars;

    fn find(grammar: &str, text: &str) -> Vec<(Vec<String>, String)> {
        let g = grammars::by_name(grammar).unwrap();
        let language = (g.language)();
        let (config, dropped) =
            RunnablesConfig::new(&language, grammars::runnables_query(g.name).unwrap()).unwrap();
        assert!(dropped.is_empty(), "{grammar}: {dropped:?}");
        let mut parser = crate::Parser::new();
        parser.set_language(&language).unwrap();
        let tree = parser.parse(text, None).unwrap();
        runnables(&config, &tree, text)
            .into_iter()
            .map(|r| (r.tags, r.symbol))
            .collect()
    }

    #[test]
    fn every_runnables_query_compiles_whole() {
        for g in grammars::all() {
            let Some(src) = grammars::runnables_query(g.name) else {
                continue;
            };
            let (_, dropped) = RunnablesConfig::new(&(g.language)(), src)
                .unwrap_or_else(|| panic!("{}: runnables.scm does not compile", g.name));
            assert!(dropped.is_empty(), "{}: {dropped:?}", g.name);
        }
    }

    #[test]
    fn rust_tests_and_main() {
        let found = find(
            "rust",
            "fn main() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n    fn helper() {}\n}\n",
        );
        let tags: Vec<(&str, &str)> = found
            .iter()
            .map(|(t, s)| (t[0].as_str(), s.as_str()))
            .collect();
        assert!(tags.contains(&("rust-main", "main")), "{tags:?}");
        assert!(tags.contains(&("rust-mod-test", "tests")), "{tags:?}");
        assert!(tags.contains(&("rust-test", "adds")), "{tags:?}");
        assert!(!tags.iter().any(|(_, s)| *s == "helper"));
    }

    #[test]
    fn python_and_package_scripts() {
        let found = find(
            "python",
            "def test_one():\n    pass\n\ndef other():\n    pass\n",
        );
        assert_eq!(
            found,
            [(
                vec!["python-pytest-method".to_string()],
                "test_one".to_string()
            )]
        );
        let found = find("json", "{\"scripts\": {\"build\": \"vite build\"}}");
        assert_eq!(
            found,
            [(
                vec!["package-script".to_string(), "composer-script".to_string()],
                "build".to_string()
            )]
        );
    }
}

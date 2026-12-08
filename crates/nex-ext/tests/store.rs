//! An extension installed from a working copy, end to end.

use nex_ext::{Appearance, Provides, Store};
use std::path::{Path, PathBuf};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nex-ext-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn working_copy(dir: &Path) {
    write(
        &dir.join("extension.toml"),
        r#"
id = "toy"
name = "Toy"
version = "0.1.0"
schema_version = 1
authors = ["Someone"]
description = "A theme, a language and snippets"
snippets = ["snippets/toy.json"]

[grammars.toy]
repository = "https://example.com/tree-sitter-toy"
rev = "0"

[language_servers.toy-ls]
name = "Toy LS"
languages = ["Toy"]
"#,
    );
    write(
        &dir.join("themes/toy.json"),
        r##"{"name":"Toy","author":"Someone","themes":[
            {"name":"Toy Dark","appearance":"dark","style":{"editor.background":"#000000ff"}},
            {"name":"Toy Light","appearance":"light","style":{"editor.background":"#ffffffff"}}]}"##,
    );
    write(
        &dir.join("languages/toy/config.toml"),
        "name = \"Toy\"\ngrammar = \"toy\"\npath_suffixes = [\"toy\", \"d.toy\"]\nline_comments = [\"; \"]\n",
    );
    write(
        &dir.join("languages/toy/highlights.scm"),
        "(comment) @comment\n",
    );
    write(
        &dir.join("snippets/toy.json"),
        r#"{"Def": {"prefix": "def", "body": "def $1 = $0"}}"#,
    );
    write(&dir.join(".git/HEAD"), "ref: refs/heads/main\n");
}

#[test]
fn install_use_disable_and_uninstall() {
    let root = temp("store");
    let src = temp("src");
    working_copy(&src);

    let mut store = Store::open(&root);
    assert!(store.extensions.is_empty());
    let id = store.install_dir(&src, true).unwrap();
    assert_eq!(id, "toy");
    assert!(
        !root.join("installed/toy/.git").exists(),
        "no version control"
    );

    let ext = store.get("toy").unwrap();
    assert!(ext.dev && ext.enabled);
    assert!(ext.problems.is_empty(), "{:?}", ext.problems);
    assert_eq!(
        ext.manifest.provides(),
        vec![
            Provides::Themes,
            Provides::Languages,
            Provides::Grammars,
            Provides::LanguageServers,
            Provides::Snippets
        ]
    );
    assert_eq!(ext.languages[0].queries().len(), 1);

    // themes
    let names: Vec<_> = store
        .themes()
        .iter()
        .map(|(_, _, t)| t.name.clone())
        .collect();
    assert_eq!(names, ["Toy Dark", "Toy Light"]);
    store.set_theme(Some("Toy Light")).unwrap();
    assert_eq!(store.theme().unwrap().appearance, Appearance::Light);

    // languages, longest suffix first
    let lang = store.language_for_path(Path::new("x/a.d.toy")).unwrap();
    assert_eq!(lang.name, "Toy");
    assert!(store.language_for_path(Path::new("a.txt")).is_none());

    // snippets and language servers
    assert_eq!(store.snippets_for(Some("Toy")).len(), 1);
    assert_eq!(store.snippets_for(Some("rust")).len(), 0);
    assert_eq!(store.language_servers()[0].1, "toy-ls");

    // the state survives a restart
    store.set_enabled("toy", false).unwrap();
    let store2 = Store::open(&root);
    assert!(!store2.get("toy").unwrap().enabled);
    assert!(
        store2.theme().is_none(),
        "a disabled extension has no themes"
    );
    assert!(store2.language_for_path(Path::new("a.toy")).is_none());

    let mut store = store2;
    store.uninstall("toy").unwrap();
    assert!(store.extensions.is_empty());
    assert!(!root.join("installed/toy").exists());
    assert_eq!(store.state, Default::default());
}

#[test]
fn a_directory_without_a_manifest_is_reported() {
    let root = temp("broken");
    std::fs::create_dir_all(root.join("installed/junk")).unwrap();
    let store = Store::open(&root);
    assert!(store.extensions.is_empty());
    assert_eq!(store.broken.len(), 1);
}

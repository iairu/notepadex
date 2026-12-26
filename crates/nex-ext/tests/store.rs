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
    assert!(only_builtin(&store));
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
        .filter(|(e, _, _)| !e.builtin)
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
    let snippets: Vec<_> = store.enabled().flat_map(|e| &e.snippets).collect();
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0].language.as_deref(), Some("toy"));
    assert_eq!(store.language_servers()[0].1, "toy-ls");

    // the state survives a restart
    store.set_enabled("toy", false).unwrap();
    let store2 = Store::open(&root);
    assert!(!store2.get("toy").unwrap().enabled);
    assert_eq!(
        store2.theme().unwrap().name,
        "Catppuccin Latte",
        "a disabled extension has no themes: the default one is back"
    );
    assert!(store2.language_for_path(Path::new("a.toy")).is_none());

    let mut store = store2;
    store.uninstall("toy").unwrap();
    assert!(only_builtin(&store));
    assert!(!root.join("installed/toy").exists());
    assert_eq!(store.state, Default::default());
}

#[test]
fn a_directory_without_a_manifest_is_reported() {
    let root = temp("broken");
    std::fs::create_dir_all(root.join("installed/junk")).unwrap();
    let store = Store::open(&root);
    assert!(only_builtin(&store));
    assert_eq!(store.broken.len(), 1);
}

fn only_builtin(store: &Store) -> bool {
    store.extensions.iter().all(|e| e.builtin)
}

#[test]
fn catppuccin_is_the_default_theme() {
    let root = temp("default-theme");
    let mut store = Store::open(&root);
    let ext = store.get("catppuccin").unwrap();
    assert!(ext.builtin && ext.enabled);
    assert!(store.is_default_theme());

    // Latte in light mode, Frappé in dark mode
    assert_eq!(store.theme().unwrap().name, "Catppuccin Latte");
    store.dark = true;
    assert_eq!(store.theme().unwrap().name, "Catppuccin Frappé");

    // another flavour, then Preferences > Dark Mode's own colours
    store.set_theme(Some("Catppuccin Mocha")).unwrap();
    assert_eq!(store.theme().unwrap().name, "Catppuccin Mocha");
    assert!(!store.is_default_theme());
    store.set_theme(None).unwrap();
    assert!(store.theme().is_none());
    let mut again = Store::open(&root);
    again.dark = true;
    assert!(again.theme().is_none(), "the choice survives a restart");

    // back to the defaults
    again.use_default_theme().unwrap();
    assert_eq!(again.theme().unwrap().name, "Catppuccin Frappé");
    assert_eq!(again.state, Default::default());

    // switched off: Preferences > Dark Mode's colours
    again.set_enabled("catppuccin", false).unwrap();
    assert!(again.theme().is_none());
    assert!(!Store::open(&root).get("catppuccin").unwrap().enabled);
}

#[test]
fn an_installed_copy_replaces_the_builtin_one() {
    let root = temp("replace-builtin");
    let src = temp("src-catppuccin");
    write(
        &src.join("extension.toml"),
        "id = \"catppuccin\"\nname = \"Catppuccin\"\nversion = \"9.0.0\"\nschema_version = 1\n",
    );
    write(
        &src.join("themes/c.json"),
        r##"{"name":"Catppuccin","author":"x","themes":[
            {"name":"Catppuccin Latte","appearance":"light","style":{}}]}"##,
    );
    let mut store = Store::open(&root);
    store.install_dir(&src, false).unwrap();
    let copies: Vec<_> = store
        .extensions
        .iter()
        .filter(|e| e.id() == "catppuccin")
        .collect();
    assert_eq!(copies.len(), 1);
    assert!(!copies[0].builtin);
    assert_eq!(copies[0].manifest.version, "9.0.0");
}

#[test]
fn the_web_app_gets_its_choices_back() {
    let mut store = Store::builtin_only();
    store.set_theme(Some("Catppuccin Mocha")).unwrap();
    let kept = serde_json::to_string(&store.state).unwrap();

    let mut store = Store::in_browser(serde_json::from_str(&kept).unwrap());
    assert_eq!(store.theme().unwrap().name, "Catppuccin Mocha");
    store.use_default_theme().unwrap();
    store.dark = true;
    assert_eq!(store.theme().unwrap().name, "Catppuccin Frappé");
    store.dark = false;
    assert_eq!(store.theme().unwrap().name, "Catppuccin Latte");

    let mut state = store.state.clone();
    state.disabled.insert(store.extensions[0].id().to_string());
    assert!(Store::in_browser(state).theme().is_none());
}

#[test]
fn material_is_the_default_icon_theme() {
    let root = temp("default-icons");
    let mut store = Store::open(&root);
    let name = |s: &Store| s.icon_theme().map(|t| t.name.clone());
    const MATERIAL: &str = "Material Icon Theme";
    for dark in [false, true] {
        store.icons_dark = dark;
        assert_eq!(name(&store).as_deref(), Some(MATERIAL));
    }

    // no icons, which survives a restart
    store.set_icon_theme(None).unwrap();
    assert_eq!(name(&Store::open(&root)), None);

    // one that was picked before the default came keeps its place
    let src = temp("src-icons");
    write(
        &src.join("extension.toml"),
        "id = \"mine\"\nname = \"Mine\"\nversion = \"1.0.0\"\nschema_version = 1\n",
    );
    let icons = |name: &str| {
        format!(
            r#"{{"name":"{name}","author":"x","themes":[{{"name":"{name}","appearance":"dark"}}]}}"#
        )
    };
    write(&src.join("icon_themes/a.json"), &icons("Mine"));
    store.install_dir(&src, false).unwrap();
    write(&root.join("state.json"), r#"{"icon_theme":"Mine"}"#);
    let mut store = Store::open(&root);
    assert_eq!(name(&store).as_deref(), Some("Mine"));
    store.uninstall("mine").unwrap();
    assert_eq!(name(&store).as_deref(), Some(MATERIAL));

    // the user's own copy goes before the built-in one, and that one comes
    // back after it
    let toml = "id = \"material-icon-theme\"\nname = \"Material Icon Theme\"\nversion = \"9.0.0\"\nschema_version = 1\n";
    write(&src.join("extension.toml"), toml);
    write(&src.join("icon_themes/a.json"), &icons(MATERIAL));
    store.install_dir(&src, false).unwrap();
    assert!(!store.get("material-icon-theme").unwrap().builtin);
    assert!(store.icon_theme().unwrap().file_icons.is_empty());
    store.uninstall("material-icon-theme").unwrap();
    assert!(store.get("material-icon-theme").unwrap().builtin);
    assert!(!store.icon_theme().unwrap().file_icons.is_empty());
}

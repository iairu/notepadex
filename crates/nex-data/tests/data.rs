use nex_data::edit::{apply, Op, SortBy};
use nex_data::query::{run, Found};
use nex_data::{convert, layout, parse, schema, Data, Format, Id, Kind, Tree};

fn tree(text: &str, f: Format) -> Tree {
    parse(text, f).unwrap_or_else(|e| panic!("{e} at {} in {text}", e.offset))
}

/// The first node with this path.
fn at(t: &Tree, path: &str) -> Id {
    (0..t.nodes.len())
        .find(|i| (t.node(*i).parent.is_some() || *i == t.root) && t.path(*i) == path)
        .unwrap_or_else(|| panic!("no {path}"))
}

fn edit(text: &str, f: Format, op: impl Fn(&Tree) -> Op) -> String {
    let t = tree(text, f);
    apply(text, &t, &op(&t)).expect("allowed").apply(text)
}

fn s(v: &str) -> Data {
    Data::String(v.into())
}

fn n(v: &str) -> Data {
    Data::Number(v.into())
}

fn insert(parent: Id, index: usize, key: Option<&str>, value: Data) -> Op {
    Op::Insert {
        parent,
        index,
        key: key.map(str::to_string),
        value,
    }
}

const JSON: &str = r#"{
    // the name
    "name": "x", // shown
    "list": [1, 2, 3],
    "obj": {}
}
"#;

#[test]
fn json_edits_keep_the_rest() {
    let f = Format::Json;
    let e = |op: &dyn Fn(&Tree) -> Op| edit(JSON, f, op);
    assert_eq!(
        e(&|t| Op::Set(at(t, "$.name"), s("a\"b"))),
        JSON.replace("\"x\"", "\"a\\\"b\"")
    );
    assert_eq!(
        e(&|t| Op::Rename(at(t, "$.list"), "items".into())),
        JSON.replace("list", "items")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "$.obj"))),
        JSON.replace("3],\n    \"obj\": {}\n", "3]\n")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "$.list[2]"))),
        JSON.replace(", 3]", "]")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "$.list[0]"))),
        JSON.replace("[1, ", "[")
    );
    assert_eq!(
        e(&|t| insert(t.root, 1, Some("n"), n("5"))),
        JSON.replace("shown\n", "shown\n    \"n\": 5,\n")
    );
    assert_eq!(
        e(&|t| insert(at(t, "$.obj"), 0, Some("k"), Data::Null)),
        JSON.replace("{}", "{\n        \"k\": null\n    }")
    );
    // the comments go with their entry
    assert_eq!(
        e(&|t| Op::Move(at(t, "$.name"), 1)),
        "{\n    \"list\": [1, 2, 3],\n    // the name\n    \"name\": \"x\", // shown\n    \"obj\": {}\n}\n"
    );
    let t = tree(JSON, f);
    let twice = apply(JSON, &t, &Op::Rename(at(&t, "$.list"), "name".into()));
    assert!(twice.is_err());
}

const YAML: &str = "\
# about the file

name: demo   # why
list:
  - a: 1
    b: two
  # the second
  - a: 0
text: |
  one
  two
base: &b
  k: v
use: *b
none:
";

#[test]
fn yaml_edits_keep_the_rest() {
    let f = Format::Yaml;
    let e = |op: &dyn Fn(&Tree) -> Op| edit(YAML, f, op);
    assert_eq!(
        e(&|t| Op::Set(at(t, "$.name"), s("yes"))),
        YAML.replace("demo", "\"yes\"")
    );
    assert_eq!(
        e(&|t| Op::Set(at(t, "$.text"), s("one\n three\n"))),
        YAML.replace("  two\nbase", "   three\nbase")
    );
    assert_eq!(
        e(&|t| Op::Set(at(t, "$.none"), n("1"))),
        YAML.replace("none:", "none: 1")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "$.list[0].a"))),
        YAML.replace("a: 1\n    b", "b")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "$.list[1].a"))),
        YAML.replace("a: 0", "{}")
    );
    assert_eq!(
        e(&|t| insert(
            at(t, "$.list"),
            9,
            None,
            Data::Object(vec![("x".into(), s("a: b"))])
        )),
        YAML.replace("a: 0\n", "a: 0\n  - x: \"a: b\"\n")
    );
    assert_eq!(
        e(&|t| Op::Move(at(t, "$.list[1]"), -1)),
        YAML.replace(
            "  - a: 1\n    b: two\n  # the second\n  - a: 0\n",
            "  # the second\n  - a: 0\n  - a: 1\n    b: two\n"
        )
    );
    // an alias still needs its anchor
    let t = tree(YAML, f);
    assert!(apply(YAML, &t, &Op::Delete(at(&t, "$.base"))).is_err());
}

const TOML: &str = "\
title = \"t\" # why

[owner]
name = \"n\"
dob = 1979-05-27

[[item]]
id = 2

[[item]]
id = 1
[item.sub]
x = { a = 1 }
";

#[test]
fn toml_edits_keep_the_rest() {
    let f = Format::Toml;
    let e = |op: &dyn Fn(&Tree) -> Op| edit(TOML, f, op);
    assert_eq!(
        e(&|t| Op::Set(at(t, "$.owner.name"), Data::Bool(true))),
        TOML.replace("\"n\"", "true")
    );
    assert_eq!(
        e(&|t| Op::Rename(at(t, "$.item"), "it em".into())),
        TOML.replace("item", "\"it em\"")
    );
    assert_eq!(
        e(&|t| insert(t.root, 9, Some("k"), n("1"))),
        TOML.replace("# why\n", "# why\nk = 1\n")
    );
    assert_eq!(
        e(&|t| insert(at(t, "$.item[1].sub.x"), 1, Some("b"), s("q"))),
        TOML.replace("a = 1 }", "a = 1, b = \"q\" }")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "$.item[0]"))),
        TOML.replace("[[item]]\nid = 2\n\n", "")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "$.item[1].sub"))),
        TOML.replace("[item.sub]\nx = { a = 1 }\n", "")
    );
    let t = tree(TOML, f);
    assert!(apply(TOML, &t, &Op::Set(at(&t, "$.title"), Data::Null)).is_err());
}

const XML: &str = "\
<?xml version=\"1.0\"?>
<!DOCTYPE r [<!ENTITY co \"A &amp; B\">]>
<r a='1'>
  <!-- about y -->
  <y>2</y>
  <x k=\"&co;\"/>
  <m>some <b>bold</b> text</m>
</r>
";

#[test]
fn xml_edits_keep_the_rest() {
    let f = Format::Xml;
    let t = tree(XML, f);
    assert_eq!(t.node(at(&t, "/r/x/@k")).value, "A & B");
    let e = |op: &dyn Fn(&Tree) -> Op| edit(XML, f, op);
    let new = |t: &Tree, p: &str, kind, value: &str| Op::InsertXml {
        parent: at(t, p),
        kind,
        name: "n".into(),
        value: value.into(),
    };
    assert_eq!(
        e(&|t| Op::Set(at(t, "/r/@a"), s("it's <"))),
        XML.replace("'1'", "'it&apos;s &lt;'")
    );
    assert_eq!(
        e(&|t| Op::Rename(at(t, "/r/m/b"), "i".into())),
        XML.replace("<b>bold</b>", "<i>bold</i>")
    );
    assert_eq!(
        e(&|t| Op::Set(at(t, "/r/x"), s("t"))),
        XML.replace("\"&co;\"/>", "\"&co;\">t</x>")
    );
    assert_eq!(
        e(&|t| new(t, "/r/x", Kind::Element, "")),
        XML.replace("\"&co;\"/>", "\"&co;\">\n    <n/>\n  </x>")
    );
    assert_eq!(
        e(&|t| new(t, "/r/x", Kind::Attribute, "\"")),
        XML.replace("\"&co;\"/>", "\"&co;\" n=\"&quot;\"/>")
    );
    assert_eq!(
        e(&|t| Op::Delete(at(t, "/r/x"))),
        XML.replace("  <x k=\"&co;\"/>\n", "")
    );
    // the comment above y goes with it
    assert_eq!(
        e(&|t| Op::Move(at(t, "/r/y"), 1)),
        XML.replace(
            "<!-- about y -->\n  <y>2</y>\n  <x k=\"&co;\"/>",
            "<x k=\"&co;\"/>\n  <!-- about y -->\n  <y>2</y>"
        )
    );
}

fn sorted(text: &str, f: Format, path: &str, by: SortBy, descending: bool) -> String {
    edit(text, f, |t| Op::Sort {
        id: at(t, path),
        by: by.clone(),
        descending,
        deep: true,
    })
}

#[test]
fn sorts() {
    assert_eq!(
        sorted(
            r#"{"b": 1, "a": {"d": 1, "C": 2}}"#,
            Format::Json,
            "$",
            SortBy::Key,
            false
        ),
        r#"{"a": {"C": 2, "d": 1}, "b": 1}"#
    );
    let list = r#"[10, 9, "b", "A", null]"#;
    assert_eq!(
        sorted(list, Format::Json, "$", SortBy::Value, false),
        r#"[null, 9, 10, "A", "b"]"#
    );
    assert_eq!(
        sorted(
            YAML,
            Format::Yaml,
            "$.list",
            SortBy::Field("a".into()),
            false
        ),
        YAML.replace(
            "  - a: 1\n    b: two\n  # the second\n  - a: 0\n",
            "  # the second\n  - a: 0\n  - a: 1\n    b: two\n"
        )
    );
    assert_eq!(
        sorted(
            "b = 1\na = 2\n\n[z]\nk = 1\n\n# about y\n[y]\n",
            Format::Toml,
            "$",
            SortBy::Key,
            false
        ),
        "a = 2\nb = 1\n\n# about y\n[y]\n\n[z]\nk = 1\n"
    );
    assert_eq!(
        sorted(
            "<r><b y='1' x='2'/><a/></r>",
            Format::Xml,
            "/r",
            SortBy::Key,
            false
        ),
        "<r><a/><b x='2' y='1'/></r>"
    );
}

#[test]
fn formats_and_minifies() {
    let go = |text: &str, f| {
        let t = tree(text, f);
        (
            layout::format(text, &t, "  ").expect("formats"),
            layout::minify(text, &t).expect("minifies"),
        )
    };
    let (f, m) = go(
        "{\"a\":1.50,//c\n\"b\":[{},[ ]] , /*d*/ \"c\" : 'x'}",
        Format::Json,
    );
    assert_eq!(
        f,
        "{\n  \"a\": 1.50, //c\n  \"b\": [\n    {},\n    []\n  ], /*d*/\n  \"c\": 'x'\n}\n"
    );
    assert_eq!(m, "{\"a\":1.50,\"b\":[{},[]],\"c\":'x'}");
    let (f, m) = go(
        "# top\na:   1\nb:\n- x   # one\n# two\n-    y: 2\n     z: |\n        t\n          u\n\n\nc: {k: v}\n",
        Format::Yaml,
    );
    assert_eq!(
        f,
        "# top\na: 1\nb:\n  - x # one\n  # two\n  - y: 2\n    z: |\n      t\n        u\n\nc: {k: v}\n"
    );
    assert_eq!(m, "{a: 1,b: [x,{\"y\": 2,z: \"t\\n  u\\n\"}],c: {k: v}}\n");
    let (f, m) = go(
        "a=1 #c\n\n\n\n  b . c = [ 1,\n 2 ]\n[ t ]\nx='y'\n",
        Format::Toml,
    );
    assert_eq!(f, "a = 1 #c\n\nb . c = [ 1,\n 2 ]\n\n[t]\nx = 'y'\n");
    assert_eq!(m, "a=1\nb . c=[1,2]\n[t]\nx='y'\n");
    let (f, m) = go(
        "<r  a='1'><!--c--><b> t </b><e></e><m>x <i>y</i></m></r>",
        Format::Xml,
    );
    assert_eq!(
        f,
        "<r a='1'>\n  <!--c-->\n  <b> t </b>\n  <e></e>\n  <m>x <i>y</i></m>\n</r>\n"
    );
    assert_eq!(m, "<r a='1'><b> t </b><e/><m>x <i>y</i></m></r>");
}

fn found(text: &str, f: Format, q: &str) -> Vec<String> {
    let t = tree(text, f);
    match run(&t, q).unwrap_or_else(|e| panic!("{q}: {e}")) {
        Found::Nodes(n) => n.iter().map(|i| t.path(*i)).collect(),
        Found::Value(v) => vec![format!("={v}")],
    }
}

#[test]
fn queries() {
    let j = r#"{"store": {"book": [{"price": 8, "t": "A"}, {"price": 12, "t": "B", "isbn": "x"}],
        "bike": {"price": 20}}, "a b": 1}"#;
    let q = |q: &str| found(j, Format::Json, q);
    assert_eq!(
        q("$..price"),
        [
            "$.store.book[0].price",
            "$.store.book[1].price",
            "$.store.bike.price"
        ]
    );
    assert_eq!(q("store.book[?@.price < 10].t"), ["$.store.book[0].t"]);
    assert_eq!(q("$.store.book[?@.isbn]"), ["$.store.book[1]"]);
    assert_eq!(q("$.store.book[-1:].t"), ["$.store.book[1].t"]);
    assert_eq!(q("$['a b']"), ["$['a b']"]);
    assert_eq!(
        q("$.store.book[?search(@.t, '^B') && length(@.isbn) == 1]"),
        ["$.store.book[1]"]
    );
    // through an alias
    assert_eq!(found(YAML, Format::Yaml, "$.use.k"), ["$.base.k"]);
    let t = tree(j, Format::Json);
    assert!(run(&t, "$.store[").is_err());

    let x = |q: &str| found(XML, Format::Xml, q);
    assert_eq!(x("//b/ancestor::*[1]"), ["/r/m"]);
    assert_eq!(x("/r/*[position() > 1]"), ["/r/x", "/r/m"]);
    assert_eq!(x("//x[@k='A & B']/@k"), ["/r/x/@k"]);
    assert_eq!(x("count(//*)"), ["=5"]);
    let ns = "<r xmlns='u' xmlns:p='v'><a/><p:a/></r>";
    assert_eq!(found(ns, Format::Xml, "//a"), ["/r/a"]);
    assert_eq!(found(ns, Format::Xml, "//p:a"), ["/r/p:a"]);
}

fn converted(text: &str, from: Format, to: Format) -> (String, Vec<String>) {
    let t = tree(text, from);
    let c = convert::convert(&t, t.root, to, "  ").expect("converts");
    // it is that format
    tree(&c.text, to);
    (c.text, c.notes)
}

#[test]
fn converts() {
    let (y, notes) = converted(
        r#"{"a": [1, {"b": "yes"}], "big": 123456789012345678901234567890, "t": "x\ny", "n": null}"#,
        Format::Json,
        Format::Yaml,
    );
    assert_eq!(
        y,
        "a:\n  - 1\n  - b: \"yes\"\nbig: 123456789012345678901234567890\nt: |-\n  x\n  y\n\"n\": null\n"
    );
    assert!(notes.is_empty());
    let (j, _) = converted(&y, Format::Yaml, Format::Json);
    assert!(j.contains("\"big\": 123456789012345678901234567890"));
    let (t, notes) = converted(&y, Format::Yaml, Format::Toml);
    assert!(
        t.starts_with("a = [1, { b = \"yes\" }]\nbig = \"1234"),
        "{t}"
    );
    assert_eq!(notes.len(), 2);
    let (t, _) = converted(
        r#"{"x": 1, "s": {"y": 2, "l": [{"k": 1}, {"k": 2}]}}"#,
        Format::Json,
        Format::Toml,
    );
    assert_eq!(
        t,
        "x = 1\n\n[s]\ny = 2\n\n[[s.l]]\nk = 1\n\n[[s.l]]\nk = 2\n"
    );
    let (j, _) = converted(XML, Format::Xml, Format::Json);
    let v: serde_json::Value = serde_json::from_str(&j).expect("JSON");
    assert_eq!(v["r"]["@a"], "1");
    assert_eq!(v["r"]["x"]["@k"], "A & B");
    let (x, _) = converted(
        r##"{"r": {"@id": 1, "i": ["a", "b<"], "#text": "t", "e": null}}"##,
        Format::Json,
        Format::Xml,
    );
    assert_eq!(
        x,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<r id=\"1\">\n  <i>a</i>\n  <i>b&lt;</i>\n  t\n  <e/>\n</r>\n"
    );
    // merged keys, and what the mapping says itself wins
    let (j, _) = converted(
        "d: &d {a: 1, b: 2}\nx:\n  <<: *d\n  b: 3\n",
        Format::Yaml,
        Format::Json,
    );
    let v: serde_json::Value = serde_json::from_str(&j).expect("JSON");
    assert_eq!(v["x"], serde_json::json!({"a": 1, "b": 3}));
}

#[test]
fn checks_a_schema() {
    let sch = r##"{"$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
        "required": ["id"], "properties": {"n": {"type": "integer", "minimum": 3},
        "o": {"$ref": "other.json"}}}"##;
    let fetch: schema::Fetch = std::sync::Arc::new(|uri: &str| {
        if uri.ends_with("/other.json") {
            Ok("type: string".into())
        } else {
            Err(format!("no {uri}"))
        }
    });
    let base = Some("file:///dir/schema.json");
    let check = |text: &str, f| {
        let t = tree(text, f);
        schema::check(&t, sch, base, fetch.clone(), 100)
            .expect("a schema")
            .into_iter()
            .map(|p| t.path(p.node))
            .collect::<Vec<_>>()
    };
    assert_eq!(check("n: 1\no: 2\n", Format::Yaml), ["$", "$.n", "$.o"]);
    assert_eq!(check("id = 1\n[o]\nx = 1\n", Format::Toml), ["$.o"]);
    assert!(check(r#"{"id": 1, "n": 5}"#, Format::Json).is_empty());

    let named = |text: &str, f| schema::named(text, &tree(text, f));
    assert_eq!(
        named(
            "# yaml-language-server: $schema=./s.json\na: 1\n",
            Format::Yaml
        )
        .as_deref(),
        Some("./s.json")
    );
    assert_eq!(
        named("{\"$schema\": \"s.json\"}", Format::Json).as_deref(),
        Some("s.json")
    );
    assert_eq!(
        named("#:schema s.json\na = 1\n", Format::Toml).as_deref(),
        Some("s.json")
    );
}

#[test]
fn finds_the_node_at_the_caret() {
    for (text, f, needle, path) in [
        (JSON, Format::Json, "2, 3", "$.list[1]"),
        (YAML, Format::Yaml, "two\n  #", "$.list[0].b"),
        (TOML, Format::Toml, "1979", "$.owner.dob"),
        (TOML, Format::Toml, "a = 1", "$.item[1].sub.x.a"),
        (XML, Format::Xml, "bold<", "/r/m/b/text()"),
    ] {
        let t = tree(text, f);
        let i = text.find(needle).expect("there");
        assert_eq!(t.path(t.node_at(i)), path);
    }
}

#[test]
fn says_where_it_fails() {
    for (text, f, offset) in [
        ("{\"a\": 1 \"b\": 2}", Format::Json, 8),
        ("{\"a\": x}", Format::Json, 6),
        ("a = 1\na = 2\n", Format::Toml, 6),
        ("<a><b></a>", Format::Xml, 6),
        ("<a>x & y</a>", Format::Xml, 5),
    ] {
        assert_eq!(parse(text, f).expect_err("broken").offset, offset, "{text}");
    }
    assert!(parse("a: b: c\n", Format::Yaml).is_err());
    let deep = "[".repeat(100_000);
    for f in Format::ALL {
        assert!(parse(&deep, f).is_err());
    }
    let laughs = "a: &a [x,x,x,x,x,x,x,x,x]\nb: &b [*a,*a,*a,*a,*a,*a,*a,*a,*a]\n\
        c: &c [*b,*b,*b,*b,*b,*b,*b,*b,*b]\nd: &d [*c,*c,*c,*c,*c,*c,*c,*c,*c]\n\
        e: &e [*d,*d,*d,*d,*d,*d,*d,*d,*d]\nf: &f [*e,*e,*e,*e,*e,*e,*e,*e,*e]\n";
    let t = tree(laughs, Format::Yaml);
    assert!(t.data(t.root).is_err());
}

#[test]
fn json_lines_are_one_list() {
    let text = "{\"a\": 1}\n{\"a\": 2}\n";
    assert_eq!(found(text, Format::Json, "$[1].a"), ["$[1].a"]);
    assert!(parse("{} {}", Format::Json).is_err());
}

/// Found by the damaged files (crates/nex-damaged).
#[test]
fn damaged_text_does_not_panic() {
    let _ = nex_data::parse(
        "a:\n  - ? key\n    :- x: |\n      lin\n---\nb: 1\n",
        Format::Yaml,
    );
    let t = tree("<a/>", Format::Xml);
    assert!(nex_data::xpath::run(&t, "//a \u{1F468}").is_err());
}

/// Found by the fuzzer: each operator of a chain lies in the next one, and
/// some thousands of them ended the program.
#[test]
fn a_long_chain_of_operators_is_refused() {
    let tree = nex_data::parse("<a><b/></a>", nex_data::Format::Xml).unwrap();
    for op in ["+", "*", " or ", "|", "="] {
        let chain = |n| format!("//b{}", format!("{op}//b").repeat(n));
        assert!(nex_data::query::run(&tree, &chain(400)).is_ok(), "{op}");
        let error = nex_data::query::run(&tree, &chain(100_000)).err();
        assert!(error.is_some_and(|e| e.contains("too deeply")), "{op}");
    }
}

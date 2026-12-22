use super::*;
use crate::wiki::{build_vault, refs, Resolver, Stat, Target, Vault};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 24 December 2026, 10:00.
const NOW: i64 = 1_798_106_400;

fn vault() -> (Vault, Resolver) {
    let notes = [
        (
            "Books/Dune.md",
            "---\ntags: [book, sf/classic]\nauthor: \"[[Herbert]]\"\npages: 600\nstatus: done\nrating: 5\nread: true\n---\n",
        ),
        (
            "Books/Emma.md",
            "---\ntags: [book]\nauthor: \"[[Austen]]\"\npages: 450\nstatus: open\ndue: 2026-12-30\n---\n[[Dune]]",
        ),
        (
            "Books/Ulysses.md",
            "---\ntags: [book]\npages: 730\nstatus: open\ndue: 2026-12-01\n---\n",
        ),
        ("Herbert.md", "---\ncountry: USA\n---\nWrote [[Dune]]"),
        ("Home.md", "Reads [[Emma]] #book/list"),
    ];
    let path = |rel: &str| PathBuf::from(format!("/w/{rel}"));
    let resolver = Resolver::new(
        notes
            .iter()
            .map(|(rel, _)| Target {
                path: path(rel),
                rel: rel.to_string(),
            })
            .collect(),
    );
    let sources = notes
        .iter()
        .map(|(rel, text)| {
            (
                path(rel),
                rel.to_string(),
                Arc::new(refs(text)),
                Arc::new(crate::note_meta::parse(text)),
            )
        })
        .collect();
    let mut v = build_vault(sources, &resolver, 1);
    for (i, n) in v.notes.iter_mut().enumerate() {
        n.stat = Stat {
            size: Some(100 * (i as u64 + 1)),
            modified: Some(NOW - i as i64 * 86_400),
            created: None,
        };
    }
    (v, resolver)
}

fn output(lang: &str, src: &str) -> Output {
    let (v, r) = vault();
    let data = Data::new(&v, &r, NOW, Some(Path::new("/w/Home.md")));
    let q = parse(lang, src).unwrap_or_else(|e| panic!("{src}: {e}"));
    run(&q[0], &data)
}

/// The rows as texts, cells joined by `|`; a group as `= key`.
fn rows(lang: &str, src: &str) -> Vec<String> {
    let out = output(lang, src);
    let mut lines = Vec::new();
    for g in &out.groups {
        if let Some(k) = &g.key {
            lines.push(format!("= {}", k.text()));
        }
        for r in &g.rows {
            let cells: Vec<String> = r.cells.iter().map(Value::text).collect();
            lines.push(cells.join("|"));
        }
    }
    lines
}

fn dql(src: &str) -> Vec<String> {
    rows("dataview", src)
}

/// One value, for the note Dune.
fn eval(e: &str) -> String {
    let src = format!("TABLE WITHOUT ID {e} WHERE file.name = \"Dune\"");
    dql(&src).join("\n")
}

#[test]
fn tables() {
    assert_eq!(
        dql("TABLE pages, author FROM #book AND \"Books\" WHERE status = \"open\" SORT pages DESC"),
        ["Ulysses|730|", "Emma|450|Austen"]
    );
    assert_eq!(
        dql("table without id file.link as Book, pages / 100\nfrom \"books\"\nsort file.name\nlimit 2"),
        ["Dune|6", "Emma|4.5"]
    );
    let out = output(
        "dataview",
        "TABLE pages AS \"Length\", pages + 1 FROM \"Books\" LIMIT 1",
    );
    assert_eq!(out.total, 3);
    assert_eq!(
        out.columns,
        [
            ("File".into(), None),
            ("Length".into(), Some("pages".into())),
            ("pages + 1".into(), None)
        ]
    );
}

#[test]
fn sources() {
    let files = |from: &str| dql(&format!("LIST FROM {from} SORT file.name")).join(" ");
    assert_eq!(files("#book"), "Dune Emma Home Ulysses");
    assert_eq!(files("#sf"), "Dune");
    assert_eq!(files("#book AND -\"Books\""), "Home");
    assert_eq!(files("[[Dune]]"), "Emma Herbert");
    assert_eq!(files("outgoing([[]])"), "Emma");
    assert_eq!(files("[[Dune]] or #sf"), "Dune Emma Herbert");
    assert_eq!(files("\"Books/Emma\""), "Emma");
    assert_eq!(files("!(#book or [[Dune]])"), "");
    assert_eq!(files("outgoing([[Home]])"), "Emma");
}

#[test]
fn dates() {
    // a note without the date is not before it
    assert_eq!(dql("LIST WHERE due < date(today)"), ["Ulysses"]);
    assert_eq!(
        dql("LIST WHERE due <= date(today) + dur(1 week) and due > now()"),
        ["Emma"]
    );
    assert_eq!(
        dql("LIST due WHERE due SORT due"),
        ["Ulysses|2026-12-01", "Emma|2026-12-30"]
    );
    assert_eq!(
        eval("dateformat(date(today), \"dddd d MMMM yyyy\")"),
        "Thursday 24 December 2026"
    );
    assert_eq!(eval("(date(2026-12-30) - date(today)).days"), "6");
    assert_eq!(eval("date(eom)"), "2026-12-31");
    assert_eq!(eval("date(sow)"), "2026-12-21");
    assert_eq!(eval("date(2026-12-24).weekday"), "4");
    assert_eq!(eval("date(yesterday).relative()"), "yesterday");
    assert_eq!(eval("date(2024-02-29) + dur(1 year)"), "2025-02-28");
}

#[test]
fn groups() {
    assert_eq!(
        dql("TABLE pages FROM \"Books\" SORT pages GROUP BY status"),
        ["= done", "Dune|600", "= open", "Emma|450", "Ulysses|730"]
    );
    // a line for each group
    assert_eq!(
        dql("TABLE length(rows) AS Notes, sum(rows.pages) FROM \"Books\" GROUP BY status SORT length(rows) DESC"),
        ["open|2|1180", "done|1|600"]
    );
    // under each of its tags, and those without one last
    assert_eq!(
        dql("LIST GROUP BY file.tags SORT file.name"),
        [
            "= #book",
            "Dune",
            "Emma",
            "Ulysses",
            "= #book/list",
            "Home",
            "= #sf/classic",
            "Dune",
            "= ",
            "Herbert"
        ]
    );
    assert_eq!(
        dql("TABLE WITHOUT ID tag, pages FROM #sf FLATTEN file.tags AS tag"),
        ["#book|600", "#sf/classic|600"]
    );
}

#[test]
fn functions() {
    assert_eq!(eval("contains(file.tags, \"#sf\")"), "true");
    assert_eq!(eval("contains(file.tags, \"sf\")"), "false");
    assert_eq!(eval("contains(author, \"Herb\")"), "true");
    assert_eq!(eval("author = [[Herbert]]"), "true");
    // through the link, into that note
    assert_eq!(eval("author.country"), "USA");
    assert_eq!(eval("choice(rating > 4, \"★\", \"\")"), "★");
    assert_eq!(eval("default(missing, \"none\")"), "none");
    assert_eq!(eval("round(pages / 7, 2)"), "85.71");
    assert_eq!(eval("join(sort(list(3, 1, 2)), \"-\")"), "1-2-3");
    assert_eq!(eval("regexmatch(\"D.*e\", file.name)"), "true");
    assert_eq!(eval("average(list(1, 2, 6))"), "3");
    assert_eq!(eval("pages / 0"), "");
    assert_eq!(eval("slice(file.name, 0, -1)"), "Dun");
    assert_eq!(eval("file.inlinks"), "Emma, Herbert");
    assert_eq!(eval("-pages + 1"), "-599");
    // numbers far out of range don't overflow
    assert_eq!(
        eval("date(today) + dur(900000000 years) * 99999999"),
        eval("date(today) + dur(900000000 years) * 9")
    );
}

#[test]
fn searches() {
    assert_eq!(rows("query", "#book status:open"), ["Emma", "Ulysses"]);
    assert_eq!(rows("query", "LIST FROM #sf"), ["Dune"]);
}

#[test]
fn bases() {
    let src = "filters:\n  and:\n    - file.inFolder(\"Books\")\n    - status != \"done\"\nformulas:\n  long: if(pages > 500, \"long\", \"short\")\n  loop: formula.loop\nviews:\n  - type: table\n    order: [file.name, pages, formula.long, formula.loop]\n    sort:\n      - property: pages\n        direction: DESC\n";
    assert_eq!(rows("base", src), ["Ulysses|730|long|", "Emma|450|short|"]);
    let out = output("base", src);
    assert_eq!(out.columns[1].1.as_deref(), Some("pages"));
    let f = |f: &str| rows("base", &format!("filters: '{f}'\n")).join(" ");
    assert_eq!(f("file.hasTag(\"sf\", \"nope\")"), "Dune");
    assert_eq!(f("due < today() && due > today() - \"1 month\""), "Ulysses");
    assert_eq!(
        f("file.hasLink(\"Dune\") && !file.inFolder(\"Books\")"),
        "Herbert"
    );
    assert_eq!(f("author == link(\"Austen\")"), "Emma");
    assert_eq!(f("this.file.hasLink(file.file)"), "Emma");
}

#[test]
fn errors_name_the_line() {
    let e = |l: &str, s: &str| parse(l, s).unwrap_err();
    assert_eq!(
        e("dataview", "TABLE a\nFROM #x\nWHERE nope(a)"),
        "Line 3: There is no function nope()"
    );
    assert!(e("dataview", "TASK").contains("Only TABLE"));
    assert!(e("dataview", "TABLE length(rows)").contains("GROUP BY"));
    assert!(e("dataview", "LIST FROM").contains("missing at the end"));
    assert!(e("dataview", "LIST WHERE a = 1 b").contains("not \"b\""));
    assert!(e("dataview", "").contains("TABLE, LIST or CARDS"));
}

#[test]
fn copies() {
    let out = output(
        "dataview",
        "TABLE author, status + \"|,\" AS s FROM #sf GROUP BY read",
    );
    assert_eq!(
        ui::to_markdown(&out),
        "| read | File | author | s |\n| --- | --- | --- | --- |\n| true | [[Books/Dune.md\\|Dune]] | [[Herbert]] | done\\|, |\n"
    );
    assert_eq!(
        ui::to_csv(&out),
        "read,File,author,s\ntrue,Dune,Herbert,\"done|,\"\n"
    );
}

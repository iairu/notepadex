use super::site::{address, make, slug, without_comments, Content, Job, Options, Site, Source};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const HOME: &str = "# Home\n\nStart with [[Garden]], [[Garden#Second Bed|the bed]] and [the trip](Travel/Lisbon.md#food).\n\
    Not written: [[Nowhere]]. Private: [[Diary]] and ![[Diary]] and [mine](Diary.md). %%do not tell%%\n\n\
    #home ==marked== https://example.com/a_(b). [bad](javascript:alert(1)) [here](#home)\n\n\
    > [!tip]- Water *early*\n> in the morning\n\n> [!warning]\n> Careful\n\n\
    ![[Garden#Second Bed]]\n\n![[pic.png|120]] ![Sound](files/rec%20a.ogg) [paper](files/paper.pdf)\n\n\
    ```rust\nfn main() { let a = \"%%kept%%\"; }\n```\n\n\
    ```dataview\nTABLE status FROM #garden\n```\n\n```mermaid\ngraph TD\n  Seed --> Plant\n```\n\n<script>alert(2)</script>\n\n$x^2$\n";
const GARDEN: &str = "---\ntitle: The Garden\ntags: [garden]\nstatus: growing\nsecret: FAKE SECRET\n---\n\nText[^1] ![[Home]]\n\n## First Bed\n\nBeans\n\n## Second Bed\n\nPeas, back to [[Home]] and [[#First Bed]]\n\n[^1]: A note\n";
const CANVAS: &str = r##"{"nodes":[
    {"id":"a","type":"text","text":"Read [[Garden]] <b>x</b>","x":-100,"y":0,"width":200,"height":80,"color":"4"},
    {"id":"b","type":"file","file":"Travel/Lisbon.md","x":300,"y":0,"width":200,"height":200},
    {"id":"c","type":"file","file":"Diary.md","x":300,"y":300,"width":200,"height":200},
    {"id":"g","type":"group","label":"Plans","x":-120,"y":-40,"width":300,"height":200}],
    "edges":[{"id":"e","fromNode":"a","toNode":"b","label":"then"}]}"##;

fn notes() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("Home.md", HOME.as_bytes()),
        ("Garden.md", GARDEN.as_bytes()),
        (
            "Diary.md",
            b"---\npublish: false\ntags: [garden]\nstatus: hidden\n---\nDear diary [x](files/private.png)",
        ),
        (
            "Travel/Lisbon.md",
            b"---\npublish: true\n---\n#travel [[Garden]] [up](../Home.md)\n\n## Food\n\nFish\n",
        ),
        ("Travel/Board.canvas", CANVAS.as_bytes()),
        ("Travel/K\u{f4}\u{161}.txt", b"plain <b> [[Home]]\n"),
        ("pic.png", b"png"),
        ("files/rec a.ogg", b"ogg"),
        ("files/paper.pdf", b"pdf"),
        ("files/private.png", b"no"),
        ("unused.zip", b"no"),
        (".hidden/x.md", b"no"),
    ]
}

fn website(notes: &[(&str, &[u8])], options: &Options) -> Result<Site, String> {
    let dir = Path::new("/vault");
    let files: Vec<Source> = notes
        .iter()
        .map(|(rel, _)| Source {
            path: dir.join(rel),
            rel: rel.to_string(),
            stat: Default::default(),
        })
        .collect();
    let bytes: HashMap<PathBuf, Vec<u8>> = notes
        .iter()
        .map(|(rel, b)| (dir.join(rel), b.to_vec()))
        .collect();
    make(&Job {
        files: &files,
        read: &|p| Ok(bytes[p].clone()),
        options,
        now: 0,
        progress: &|_, _| true,
    })
}

fn text(site: &Site, url: &str) -> String {
    match site.files.iter().find(|(u, _)| u == url) {
        Some((_, Content::Data(d))) => String::from_utf8(d.clone()).unwrap(),
        _ => panic!(
            "no {url} in {:?}",
            site.files.iter().map(|f| &f.0).collect::<Vec<_>>()
        ),
    }
}

/// What must be in a page, and what must not.
fn check(page: &str, has: &[&str], not: &[&str]) {
    for h in has {
        assert!(page.contains(h), "no {h}\n{page}");
    }
    for n in not {
        assert!(!page.contains(n), "{n} is there\n{page}");
    }
}

#[test]
fn addresses() {
    assert_eq!(slug("My Note, 2nd (new)"), "my-note-2nd-new");
    assert_eq!(slug("Ko\u{161}ice"), "kosice");
    assert_eq!(slug("Kos\u{30c}ice"), "kosice");
    assert_eq!(slug("../.."), "note");
    assert_eq!(slug("CON"), "con-");
    assert_eq!(slug("日本 語"), "日本-語");
    assert_eq!(address("A b/C.d.md", Some("html")), "a-b/c-d.html");
    assert_eq!(address("x/Photo.JPG", None), "x/photo.jpg");
}

#[test]
fn comments_are_for_the_writer() {
    assert_eq!(
        without_comments("a %%b%% c\n%%\nd\n```\n%%\ne"),
        "a  c\n\ne"
    );
    let code = "```\n%% a %%\n```\n`%%b%%` 100%% sure\n";
    assert_eq!(without_comments(code), code);
}

#[test]
fn a_website_of_notes() {
    let site = website(
        &notes(),
        &Options {
            title: "My <Notes>".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!((site.pages, site.attachments, site.left_out), (5, 3, 1));
    assert_eq!(site.warnings, Vec::<String>::new());
    let home = text(&site, "index.html");
    check(
        &home,
        &[
            "<title>My &lt;Notes&gt;</title>",
            "<a href=\"garden.html\">Garden</a>",
            "<a href=\"garden.html#second-bed\">the bed</a>",
            "<a href=\"travel/lisbon.html#food\">the trip</a>",
            "Not written: Nowhere.",
            "<p><a href=\"tags.html#tag-home\">#home</a> <mark>",
            "<mark>marked</mark>",
            "<a href=\"https://example.com/a_(b)\">https://example.com/a_(b)</a>.",
            "markdown-alert-tip",
            "<p>Water <em>early</em></p>",
            "<p>in the morning</p>",
            "class=\"nx-embed\"",
            "id=\"e1-second-bed\"",
            "<img src=\"files/pic.png\" alt=\"pic\" width=\"120\"",
            "<audio controls preload=\"none\" src=\"files/files/rec-a.ogg\"",
            "<a href=\"files/files/paper.pdf\">paper</a>",
            "hl-k",
            "%%kept%%",
            "growing",
            "assets/diagram-",
            "<math",
            "Linked from",
        ],
        &[
            "tell",
            "javascript:",
            "alert(2)",
            "diary.html",
            "Dear",
            "hidden</td>",
            "<h1>Home</h1>\n<h1",
            // (by way of a note shown on it only)
            ">Board</a></li>",
        ],
    );
    let garden = text(&site, "garden.html");
    check(
        &garden,
        &[
            "<h1>The Garden</h1>",
            "href=\"#first-bed\"",
            "href=\"index.html\"",
            "footnote",
        ],
        &["FAKE SECRET"],
    );
    let board = text(&site, "travel/board.html");
    check(
        &board,
        &[
            "href=\"../garden.html\"",
            "href=\"../travel/lisbon.html\"",
            "Fish",
            "--card:#08b94e",
            ">then<",
            "Plans",
        ],
        &["Dear", "Diary"],
    );
    let plain = text(&site, "travel/kos.html");
    check(
        &plain,
        &["plain &lt;b&gt; <a href=\"../index.html\">Home</a>"],
        &[],
    );
    // nothing of what stays at home is in any file
    for (url, content) in &site.files {
        assert!(!url.contains("private") && !url.contains("unused"), "{url}");
        if let Content::Data(d) = content {
            let t = String::from_utf8_lossy(d);
            assert!(
                !t.contains("Dear diary") && !t.contains("FAKE SECRET"),
                "{url}"
            );
            assert!(!t.contains("do not tell") && !t.contains("/vault"), "{url}");
        }
    }
    check(
        &text(&site, "tags.html"),
        &["id=\"tag-garden\"", "id=\"tag-travel\""],
        &["Diary"],
    );
    check(
        &text(&site, "notes.html"),
        &["<h2>Travel</h2>", "travel/board.html"],
        &[],
    );
    for script in ["pages", "search", "graph"] {
        let js = text(&site, &format!("assets/{script}.js"));
        let json = js
            .split_once('=')
            .unwrap()
            .1
            .trim_end()
            .trim_end_matches(';');
        serde_json::from_str::<serde_json::Value>(json).unwrap();
    }
}

#[test]
fn every_link_leads_somewhere() {
    let site = website(&notes(), &Options::default()).unwrap();
    let all: Vec<&str> = site.files.iter().map(|(u, _)| u.as_str()).collect();
    let mut seen = 0;
    for (url, content) in &site.files {
        let (Content::Data(d), true) = (content, url.ends_with(".html")) else {
            continue;
        };
        let page = String::from_utf8_lossy(d);
        for part in page.split(['<', ' ']) {
            let link = ["href=\"", "src=\"", "srcset=\""]
                .iter()
                .find_map(|p| part.strip_prefix(p));
            let Some(link) = link.and_then(|l| l.split('"').next()) else {
                continue;
            };
            if link.starts_with("http") {
                continue;
            }
            let (path, place) = link.split_once('#').unwrap_or((link, ""));
            let to = if path.is_empty() {
                PathBuf::from(url)
            } else {
                crate::wiki::join(Path::new(url).parent().unwrap(), &super::page::decode(path))
            };
            let to = to.to_string_lossy().replace('\\', "/");
            assert!(all.contains(&&*to), "{url}: {link}");
            if !place.is_empty() {
                assert!(
                    text(&site, &to).contains(&format!("id=\"{place}\"")),
                    "{url}: {link}"
                );
            }
            seen += 1;
        }
    }
    assert!(seen > 80, "{seen}");
}

#[test]
fn only_what_is_marked() {
    let options = Options {
        marked_only: true,
        ..Default::default()
    };
    let site = website(&notes(), &options).unwrap();
    // the board is linked from nowhere
    assert_eq!((site.pages, site.left_out), (1, 4));
    check(
        &text(&site, "travel/lisbon.html"),
        &["Fish"],
        &["garden.html"],
    );
    check(&text(&site, "index.html"), &["Lisbon"], &["Garden"]);
    let none = website(&[("a.md", b"x")], &options).unwrap_err();
    assert!(none.contains("publish: true"), "{none}");
}

#[test]
fn names_that_are_taken_and_a_board_of_lanes() {
    let kanban = b"---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] Sow\n\n## Done\n\n**Complete**\n- [x] Dig\n\n***\n\n## Archive\n\n- [x] Old card\n";
    let list: &[(&str, &[u8])] = &[
        ("notes.md", b"one ![[notes 2]]"),
        ("notes 2.md", b"two ![[notes]] ![[missing.png]]"),
        ("Tags.md", b"three"),
        ("a b.md", b"4"),
        ("a-b.md", b"5"),
        ("Board.md", kanban),
    ];
    let options = Options {
        home: "Tags.md".into(),
        ..Default::default()
    };
    let site = website(list, &options).unwrap();
    let mut urls: Vec<&str> = site.files.iter().map(|(u, _)| u.as_str()).collect();
    let count = urls.len();
    urls.sort_unstable();
    urls.dedup();
    assert_eq!(urls.len(), count);
    check(&text(&site, "index.html"), &["three"], &[]);
    check(&text(&site, "a-b-2.html"), &["5"], &[]);
    check(
        &text(&site, "board.html"),
        &["nx-lane", "Sow", "Dig"],
        &["Old card", "Complete"],
    );
    assert_eq!(site.warnings.len(), 1, "{:?}", site.warnings);
}

#[cfg(not(target_arch = "wasm32"))]
mod on_disk {
    use super::super::{on_disk, Choice, Progress, LIST};
    use std::path::{Path, PathBuf};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-publish-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes/sub")).unwrap();
        for (name, text) in [
            ("notes/Home.md", "[[Two]] ![](p.png)"),
            ("notes/sub/Two.md", "two"),
            ("notes/p.png", "picture"),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        dir
    }

    fn publish(dir: &Path, target: &Path) -> Result<super::super::Done, String> {
        let choice = Choice {
            folder: dir.join("notes").display().to_string(),
            target: target.display().to_string(),
            ..Default::default()
        };
        on_disk(&dir.join("notes"), &choice, &Progress::default(), 0)
    }

    #[test]
    fn again_removes_what_is_gone_and_only_that() {
        let dir = folder("again");
        // inside the notes: the website is no note the next time
        let target = dir.join("notes/site");
        assert_eq!(publish(&dir, &target).unwrap().pages, 2);
        assert_eq!(
            std::fs::read(target.join("files/p.png")).unwrap(),
            b"picture"
        );
        std::fs::write(target.join("CNAME"), "example.com").unwrap();
        std::fs::remove_file(dir.join("notes/sub/Two.md")).unwrap();
        std::fs::write(dir.join("notes/Home.md"), "# Changed").unwrap();
        let d = publish(&dir, &target).unwrap();
        assert_eq!((d.pages, d.attachments), (1, 0));
        assert!(!target.join("sub").exists() && !target.join("files").exists());
        assert!(target.join("CNAME").exists());
        let home = std::fs::read_to_string(target.join("index.html")).unwrap();
        assert!(home.contains("Changed"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn never_over_other_files() {
        let dir = folder("other");
        let target = dir.join("site");
        std::fs::create_dir_all(target.join("assets")).unwrap();
        std::fs::write(target.join("index.html"), "mine").unwrap();
        let e = publish(&dir, &target).err().unwrap();
        assert!(e.contains("index.html"), "{e}");
        let all = std::fs::read_dir(&target).unwrap().count();
        assert_eq!(all, 2, "nothing was written");
        assert_eq!(std::fs::read(target.join("index.html")).unwrap(), b"mine");
        // a list that names files outside of the website
        std::fs::remove_file(target.join("index.html")).unwrap();
        let list = "[\"../notes/p.png\", \"/etc/x\", \"old.html\", \"assets/site.json\"]";
        std::fs::write(target.join(LIST), list).unwrap();
        std::fs::write(target.join("old.html"), "old").unwrap();
        publish(&dir, &target).unwrap();
        assert!(dir.join("notes/p.png").exists() && !target.join("old.html").exists());
        // the folder of the notes itself
        assert!(publish(&dir, &dir.join("notes")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

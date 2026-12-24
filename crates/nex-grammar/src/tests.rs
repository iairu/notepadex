use super::*;

/// The remarks about `text`, and what each marks in it.
fn remarks(text: &str, format: Format) -> Vec<(String, String)> {
    let mut checker = Checker::new(Options::default());
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    for block in blocks(text, format) {
        for issue in checker.check(&block) {
            let i = block.place(&issue).unwrap();
            out.push((i.rule, chars[i.start..i.end].iter().collect()));
        }
    }
    out
}

fn texts(text: &str, format: Format) -> Vec<String> {
    blocks(text, format).into_iter().map(|b| b.text).collect()
}

#[test]
fn finds_mistakes_but_no_spelling() {
    let found = remarks(
        "She bought an car and and a bike. He should of recieved it.",
        Format::Plain,
    );
    let marked: Vec<&str> = found.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(marked, ["an", "and and", "should of"], "{found:?}");
}

#[test]
fn leaves_other_languages_alone() {
    let german = "Der Hund läuft durch den Garten und die die Katze schläft auf dem Sofa.";
    assert!(remarks(german, Format::Plain).is_empty());
}

#[test]
fn a_fix_goes_to_its_place() {
    let text = "# A title of this\n\n> This is *really* an test of it.\n";
    let mut checker = Checker::new(Options::default());
    let all = blocks(text, Format::Markdown);
    let (block, issue) = all
        .iter()
        .find_map(|b| Some((b, checker.check(b).into_iter().find(|i| i.rule == "AnA")?)))
        .unwrap();
    let issue = block.place(&issue).unwrap();
    let fix = &issue.fixes[0];
    let mut chars: Vec<char> = text.chars().collect();
    chars.splice(fix.start..fix.end, fix.text.chars());
    let new: String = chars.into_iter().collect();
    assert_eq!(new, text.replace("an test", "a test"));
}

#[test]
fn a_fix_leaves_comment_marks_alone() {
    let lines: Vec<Line> = [
        "// This comment goes on for quite a while and then the",
        "// the word is there again.",
    ]
    .iter()
    .scan(0, |start, t| {
        let n = t.chars().count();
        let line = Line {
            text: t.to_string(),
            start: *start,
            ranges: vec![(0, n)],
        };
        *start += n + 1;
        Some(line)
    })
    .collect();
    let all = code_blocks(&lines);
    assert_eq!(all.len(), 1);
    let mut checker = Checker::new(Options::default());
    let found = checker.check(&all[0]);
    let twice = found.iter().find(|i| i.rule == "RepeatedWords").unwrap();
    assert!(!twice.fixes.is_empty());
    assert!(all[0].place(twice).unwrap().fixes.is_empty());
}

#[test]
fn markdown_without_code() {
    let text = "---\ntitle: not this one\n---\n# The first heading\nA long line of text here\nthat goes on.\n\n```sh\nnot this code\n```\n\n- one item of three\n  with more\n- another item is here\n\n| a table is not |\n\nCosts $x + y$ in all.\n";
    assert_eq!(
        texts(text, Format::Markdown),
        [
            "The first heading",
            "A long line of text here\nthat goes on.",
            "one item of three\nwith more",
            "another item is here",
            "Costs \u{FFFC} in all.",
        ]
    );
}

#[test]
fn html_without_tags() {
    let text = "<style>p { a: b c d }</style><p title=\"a > b\">This is <b>bold</b> text,\n  with <code>a b c</code> in it.</p><p>And another&nbsp;one here.</p>";
    assert_eq!(
        texts(text, Format::Html),
        [
            "This is bold text,\nwith \u{FFFC} in it.",
            "And another one here."
        ]
    );
}

#[test]
fn latex_without_commands() {
    let text = "\\documentclass[a4paper]{article}\n\\begin{document}\n\\section{The first part here}\nThis is \\emph{very} important~\\cite{knuth}. % not this comment here\nIt is $x$ long\\footnote{With a note here.} and ends.\n\n\\begin{equation}\na b c d\n\\end{equation}\n\\end{document}\n";
    assert_eq!(
        texts(text, Format::Latex),
        [
            "The first part here",
            "This is very important \u{FFFC}.\nIt is \u{FFFC} long and ends.",
            "With a note here.",
        ]
    );
}

#[test]
fn names_are_no_words() {
    assert_eq!(
        texts(
            "Open main.rs and/or call run_it() in crates/app/src now, e.g. here.",
            Format::Plain
        ),
        ["Open \u{FFFC} and/or call \u{FFFC} in \u{FFFC} now, e.g. here."]
    );
}

#[test]
fn every_rule_is_listed_and_can_be_turned_off() {
    let all = rules();
    assert!(all.len() > 500, "{}", all.len());
    assert!(all
        .iter()
        .all(|r| !r.label.is_empty() && r.name != "SpellCheck"));
    let mut options = Options::default();
    options.off.insert("AnA".into());
    let mut checker = Checker::new(options);
    let block = &blocks("She bought an car yesterday.", Format::Plain)[0];
    assert!(checker.check(block).iter().all(|i| i.rule != "AnA"));
}

#[test]
fn wordy_and_redundant_phrases() {
    let text = "In order to win, we need a free\ngift. Run `in order to` now.";
    let found = remarks(text, Format::Markdown);
    let of = |rule: &str| -> Vec<&str> {
        let hits = found.iter().filter(|f| f.0 == rule);
        hits.map(|f| f.1.as_str()).collect()
    };
    assert_eq!(of(style::WORDY), ["In order to"]);
    assert_eq!(of(style::REDUNDANT), ["free\ngift"]);
    let chars: Vec<char> = "It was not read by them.".chars().collect();
    let all = style::check(&chars, |name| name == style::PASSIVE);
    assert_eq!((all[0].start, all[0].end), (3, 15));
}

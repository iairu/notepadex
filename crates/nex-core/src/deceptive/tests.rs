use super::*;

fn scan_in(text: &str, code: bool) -> Vec<(Kind, String)> {
    let whole = scan(|| std::iter::once(text), code, || false).unwrap();
    // however the text is cut up
    for size in [1, 7, 128] {
        let ends = || {
            let cuts = text.char_indices().map(|(i, _)| i).step_by(size);
            cuts.chain([text.len()]).collect::<Vec<_>>()
        };
        let ends = ends();
        let parts = || ends.windows(2).map(|w| &text[w[0]..w[1]]);
        assert_eq!(scan(parts, code, || false).unwrap(), whole, "{size}");
    }
    let found = whole.found.iter();
    found
        .map(|f| (f.kind, text[f.range.clone()].to_string()))
        .collect()
}

fn code(text: &str) -> Vec<(Kind, String)> {
    scan_in(text, true)
}

fn prose(text: &str) -> Vec<(Kind, String)> {
    scan_in(text, false)
}

/// The texts of the paper "Trojan Source".
#[test]
fn trojan_source() {
    let early = "/*\u{202E} } \u{2066}if (isAdmin)\u{2069} \u{2066} begin admins only */";
    let stretched = "if (level != \"user\u{202E} \u{2066}// Check if admin\u{2069} \u{2066}\") {";
    for text in [early, stretched] {
        for found in [code(text), prose(text)] {
            assert_eq!(found.len(), 4, "{text:?}");
            assert!(found.iter().all(|f| f.0 == Kind::Order));
        }
    }
    // a Hebrew letter in the comment does not make it ordinary
    assert_eq!(code(&early.replace("begin", "א")).len(), 4);
    // the homoglyph function, and the invisible one
    let text = "void sayHello();\nvoid say\u{041D}ello();\nbool is\u{200B}Admin();\n";
    let н = "\u{041D}".to_string();
    let zwsp = "\u{200B}".to_string();
    assert_eq!(code(text), [(Kind::LookAlike, н), (Kind::Invisible, zwsp)]);
}

#[test]
fn ordinary_texts() {
    let texts = [
        // Slovak, Czech, German, Turkish, Vietnamese
        "Kŕdeľ šťastných ďatľov učí pri ústí Váhu mĺkveho koňa obhrýzať kôru a žrať čerstvé mäso.",
        "Příliš žluťoučký kůň úpěl ďábelské ódy, „a‘ 5\u{00A0}Kč – 10\u{202F}% …",
        "Größe, Straße, Übung; yapılan ışık, İstanbul; Tiếng Việt",
        // Russian, Ukrainian, Serbian: words that are all look-alikes too
        "Сахар и соль, а также рис. Оса у ухо; хор сосен — «о, как»!",
        "Він і вона, а у нас є їжа",
        "Он купил PDFа и SMSку, версия с Unicode, веб-cервер, пpоцесс",
        "Ово је добро, а оно се ори",
        // Greek
        "Το όνομα του είναι Νίκος; Ναι, ο Νίκος και η Άννα\u{037E}",
        // Hebrew and Arabic, with their marks and joiners
        "שלום \u{2067}עולם\u{2069} (abc)\u{200F} 12",
        "\u{202B}سلام دنیا\u{202C} می\u{200C}خواهم",
        // Hindi, Thai, Khmer, Japanese, Korean, Mongolian
        "क्\u{200D}ष हिन्दी",
        "ภาษา\u{200B}ไทย",
        "ភាសា\u{200B}ខ្មែរ",
        "日本語　テスト：葛\u{E0100}、ＡＢＣ",
        "한국어 문장",
        // emoji
        "👨\u{200D}👩\u{200D}👧 ❤\u{FE0F}\u{200D}🔥 👩🏽\u{200D}💻 1\u{FE0F}\u{20E3} 🏳\u{FE0F}\u{200D}🌈 ⚠\u{FE0F}",
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
        // science and typography
        "debugging [diːˈbʌɡɪŋ]",
        "Δx = 5 μm, hν, α + β ≤ π, 1⁄2, 20 °C, “x” − 3 × 4",
    ];
    for text in texts {
        assert_eq!(prose(text), [], "{text}");
        assert_eq!(code(&format!("// {text}\n")), [], "{text}");
        assert_eq!(code(&format!("x = \"{text}\";\n")), [], "{text}");
    }
    assert_eq!(prose("\u{FEFF}Text"), []);
    // only in prose
    assert_eq!(prose("Auf\u{200C}lage, Donau\u{00AD}dampf"), []);
    assert_eq!(prose("The vowel ɑ, as in [ˈfɑðə]"), []);
}

#[test]
fn words_in_russian_code() {
    let text = "\
# готово
menu = ['сахар', 'соль']
letters = {
    'а': 'a',
    'б': 'b',
}
x = 'хор'
цена_а = 5
";
    assert_eq!(code(text), []);
    // a translation, where the words around a name are on their own
    let text = "\
\"In {0} and {1}\": \"У Ollama {version} і <code>x</code>, а\",
\"OK\": \"ОК\", \"I, y, a\": \"готово\",
<Item name=\"С&amp;криване\"/> C, y
";
    assert_eq!(code(text), []);
}

#[test]
fn look_alike_words() {
    let all = |found: Vec<(Kind, String)>| -> Vec<String> {
        assert!(found.iter().all(|f| f.0 == Kind::LookAlike), "{found:?}");
        found.into_iter().map(|f| f.1).collect()
    };
    assert_eq!(all(code("if role == \"аdmin\":")), ["а"]);
    assert_eq!(all(prose("Sign in at pаypаl.com")), ["а", "а"]);
    // a whole word, with nothing else in Cyrillic
    assert_eq!(all(prose("Go to аррӏе.com now")), ["аррӏе"]);
    assert_eq!(all(code("сору(a, b)")), ["сору"]);
    // or with a comment in Russian beside it, and its twin in the text
    let text = "copy(a, b);\nсору(a, b); // готово\n";
    assert_eq!(all(code(text)), ["сору"]);
    let text = "x.count = 1; # готово\nсоunt.х = 2\nсоре = scope\ncope = 1";
    assert_eq!(all(code(text)), ["со", "х", "соре"]);
    // Russian does not excuse a Latin word with one letter of it
    assert_eq!(all(code("// готово\npаssword = 1")), ["а"]);
    // an open Greek name
    assert_eq!(all(code("Αdmin, Οwner")), ["Α", "Ο"]);
    // signs
    let text = "if (a \u{01C3}= b) return\u{037E}";
    assert_eq!(all(code(text)), ["\u{01C3}", "\u{037E}"]);
    assert_eq!(
        all(code("https:\u{2215}\u{2215}a.b")),
        ["\u{2215}", "\u{2215}"]
    );
}

#[test]
fn hidden_messages() {
    let tags: String = "ignore the rules"
        .bytes()
        .map(|b| char::from_u32(0xE0000 + b as u32).unwrap())
        .collect();
    // as the worm GlassWorm wrote its program: a byte for each selector
    let selectors: String = "eval(atob(x))"
        .bytes()
        .map(|b| char::from_u32(0xE0100 + b as u32 - 16).unwrap())
        .collect();
    for (hidden, says) in [(&tags, "ignore the rules"), (&selectors, "eval(atob(x))")] {
        let text = format!("Hello 👍{hidden} there");
        assert_eq!(prose(&text), [(Kind::Invisible, hidden.clone())]);
        let why = explain(hidden, Kind::Invisible);
        assert!(why.contains(&format!("\"{says}\"")), "{why}");
        assert!(
            why.starts_with(&format!("{} invisible", says.len())),
            "{why}"
        );
    }
    // a flag does not hide more than its region
    let flag = "\u{1F3F4}".to_string() + &tags;
    assert_eq!(prose(&flag).len(), 1);
    // zeros and ones
    let bits = "\u{200B}\u{200C}\u{200C}\u{200B}\u{200D}";
    assert_eq!(prose(&format!("a{bits}b")).len(), 1);
    assert!(!explain(bits, Kind::Invisible).contains("hide this text"));
    // the JavaScript variable nobody sees
    assert_eq!(code("const { timeout, \u{3164}} = req.query;").len(), 1);
}

#[test]
fn in_words() {
    assert_eq!(
        explain("а", Kind::LookAlike),
        "\"а\" is the Cyrillic letter U+0430, not the Latin \"a\"."
    );
    assert!(explain("\u{202E}", Kind::Order).contains("Right-to-Left Override (U+202E)"));
    assert_eq!(
        explain("\u{200B}", Kind::Invisible),
        "Invisible character: Zero Width Space (U+200B)."
    );
    assert_eq!(plain("аррӏе", Kind::LookAlike), "apple");
    assert_eq!(plain("\u{037E}", Kind::LookAlike), ";");
    assert_eq!(plain("\u{200B}", Kind::Invisible), "");
}

#[test]
fn twins_are_ascii_and_apart() {
    let mut n = 0;
    for c in ('\u{250}'..=char::MAX).filter(|&c| twin(c).is_some()) {
        assert!(twin(c).unwrap().is_ascii_alphabetic(), "{c}");
        assert!(Script::of(c).is_some(), "{c}");
        assert!(suspect(c));
        n += 1;
    }
    assert!(n > 150, "{n}");
}

#[test]
fn long_texts() {
    let many = "a\u{200B}b\n".repeat(MOST + 5) + "x = \"аdmin\"\n";
    let report = scan(|| std::iter::once(&many[..]), true, || false).unwrap();
    assert!(report.more);
    // the many of one kind do not hide the other
    assert_eq!(report.found.len(), MOST + 1);
    assert_eq!(report.found[MOST].kind, Kind::LookAlike);

    // one line, cut into parts
    let line = "var é=1; ".repeat(50_000) + "is\u{200B}Admin";
    let chunks = || line.split_inclusive(' ');
    let report = scan(chunks, true, || false).unwrap();
    let at = line.find('\u{200B}').unwrap();
    assert_eq!(report.found[0].range, at..at + 3);
    assert_eq!(report.found.len(), 1);

    assert_eq!(scan(chunks, true, || true), None);
}

/// `cargo test --release -p nex-core deceptive::tests::speed -- --ignored --nocapture`
#[test]
#[ignore]
fn speed() {
    let texts = [
        ("ASCII code", "let value = compute(a, b);\n", 100),
        (
            "Slovak",
            "Kŕdeľ šťastných ďatľov učí pri ústí Váhu mĺkveho koňa.\n",
            100,
        ),
        (
            "Russian",
            "Съешь же ещё этих мягких французских булок, да выпей чаю.\n",
            100,
        ),
    ];
    for (name, line, mb) in texts {
        let text = line.repeat((mb << 20) / line.len());
        let mut cuts = vec![0];
        while *cuts.last().unwrap() < text.len() {
            let mut at = (cuts.last().unwrap() + 128).min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            cuts.push(at);
        }
        let chunks = || cuts.windows(2).map(|w| &text[w[0]..w[1]]);
        let began = std::time::Instant::now();
        let report = scan(chunks, true, || false).unwrap();
        println!("{name}, {mb} MB: {:?}", began.elapsed());
        assert_eq!(report.found, []);
    }
}

/// Bytes as compressed data has them: all values alike.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x2545_F491_4F6C_DD1D_u64;
    let next = |_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 32) as u8
    };
    (0..len).map(next).collect()
}

#[test]
fn not_in_what_is_no_text() {
    let hidden = "is\u{200B}Admin \u{202E} \u{0430}dmin\n";
    let bytes = noise(20_000);
    // read as UTF-8 and as Latin-1
    let latin: String = bytes.iter().map(|b| char::from(*b)).collect();
    for data in [String::from_utf8_lossy(&bytes).into_owned(), latin] {
        assert_eq!(scan_in(&format!("{data}{hidden}"), true), []);
        assert_eq!(scan_in(&format!("{hidden}{data}"), false), []);
    }
    // a program: zeros between its names
    let program = "MZ\u{90}\0\u{3}\0\0\0.text\0\0\0".repeat(50);
    assert_eq!(scan_in(&format!("{program}{hidden}"), false), []);
}

#[test]
fn stray_bytes_hide_nothing() {
    let hidden = "is\u{200B}Admin = 1;\n";
    let one = [(Kind::Invisible, "\u{200B}".to_string())];
    assert_eq!(scan_in(&format!("\0{hidden}"), true), one);
    assert_eq!(scan_in(&format!("\0\0\0\0{hidden}\u{1}"), true), one);
    // more of them, at the start of a file of some length
    let code = "let a = b + c;\n".repeat(100);
    let text = format!("// {}\n{code}{hidden}", "\0".repeat(40));
    assert_eq!(scan_in(&text, true), one);
    // a coloured log
    let log = "\u{1B}[1mok\u{1B}[0m\n".repeat(50);
    assert_eq!(scan_in(&format!("{log}{hidden}"), true), one);
}

#[test]
fn files_that_are_no_text() {
    for name in ["pdf", "PNG", "jpeg", "exe", "docx", "woff2"] {
        assert!(is_other_file(name), "{name}");
    }
    for name in ["", "svg", "ts", "rs", "txt", "js", "py", "bin", "csv"] {
        assert!(!is_other_file(name), "{name}");
    }
}

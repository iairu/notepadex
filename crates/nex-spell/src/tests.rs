use super::*;

fn english() -> Speller {
    let (aff, dic) = bundled_files();
    let mut s = Speller::new();
    s.add_dictionary(BUNDLED, parse_text(&aff, &dic).expect("en_US parses"));
    s
}

fn texts(line: &str) -> Vec<String> {
    words(line, &Options::default())
        .into_iter()
        .map(|w| w.text)
        .collect()
}

#[test]
fn picks_out_prose_words() {
    assert_eq!(
        texts("Hello, world! Don't stop."),
        ["Hello", "world", "Don't", "stop"]
    );
    assert_eq!(
        texts("well-known 'quoted' dogs'"),
        ["well", "known", "quoted", "dogs"]
    );
    assert_eq!(
        texts("Note: <b>bold</b> *strong*"),
        ["Note", "bold", "strong"]
    );
}

#[test]
fn leaves_out_what_is_not_prose() {
    assert!(texts("https://example.com/path www.x.org a@b.com C:\\dir\\file /usr/bin").is_empty());
    assert!(texts("main.rs e.g std::io $HOME snake_case camelCase NASA mp3 42 `code`").is_empty());
    assert!(texts("日本語のテキスト a").is_empty());
    assert_eq!(
        texts("\\section{Introduction} \\usepackage"),
        ["Introduction"]
    );
}

#[test]
fn word_offsets_are_chars() {
    let w = words("žltý kôň", &Options::default());
    assert_eq!((w[1].start, w[1].end), (5, 8));
}

#[test]
fn options_switch_rules() {
    let opts = Options {
        ignore_all_caps: false,
        ignore_capitalized: true,
        ..Options::default()
    };
    let got: Vec<String> = words("NASA London river", &opts)
        .into_iter()
        .map(|w| w.text)
        .collect();
    assert_eq!(got, ["river"]);
    let opts = Options {
        ignore_all_caps: false,
        ..Options::default()
    };
    let got: Vec<String> = words("NASA London", &opts)
        .into_iter()
        .map(|w| w.text)
        .collect();
    assert_eq!(got, ["NASA", "London"]);
}

#[test]
fn checks_and_suggests_english() {
    let mut s = english();
    assert!(s.check("hello"));
    assert!(s.check("Hello"));
    assert!(s.check("don't"));
    assert!(s.check("don\u{2019}t"));
    assert!(!s.check("helo"));
    assert_eq!(
        s.misspelt("This sentense has a mistake.", &Options::default()),
        [(5, 13)]
    );
    let sug = s.suggest("sentense", 5);
    assert!(sug.contains(&"sentence".to_string()), "{sug:?}");
}

#[test]
fn user_dictionary_and_ignore() {
    let mut s = english();
    assert!(!s.check("notepadex"));
    s.add_user_word("notepadex");
    assert!(s.check("notepadex"));
    assert!(s.check("Notepadex"));
    assert!(!s.check("frobnicate"));
    s.ignore("frobnicate");
    assert!(s.check("frobnicate"));
    s.clear_ignored();
    assert!(!s.check("frobnicate"));
    s.set_user_words("# comment\nfoobaz\n");
    assert!(s.check("foobaz") && !s.check("notepadex"));
    assert!(s.suggest("foobax", 5).contains(&"foobaz".to_string()));
}

#[test]
fn no_dictionary_accepts_everything() {
    let mut s = Speller::new();
    assert!(s.check("qwzx"));
    assert!(s.misspelt("qwzx", &Options::default()).is_empty());
}

#[test]
fn legacy_encodings_are_decoded() {
    // ISO 8859-2: "ž" is 0xBE
    let aff = b"SET ISO8859-2\nTRY a\n";
    let dic = b"1\n\xBEena\n";
    let d = parse(aff, dic).expect("parses");
    assert!(d.check("\u{17E}ena"));
    assert_eq!(
        charset(b"# x\nSET microsoft-cp1251\n").as_deref(),
        Some("microsoft-cp1251")
    );
}

#[test]
fn catalog_names() {
    assert_eq!(display_name("de_DE"), "German");
    assert_eq!(display_name("de-de"), "German");
    assert_eq!(display_name("xx_YY"), "xx_YY");
    assert!(download_url(catalog_entry("en_GB").unwrap(), "dic")
        .ends_with("dictionary-en-gb/index.dic"));
    let mut codes: Vec<&str> = CATALOG.iter().map(|e| e.code).collect();
    codes.sort();
    codes.dedup();
    assert_eq!(codes.len(), CATALOG.len());
}

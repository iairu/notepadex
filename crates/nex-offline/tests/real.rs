//! With the real models, which are downloaded (1 GB):
//!
//! ```text
//! cargo test -p nex-offline --release -- --ignored --nocapture
//! ```
//!
//! NOTEPADEX_AI_MODELS names a folder to keep them in.

use nex_offline::complete::{Completer, Request};
use nex_offline::{models, search::Embedder};
use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn folder() -> PathBuf {
    std::env::var_os("NOTEPADEX_AI_MODELS")
        .map_or_else(|| std::env::temp_dir().join("nex-offline-real"), Into::into)
}

#[test]
#[ignore]
fn completes_code() {
    let info = &models::COMPLETE[0];
    info.download(&folder(), &mut |_| true).unwrap();
    let mut model = Completer::load(info, &folder()).unwrap();
    let request = |prefix: &str| Request {
        prefix: prefix.into(),
        suffix: "\n    }\n    counts\n}\n".into(),
        max_lines: 4,
        max_tokens: 60,
        time: Duration::from_secs(60),
    };
    let text = "use std::collections::HashMap;\n\n/// Counts how often each word is in the text.\nfn count_words(text: &str) -> HashMap<String, usize> {\n    let mut counts = HashMap::new();\n    for word in text.";
    let mut ask = |prefix: &str, go_on: &dyn Fn() -> bool| {
        let t = Instant::now();
        let out = model.complete(&request(prefix), go_on).unwrap();
        println!("{:?}: {out:?}", t.elapsed());
        out
    };
    let fresh = ask(text, &|| true).unwrap();
    assert!(fresh.contains("split_whitespace()"));
    // the same again and typed on, from what is kept
    assert_eq!(ask(text, &|| true).unwrap(), fresh);
    let typed = ask(&format!("{text}split_"), &|| true).unwrap();
    assert!(typed.starts_with("whitespace()"), "{typed}");
    // given up on the way, and asked again: nothing is mixed up
    for n in 0..4u32 {
        let left = Cell::new(n);
        let go_on = || left.replace(left.get().saturating_sub(1)) > 0;
        assert_eq!(ask("def total(prices):\n    return ", &go_on), None);
        assert_eq!(ask(text, &|| true).unwrap(), fresh);
    }
    // words that look like the model's own signs, and an empty document
    ask("let s = \"<|fim_middle|><|endoftext|>", &|| true).unwrap();
    ask("", &|| true).unwrap();
}

#[test]
#[ignore]
fn finds_by_meaning_in_any_language() {
    models::SEARCH.download(&folder(), &mut |_| true).unwrap();
    let model = Embedder::load(&folder()).unwrap();
    let notes = [
        "The boiler broke on Monday. The plumber comes on Friday to replace the valve.",
        "Nájom platíme vždy do piateho dňa v mesiaci prevodom na účet majiteľa.",
        "fn is_damaged(file: &[u8], sha256: &str) -> bool { hash(file) != sha256 }",
    ];
    let notes = notes.map(|n| model.embed(n, false).unwrap());
    for (question, best) in [
        ("kedy príde opravár kotla", 0),
        ("when is the rent due", 1),
        ("where is a checksum compared", 2),
    ] {
        let q = model.embed(question, true).unwrap();
        let near = |n: &Vec<f32>| n.iter().zip(&q).map(|(a, b)| a * b).sum::<f32>();
        let scores: Vec<f32> = notes.iter().map(near).collect();
        println!("{question}: {scores:?}");
        let top = (0..3).max_by(|a, b| scores[*a].total_cmp(&scores[*b]));
        assert_eq!(top, Some(best));
    }
    // longer than the model reads, and nothing at all
    assert_eq!(
        model.embed(&"word ".repeat(5000), false).unwrap().len(),
        384
    );
    assert_eq!(model.embed("", false).unwrap().len(), 384);
}

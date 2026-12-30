use super::*;

fn own(pairs: &[(&str, &str)]) -> Own {
    Own::new(pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())))
}

#[test]
fn literals_are_told_from_texts_made_while_running() {
    let made = String::from("Debug");
    assert!(is_literal("Debug"));
    assert!(is_literal(&"Open Debug"[5..]));
    assert!(!is_literal(&made));
    assert!(!is_literal(&format!("{made}!")));
    assert!(!is_literal(&"x".repeat(1 << 20)));
}

#[test]
fn texts_with_something_put_in() {
    let own = own(&[
        ("{} is not installed in {}.", "V {1} není {0}."),
        ("{n} file{s}", "Soubory: {n}"),
        ("Open {name}", "Otevřít {name}"),
        ("Cannot open {path}: {e}", "Nelze otevřít {path}: {e}"),
        ("it is damaged", "je poškozený"),
        ("The file was saved.", "Soubor byl uložen."),
    ]);
    let made = |t: &str| own.made(t);
    assert_eq!(
        made("uv is not installed in x.").as_deref(),
        Some("V x není uv.")
    );
    assert_eq!(made("3 files").as_deref(), Some("Soubory: 3"));
    assert_eq!(made("1 file").as_deref(), Some("Soubory: 1"));
    // somebody's file, not a command of the program
    assert_eq!(made("Open Questions.md"), None);
    assert_eq!(made("my files"), None);
    assert_eq!(
        made("The file was saved. Bye").as_deref(),
        Some("Soubor byl uložen. Bye")
    );
    assert_eq!(
        made("a\nThe file was saved.").as_deref(),
        Some("a\nSoubor byl uložen.")
    );
    // the reason, too, but not a name
    let t = Template::new("Cannot open {path}: {e}", "Nelze otevřít {path}: {e}").unwrap();
    let found = t.read("Cannot open it is damaged: it is damaged").unwrap();
    assert_eq!(
        t.fill(&own, &found),
        "Nelze otevřít it is damaged: je poškozený"
    );
}

#[test]
fn a_translation_with_an_unknown_place_is_not_used() {
    assert!(Template::new("{a} of {b}", "{b} / {c}").is_none());
    assert!(Template::new("{} of {}", "{1} / {2}").is_none());
    assert!(Template::new("{{}} {a:>3}", "{a} {{}}").is_some());
}

/// Every language of the website is there, whole and with the right places.
#[test]
fn every_translation_reads() {
    let mut wrong = Vec::new();
    for (code, files) in FILES {
        assert!(
            files.iter().all(|f| super::super::xml(f).is_some()),
            "{code}"
        );
        let Some(own) = load(code) else {
            wrong.push(format!("{code}: not there"));
            continue;
        };
        for (english, t) in &own.texts {
            if !places(english).1.is_empty() && Template::new(english, t).is_none() {
                wrong.push(format!("{code}: {english:?} is {t:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

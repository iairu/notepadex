//! The user's snippets and `snippets.json`.

use serde_json::{Map, Value};

pub const FILE: &str = "snippets.json";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Own {
    pub name: String,
    /// The short word; several are parted by commas or spaces.
    pub word: String,
    /// Empty: for every language.
    pub languages: Vec<String>,
    pub body: String,
    pub description: String,
    /// What the file says besides, kept for the programs that know it.
    pub rest: Map<String, Value>,
}

impl Own {
    pub fn words(&self) -> impl Iterator<Item = &str> {
        let parts = self.word.split(|c: char| c == ',' || c.is_whitespace());
        parts.filter(|w| !w.is_empty())
    }

    /// Its name, or its word when it has none.
    pub fn title(&self) -> &str {
        match self.name.trim() {
            "" => self.words().next().unwrap_or("Unnamed"),
            n => n,
        }
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(Into::into).collect(),
        _ => Vec::new(),
    }
}

/// Reads a snippet file of NotepadEX, VS Code or Zed; comments are allowed.
/// `language` is that of the snippets that do not say theirs.
pub fn parse(text: &str, language: Option<&str>) -> Result<Vec<Own>, String> {
    let text = crate::tasks::strip_jsonc(text.trim_start_matches('\u{feff}'));
    let all: Map<String, Value> = match text.trim() {
        "" => Map::new(),
        t => serde_json::from_str(t).map_err(|e| e.to_string())?,
    };
    let mut out = Vec::new();
    for (name, v) in all {
        let Value::Object(mut o) = v else {
            return Err(format!("\"{name}\" is not a snippet"));
        };
        let body = strings(o.remove("body").as_ref()).join("\n");
        let word = strings(o.remove("prefix").as_ref()).join(", ");
        let scope = strings(o.remove("scope").as_ref()).join(",");
        let scope = scope.split(',').map(str::trim).filter(|s| !s.is_empty());
        let mut languages: Vec<String> = scope.map(Into::into).collect();
        if languages.is_empty() {
            languages.extend(language.map(Into::into));
        }
        let description = strings(o.remove("description").as_ref()).join("\n");
        // the name there is for one that has none
        let name = match name.strip_prefix(UNNAMED) {
            Some(n) if n.is_empty() || n.starts_with(" (") => String::new(),
            _ => name,
        };
        out.push(Own {
            name,
            word,
            languages,
            body: body.replace("\r\n", "\n"),
            description,
            rest: o,
        });
    }
    sort(&mut out);
    Ok(out)
}

const UNNAMED: &str = "Unnamed";

pub fn sort(list: &mut [Own]) {
    list.sort_by_cached_key(|s| (s.title().to_lowercase(), s.word.clone()));
}

pub fn write(list: &[Own]) -> String {
    let mut all = Map::new();
    for s in list {
        let mut o = s.rest.clone();
        let words: Vec<Value> = s.words().map(Value::from).collect();
        match words.len() {
            0 => None,
            1 => o.insert("prefix".into(), words[0].clone()),
            _ => o.insert("prefix".into(), words.into()),
        };
        if !s.languages.is_empty() {
            o.insert("scope".into(), s.languages.join(",").into());
        }
        let lines: Vec<&str> = s.body.split('\n').collect();
        o.insert("body".into(), lines.into());
        if !s.description.is_empty() {
            o.insert("description".into(), s.description.clone().into());
        }
        // the names are the keys: each only once
        let name = match s.name.trim() {
            "" => UNNAMED,
            n => n,
        };
        let mut key = name.to_string();
        let mut n = 2;
        while all.contains_key(&key) {
            key = format!("{name} ({n})");
            n += 1;
        }
        all.insert(key, o.into());
    }
    serde_json::to_string_pretty(&Value::Object(all)).unwrap_or_default() + "\n"
}

pub fn load() -> Vec<Own> {
    let text = crate::good_copies::read_config(FILE).unwrap_or_default();
    parse(&text, None).unwrap_or_default()
}

pub fn save(list: &[Own]) -> std::io::Result<()> {
    crate::app::write_config(FILE, &write(list))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let text = r#"{
            // VS Code writes comments
            "Loop": { "prefix": ["for", "each"], "scope": "c, cpp", "body": ["for {", "\t$0", "}"],
                      "description": "A loop", "isFileTemplate": true },
            "Date": { "prefix": "date", "body": "$CURRENT_YEAR" },
        }"#;
        let list = parse(text, None).unwrap();
        assert_eq!(list[0].title(), "Date");
        assert_eq!(list[1].words().collect::<Vec<_>>(), ["for", "each"]);
        assert_eq!(list[1].languages, ["c", "cpp"]);
        assert_eq!(list[1].body, "for {\n\t$0\n}");
        let again = write(&list);
        assert!(again.contains("isFileTemplate"));
        assert_eq!(parse(&again, None).unwrap(), list);
        assert_eq!(parse(text, Some("lua")).unwrap()[0].languages, ["lua"]);
        assert_eq!(parse("", None), Ok(Vec::new()));
        assert!(parse("[1]", None).is_err() && parse(r#"{"a": 1}"#, None).is_err());
    }

    #[test]
    fn names_may_repeat_or_be_missing() {
        let own = |name: &str, body: &str| Own {
            name: name.into(),
            body: body.into(),
            ..Default::default()
        };
        let list = [own("", "1"), own("", "2"), own("a", "3"), own("a", "4")];
        let back = parse(&write(&list), None).unwrap();
        assert_eq!(back.len(), 4);
        assert_eq!(back.iter().filter(|s| s.name.is_empty()).count(), 2);
    }
}

//! JSON with comments, which settings, tasks and snippet files are written in.

/// The first character from `i` on that is not white space or a comment.
fn after_blanks(b: &[char], mut i: usize) -> Option<char> {
    while let Some(&c) = b.get(i) {
        match (c, b.get(i + 1)) {
            ('/', Some('/')) => {
                while b.get(i).is_some_and(|c| *c != '\n') {
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                i += 2;
                while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            (c, _) if c.is_whitespace() => i += 1,
            _ => return Some(c),
        }
    }
    None
}

/// JSON with `//` and `/* */` comments and trailing commas, as Zed's
/// settings files allow, made plain JSON.
pub fn strip(text: &str) -> String {
    let b: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < b.len() {
        let c = b[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
                i += 1;
            }
            '/' if b.get(i + 1) == Some(&'/') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            '/' if b.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            ',' => {
                // a trailing comma, also with a comment behind it
                let next = after_blanks(&b, i + 1);
                if !matches!(next, Some('}') | Some(']')) {
                    out.push(c);
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_trailing_commas_go() {
        let text = "{ // one\n \"a\": \"// not, }\", /* two */ \"b\": [1, 2, /* x */ ], }";
        let v: Vec<char> = strip(text)
            .chars()
            .filter(|c| *c != ' ' && *c != '\n')
            .collect();
        assert_eq!(String::from_iter(v), r#"{"a":"//not,}","b":[1,2]}"#);
    }
}

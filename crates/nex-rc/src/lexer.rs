//! Tokenizer shared by the header (`#define`) reader and the resource parser.

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Num(i64),
    Str(String),
    /// Single punctuation character: `, | ( ) + - * / ~ { }` etc.
    Punct(char),
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

/// Strips `//` and `/* */` comments, keeping line structure and string
/// literals intact.
pub fn strip_comments(src: &str) -> String {
    let b: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '"' {
            out.push(c);
            i += 1;
            while i < b.len() {
                let d = b[i];
                out.push(d);
                i += 1;
                if d == '\\' && i < b.len() {
                    out.push(b[i]);
                    i += 1;
                } else if d == '"' {
                    if i < b.len() && b[i] == '"' {
                        out.push('"');
                        i += 1;
                    } else {
                        break;
                    }
                } else if d == '\n' {
                    break;
                }
            }
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '/' {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                if b[i] == '\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Tokenizes comment-free text. `first_line` is the 1-based line number of
/// the first character.
pub fn tokenize(src: &str, first_line: u32) -> Vec<Token> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut line = first_line;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '"' || (c == 'L' && i + 1 < b.len() && b[i + 1] == '"') {
            if c == 'L' {
                i += 1;
            }
            i += 1;
            let mut s = String::new();
            while i < b.len() {
                let d = b[i];
                i += 1;
                if d == '"' {
                    if i < b.len() && b[i] == '"' {
                        s.push('"');
                        i += 1;
                    } else {
                        break;
                    }
                } else if d == '\\' && i < b.len() {
                    let e = b[i];
                    i += 1;
                    match e {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        'r' => s.push('\r'),
                        '0' => {}
                        '\\' => s.push('\\'),
                        '"' => s.push('"'),
                        other => {
                            s.push('\\');
                            s.push(other);
                        }
                    }
                } else if d == '\n' {
                    line += 1;
                    break;
                } else {
                    s.push(d);
                }
            }
            out.push(Token {
                tok: Tok::Str(s),
                line,
            });
        } else if c.is_ascii_digit() {
            let start = i;
            let value = if c == '0' && i + 1 < b.len() && (b[i + 1] == 'x' || b[i + 1] == 'X') {
                i += 2;
                let hs = i;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let text: String = b[hs..i].iter().collect();
                i64::from_str_radix(&text, 16).unwrap_or(0)
            } else {
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                let text: String = b[start..i].iter().collect();
                text.parse().unwrap_or(0)
            };
            // integer suffixes (L, U, UL...)
            while i < b.len() && matches!(b[i], 'L' | 'l' | 'U' | 'u') {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Num(value),
                line,
            });
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Ident(b[start..i].iter().collect()),
                line,
            });
        } else {
            out.push(Token {
                tok: Tok::Punct(c),
                line,
            });
            i += 1;
        }
    }
    out
}

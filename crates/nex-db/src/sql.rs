//! SQL text: splitting a script into its statements, and quoting names and
//! values, for each database's dialect.

use crate::Kind;
use std::ops::Range;

/// The statements of a script: byte ranges, without the `;` (or MySQL's
/// `DELIMITER`), without the comments and blanks around them.
///
/// Semicolons in strings, quoted names, comments, PostgreSQL's `$$` bodies,
/// SQLite triggers and the bodies of MySQL routines do not split.
pub fn split(sql: &str, kind: Kind) -> Vec<Range<usize>> {
    let mut s = Splitter {
        b: sql.as_bytes(),
        kind,
        i: 0,
    };
    let mut out = Vec::new();
    let mut delimiter: Vec<u8> = b";".to_vec();
    while let Some(r) = s.statement(&mut delimiter) {
        if !r.is_empty() {
            out.push(r);
        }
    }
    out
}

/// The statement at byte `caret`: the one it is in or right after (before
/// the next one starts on the same line), else the next one, else the last.
pub fn statement_at(sql: &str, kind: Kind, caret: usize) -> Option<Range<usize>> {
    let all = split(sql, kind);
    if let Some(r) = all.iter().find(|r| r.start <= caret && caret <= r.end) {
        return Some(r.clone());
    }
    // after its `;`, still on its last line
    let before = all.iter().rev().find(|r| r.end < caret);
    if let Some(r) = before {
        if !sql.as_bytes()[r.end..caret.min(sql.len())].contains(&b'\n') {
            return Some(r.clone());
        }
    }
    all.iter().find(|r| r.start > caret).or(all.last()).cloned()
}

struct Splitter<'a> {
    b: &'a [u8],
    kind: Kind,
    i: usize,
}

/// What a statement being read says about where it ends.
#[derive(Default)]
struct Body {
    words: usize,
    create: bool,
    /// CREATE of something that can have a BEGIN ... END body.
    routine: bool,
    depth: usize,
    /// The word before this one, upper case, and whether a `;` came between.
    last: String,
}

impl Splitter<'_> {
    fn at(&self, i: usize) -> u8 {
        self.b.get(i).copied().unwrap_or(0)
    }

    /// Skips a comment at `i`, if there is one.
    fn comment(&mut self) -> bool {
        let (c, next) = (self.at(self.i), self.at(self.i + 1));
        let line = match c {
            // MySQL wants a blank after `--`: `5--1` is a subtraction
            b'-' if next == b'-' => {
                self.kind != Kind::MySql
                    || self.i + 2 >= self.b.len()
                    || self.at(self.i + 2).is_ascii_whitespace()
            }
            b'#' => self.kind == Kind::MySql,
            _ => false,
        };
        if line {
            while self.i < self.b.len() && self.at(self.i) != b'\n' {
                self.i += 1;
            }
            return true;
        }
        // MySQL's /*! ... */ is code
        let code = self.kind == Kind::MySql && self.at(self.i + 2) == b'!';
        if c == b'/' && next == b'*' && !code {
            self.i += 2;
            let mut depth = 1;
            while self.i < self.b.len() && depth > 0 {
                match (self.at(self.i), self.at(self.i + 1)) {
                    (b'*', b'/') => {
                        depth -= 1;
                        self.i += 2;
                    }
                    (b'/', b'*') if self.kind == Kind::Postgres => {
                        depth += 1;
                        self.i += 2;
                    }
                    _ => self.i += 1,
                }
            }
            self.i = self.i.min(self.b.len());
            return true;
        }
        false
    }

    /// Skips a quoted string or name that starts at `i` with `open`.
    fn quoted(&mut self, close: u8, backslash: bool) {
        self.i += 1;
        while self.i < self.b.len() {
            let c = self.at(self.i);
            if backslash && c == b'\\' {
                self.i += 2;
            } else if c == close {
                self.i += 1;
                // a doubled quote is a quote
                if close != b']' && self.at(self.i) == close {
                    self.i += 1;
                } else {
                    return;
                }
            } else {
                self.i += 1;
            }
        }
        self.i = self.b.len();
    }

    /// Skips PostgreSQL's `$tag$ ... $tag$` at `i`.
    fn dollar(&mut self) -> bool {
        let mut j = self.i + 1;
        while word_byte(self.at(j)) && self.at(j) != b'$' {
            j += 1;
        }
        if self.at(j) != b'$' || self.at(self.i + 1).is_ascii_digit() {
            return false;
        }
        let tag = &self.b[self.i..=j];
        let from = j + 1;
        self.i = self.b[from..]
            .windows(tag.len())
            .position(|w| w == tag)
            .map_or(self.b.len(), |p| from + p + tag.len());
        true
    }

    /// Reads one statement; `None` at the end of the text.
    fn statement(&mut self, delimiter: &mut Vec<u8>) -> Option<Range<usize>> {
        // blanks and comments before it
        loop {
            if self.i >= self.b.len() {
                return None;
            }
            if self.at(self.i).is_ascii_whitespace() {
                self.i += 1;
            } else if !self.comment() {
                break;
            }
        }
        let start = self.i;
        if self.kind == Kind::MySql && self.delimiter_line(delimiter) {
            return Some(start..start);
        }
        let mut end = start;
        let mut body = Body::default();
        while self.i < self.b.len() {
            if self.b[self.i..].starts_with(delimiter) && !self.inside(&body, delimiter) {
                self.i += delimiter.len();
                return Some(start..end);
            }
            let c = self.at(self.i);
            if self.comment() {
                continue;
            }
            match c {
                _ if c.is_ascii_whitespace() => {
                    self.i += 1;
                    continue;
                }
                b'\'' => self.quoted(b'\'', self.kind == Kind::MySql),
                b'"' => self.quoted(b'"', self.kind == Kind::MySql),
                b'`' if self.kind != Kind::Postgres => self.quoted(b'`', false),
                b'[' if self.kind == Kind::Sqlite => self.quoted(b']', false),
                b'$' if self.kind == Kind::Postgres && self.dollar() => {}
                b';' => {
                    body.last = ";".into();
                    self.i += 1;
                }
                _ if word_byte(c) => {
                    let from = self.i;
                    while self.i < self.b.len() && word_byte(self.at(self.i)) {
                        self.i += 1;
                    }
                    let word = String::from_utf8_lossy(&self.b[from..self.i]).to_ascii_uppercase();
                    // E'...' has backslash escapes
                    if word == "E" && self.kind == Kind::Postgres && self.at(self.i) == b'\'' {
                        self.quoted(b'\'', true);
                    }
                    self.word(&mut body, word);
                }
                _ => self.i += 1,
            }
            end = self.i;
        }
        Some(start..end)
    }

    /// `DELIMITER //` on a line of its own: a command of MySQL's clients.
    fn delimiter_line(&mut self, delimiter: &mut Vec<u8>) -> bool {
        let line_end = self.b[self.i..]
            .iter()
            .position(|c| *c == b'\n')
            .map_or(self.b.len(), |p| self.i + p);
        let line = &self.b[self.i..line_end];
        if line.len() < 10
            || !line[..9].eq_ignore_ascii_case(b"delimiter")
            || !line[9].is_ascii_whitespace()
        {
            return false;
        }
        let new = line[9..].trim_ascii();
        if new.is_empty() {
            return false;
        }
        *delimiter = new.to_vec();
        self.i = line_end;
        true
    }

    /// Whether a `;` here belongs to the body of a trigger or routine.
    fn inside(&self, body: &Body, delimiter: &[u8]) -> bool {
        delimiter == b";" && body.routine && body.depth > 0
    }

    fn word(&self, body: &mut Body, word: String) {
        body.words += 1;
        if body.words == 1 {
            body.create = word == "CREATE";
        }
        if body.create && !body.routine && body.depth == 0 {
            body.routine = match self.kind {
                // CREATE [TEMP] TRIGGER
                Kind::Sqlite => word == "TRIGGER" && body.words <= 3,
                Kind::MySql => {
                    matches!(
                        word.as_str(),
                        "TRIGGER" | "PROCEDURE" | "FUNCTION" | "EVENT"
                    ) && body.words <= 12
                }
                Kind::Postgres => {
                    matches!(word.as_str(), "PROCEDURE" | "FUNCTION") && body.words <= 4
                }
            };
        }
        if body.routine {
            match word.as_str() {
                // PostgreSQL has only BEGIN ATOMIC outside quotes
                "BEGIN" if self.kind != Kind::Postgres => body.depth += 1,
                "ATOMIC" if self.kind == Kind::Postgres && body.last == "BEGIN" => body.depth += 1,
                // `END CASE` closes the CASE its END closed already
                "CASE" if body.depth > 0 && body.last != "END" => body.depth += 1,
                "END" => body.depth = body.depth.saturating_sub(1),
                // END IF, END LOOP...: that END closed no BEGIN
                "IF" | "LOOP" | "WHILE" | "REPEAT"
                    if self.kind == Kind::MySql && body.last == "END" =>
                {
                    body.depth += 1
                }
                _ => {}
            }
        }
        body.last = word;
    }
}

fn word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// The first word of a statement, upper case, past any comments and `(`.
pub fn first_word(sql: &str, kind: Kind) -> String {
    let mut s = Splitter {
        b: sql.as_bytes(),
        kind,
        i: 0,
    };
    while s.i < s.b.len() {
        let c = s.at(s.i);
        if c.is_ascii_whitespace() || c == b'(' {
            s.i += 1;
        } else if !s.comment() {
            break;
        }
    }
    let from = s.i;
    while s.i < s.b.len() && word_byte(s.at(s.i)) {
        s.i += 1;
    }
    String::from_utf8_lossy(&s.b[from..s.i]).to_ascii_uppercase()
}

/// A name in quotes: `"a b"`, or `` `a b` `` in MySQL.
pub fn quote_name(name: &str, kind: Kind) -> String {
    match kind {
        Kind::MySql => format!("`{}`", name.replace('`', "``")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// `schema.table`, both quoted; the schema is left out when empty.
pub fn quote_table(schema: &str, table: &str, kind: Kind) -> String {
    if schema.is_empty() {
        quote_name(table, kind)
    } else {
        format!("{}.{}", quote_name(schema, kind), quote_name(table, kind))
    }
}

/// A text as a string literal.
pub fn quote_text(text: &str, kind: Kind) -> String {
    let t = text.replace('\'', "''");
    match kind {
        Kind::MySql => format!("'{}'", t.replace('\\', "\\\\")),
        _ => format!("'{t}'"),
    }
}

/// How a transaction goes on after a statement: `Some(true)` it is open,
/// `Some(false)` it ended, `None` no change.
pub fn transaction_after(sql: &str, kind: Kind) -> Option<bool> {
    let words: Vec<String> = sql
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .take(3)
        .map(str::to_ascii_uppercase)
        .collect();
    let first = first_word(sql, kind);
    let has = |w: &str| words.iter().any(|x| x == w);
    match first.as_str() {
        "BEGIN" => Some(true),
        "START" => has("TRANSACTION").then_some(true),
        "COMMIT" | "END" => Some(false),
        // ROLLBACK TO SAVEPOINT keeps it open
        "ROLLBACK" => (!has("TO")).then_some(false),
        "ABORT" => (kind == Kind::Postgres).then_some(false),
        // MySQL commits before it changes a table
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" => {
            (kind == Kind::MySql && !has("TEMPORARY")).then_some(false)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(sql: &str, kind: Kind) -> Vec<&str> {
        split(sql, kind).into_iter().map(|r| &sql[r]).collect()
    }

    #[test]
    fn splits_at_semicolons_only() {
        let sql = "-- a; b\nselect 1; /* ; */ select ';', \"a;b\" -- end;\n;\n\n;select 'it''s;'";
        for k in Kind::ALL {
            assert_eq!(
                parts(sql, k),
                ["select 1", "select ';', \"a;b\"", "select 'it''s;'"],
                "{k:?}"
            );
        }
        assert!(split("  -- nothing\n", Kind::Sqlite).is_empty());
        assert!(split("", Kind::Sqlite).is_empty());
        // text left open runs to the end, and never past it
        assert_eq!(parts("select 'x; y", Kind::MySql), ["select 'x; y"]);
        assert_eq!(parts("select 'x\\", Kind::MySql), ["select 'x\\"]);
        assert_eq!(parts("a /* b", Kind::Postgres), ["a"]);
    }

    #[test]
    fn dialects_quote_differently() {
        assert_eq!(
            parts("select $$a;b$$; select $x$;$$;$x$, $1", Kind::Postgres),
            ["select $$a;b$$", "select $x$;$$;$x$, $1"]
        );
        assert_eq!(
            parts("select E'a\\';b'; select 'a\\'; x", Kind::Postgres),
            ["select E'a\\';b'", "select 'a\\'", "x"]
        );
        assert_eq!(
            parts("select 'a\\';b'; # c;\nselect 5--1; `a;b`", Kind::MySql),
            ["select 'a\\';b'", "select 5--1", "`a;b`"]
        );
        assert_eq!(
            parts("select [a;b]; x", Kind::Sqlite),
            ["select [a;b]", "x"]
        );
        assert_eq!(
            parts("/* a /* b; */ c; */ x; y", Kind::Postgres),
            ["x", "y"]
        );
        assert_eq!(
            parts("/*!40101 SET x=1 */;", Kind::MySql),
            ["/*!40101 SET x=1 */"]
        );
    }

    #[test]
    fn bodies_stay_whole() {
        let t = "create trigger t after insert on a begin update b set n = case when 1 then 2 end; delete from c; end; select 1;";
        assert_eq!(parts(t, Kind::Sqlite).len(), 2);
        let p = "CREATE DEFINER=`a`@`b` PROCEDURE p() BEGIN IF x THEN SELECT 1; END IF; WHILE y DO SELECT CASE WHEN 1 THEN 2 END; END WHILE; CASE x WHEN 1 THEN SELECT 1; END CASE; END; SELECT 2";
        assert_eq!(parts(p, Kind::MySql).len(), 2);
        let d = "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; END//\nDELIMITER ;\nSELECT 2; SELECT 3";
        assert_eq!(
            parts(d, Kind::MySql),
            [
                "CREATE PROCEDURE p() BEGIN SELECT 1; END",
                "SELECT 2",
                "SELECT 3"
            ]
        );
        let f = "create function f() returns int begin atomic select 1; select 2; end; select 3";
        assert_eq!(parts(f, Kind::Postgres).len(), 2);
        // a transaction is not a body
        assert_eq!(parts("begin; select 1; end; x", Kind::Postgres).len(), 4);
        assert_eq!(parts("begin; select 1; end; x", Kind::Sqlite).len(), 4);
    }

    #[test]
    fn finds_the_statement_at_the_caret() {
        let sql = "select 1;\n\nselect 2; select 3;\n";
        let at = |c| &sql[statement_at(sql, Kind::Sqlite, c).unwrap()];
        assert_eq!(at(0), "select 1");
        assert_eq!(at(9), "select 1");
        assert_eq!(at(10), "select 2");
        assert_eq!(at(14), "select 2");
        assert_eq!(at(22), "select 3");
        assert_eq!(at(sql.len()), "select 3");
        assert!(statement_at(" ", Kind::Sqlite, 0).is_none());
    }

    #[test]
    fn quotes() {
        assert_eq!(quote_table("a", "b\"c", Kind::Sqlite), "\"a\".\"b\"\"c\"");
        assert_eq!(quote_table("", "b`c", Kind::MySql), "`b``c`");
        assert_eq!(quote_text("a'\\", Kind::MySql), "'a''\\\\'");
        assert_eq!(quote_text("a'\\", Kind::Postgres), "'a''\\'");
        assert_eq!(first_word("/* x */ (select 1)", Kind::MySql), "SELECT");
    }

    #[test]
    fn follows_transactions() {
        let t = |s| transaction_after(s, Kind::Postgres);
        assert_eq!(t("begin"), Some(true));
        assert_eq!(t("rollback to savepoint a"), None);
        assert_eq!(t("rollback"), Some(false));
        assert_eq!(t("create table a(b int)"), None);
        assert_eq!(
            transaction_after("create table a(b int)", Kind::MySql),
            Some(false)
        );
    }
}

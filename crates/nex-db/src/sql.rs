//! SQL text: splitting a script into its statements, and quoting names and
//! values, for each database's dialect.

use crate::Kind;
use std::ops::Range;

/// The statements of a script: byte ranges, without the `;` (or MySQL's
/// `DELIMITER`), without the comments and blanks around them.
///
/// Semicolons in strings, quoted names, comments, PostgreSQL's `$$` bodies,
/// SQLite triggers and the bodies of MySQL routines do not split. SQL
/// Server's scripts split at `GO` too, see [`batches`].
pub fn split(sql: &str, kind: Kind) -> Vec<Range<usize>> {
    if kind == Kind::MsSql {
        return batches(sql);
    }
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

/// The statements of a Transact-SQL script. `GO` on a line of its own ends
/// a batch (`GO 5`: it runs five times). A batch stays whole when its
/// statements need each other: one that declares variables, and one that
/// makes a routine, a trigger or a view, whose text goes on to its end.
fn batches(sql: &str) -> Vec<Range<usize>> {
    // more than this is a mistake, and fills the memory
    const MOST: usize = 10_000;
    let all = tokens(sql, Kind::MsSql);
    let code: Vec<&Token> = all.iter().filter(|t| t.what != What::Comment).collect();
    let word = |t: &Token| match t.what {
        What::Word => sql[t.start..t.end].to_ascii_uppercase(),
        _ => String::new(),
    };
    // whether nothing but blanks is between the line's start and `at`
    let first = |at: usize| {
        let line = sql[..at].rfind('\n').map_or(0, |i| i + 1);
        sql[line..at].trim().is_empty()
    };
    let mut out = Vec::new();
    let mut from = 0;
    let mut i = 0;
    while i <= code.len() {
        let mut times = 1;
        let mut next = i + 1;
        if let Some(t) = code.get(i) {
            let end = sql[t.end..].find('\n').map_or(sql.len(), |e| t.end + e);
            let rest: Vec<&&Token> = code[i + 1..].iter().take_while(|n| n.start < end).collect();
            let count = match rest.as_slice() {
                [] => Some(1),
                [n] => sql[n.start..n.end].parse::<usize>().ok(),
                _ => None,
            };
            match count.filter(|_| word(t) == "GO" && first(t.start)) {
                Some(n) => {
                    times = n.min(MOST);
                    next += rest.len();
                }
                None => {
                    i += 1;
                    continue;
                }
            }
        }
        let part = batch(&code[from..i], &word);
        for _ in 0..times {
            out.extend(part.iter().cloned());
        }
        from = next.min(code.len());
        i = next;
    }
    out
}

/// The statements of one batch.
fn batch(code: &[&Token], word: &dyn Fn(&Token) -> String) -> Vec<Range<usize>> {
    let (Some(first), Some(last)) = (code.first(), code.last()) else {
        return Vec::new();
    };
    let words: Vec<String> = code.iter().map(|t| word(t)).collect();
    let makes = matches!(words[0].as_str(), "CREATE" | "ALTER")
        && words.iter().take(4).any(|w| {
            matches!(
                w.as_str(),
                "PROCEDURE" | "PROC" | "FUNCTION" | "TRIGGER" | "VIEW"
            )
        });
    if makes || words.iter().any(|w| w == "DECLARE") {
        return std::iter::once(first.start..last.end).collect();
    }
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<Range<usize>> = None;
    for (i, t) in code.iter().enumerate() {
        let next = words.get(i + 1).map_or("", String::as_str);
        if t.what == What::Sign(b';') && depth == 0 && next != "ELSE" {
            out.extend(open.take());
            continue;
        }
        match words[i].as_str() {
            "BEGIN"
                if !matches!(
                    next,
                    "TRAN" | "TRANSACTION" | "DISTRIBUTED" | "DIALOG" | "CONVERSATION"
                ) =>
            {
                depth += 1
            }
            "CASE" => depth += 1,
            "END" if next != "CONVERSATION" => depth = depth.saturating_sub(1),
            _ => {}
        }
        match &mut open {
            Some(r) => r.end = t.end,
            None => open = Some(t.start..t.end),
        }
    }
    out.extend(open);
    out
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
                    (b'/', b'*') if matches!(self.kind, Kind::Postgres | Kind::MsSql) => {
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
                let doubles = close != b']' || self.kind == Kind::MsSql;
                if doubles && self.at(self.i) == close {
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
                // see `batches`
                Kind::MsSql => false,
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

/// What a [`Token`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// A keyword, a name without quotes or a number.
    Word,
    /// A name in quotes; `closed`: it has both of them.
    Quoted {
        closed: bool,
    },
    /// A string literal.
    Text {
        closed: bool,
    },
    Comment,
    Sign(u8),
}

/// A piece of a statement: its bytes `start..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token {
    pub what: What,
    pub start: usize,
    pub end: usize,
}

/// The words, names, literals, signs and comments of `sql`.
pub(crate) fn tokens(sql: &str, kind: Kind) -> Vec<Token> {
    let mut s = Splitter {
        b: sql.as_bytes(),
        kind,
        i: 0,
    };
    let mut out = Vec::new();
    while s.i < s.b.len() {
        let start = s.i;
        let c = s.at(start);
        if c.is_ascii_whitespace() {
            s.i += 1;
            continue;
        }
        let what = if s.comment() {
            What::Comment
        } else {
            // (read again from its start, the last quote must be a second one)
            let mut quoted = |close: u8, backslash: bool| {
                s.quoted(close, backslash);
                s.i > start + 1 && s.at(s.i - 1) == close && closes(&s.b[start..s.i], close, kind)
            };
            match c {
                b'\'' => What::Text {
                    closed: quoted(b'\'', kind == Kind::MySql),
                },
                b'"' if kind == Kind::MySql => What::Text {
                    closed: quoted(b'"', true),
                },
                b'"' => What::Quoted {
                    closed: quoted(b'"', false),
                },
                b'`' if matches!(kind, Kind::Sqlite | Kind::MySql) => What::Quoted {
                    closed: quoted(b'`', false),
                },
                b'[' if matches!(kind, Kind::Sqlite | Kind::MsSql) => What::Quoted {
                    closed: quoted(b']', false),
                },
                b'$' if kind == Kind::Postgres && s.dollar() => What::Text { closed: true },
                _ if word_byte(c) => {
                    while word_byte(s.at(s.i)) {
                        s.i += 1;
                    }
                    if kind == Kind::Postgres
                        && s.i == start + 1
                        && c.eq_ignore_ascii_case(&b'e')
                        && s.at(s.i) == b'\''
                    {
                        s.quoted(b'\'', true);
                        What::Text { closed: true }
                    } else {
                        What::Word
                    }
                }
                _ => {
                    s.i += 1;
                    What::Sign(c)
                }
            }
        };
        out.push(Token {
            what,
            start,
            end: s.i,
        });
    }
    out
}

/// Whether the last byte of a quoted text closes it: in `'a''` it is the
/// second half of a doubled quote.
fn closes(text: &[u8], close: u8, kind: Kind) -> bool {
    (close == b']' && kind != Kind::MsSql) || {
        let run = text[1..].iter().rev().take_while(|c| **c == close).count();
        run % 2 == 1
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

/// A name in quotes: `"a b"`, `` `a b` `` in MySQL, `[a b]` in SQL Server.
pub fn quote_name(name: &str, kind: Kind) -> String {
    match kind {
        Kind::MySql => format!("`{}`", name.replace('`', "``")),
        Kind::MsSql => format!("[{}]", name.replace(']', "]]")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// Words that cannot stand for a name without quotes, in one of the
/// dialects or another.
const RESERVED: &[&str] = &[
    "add",
    "all",
    "alter",
    "analyse",
    "analyze",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "authorization",
    "between",
    "both",
    "by",
    "case",
    "cast",
    "check",
    "collate",
    "column",
    "commit",
    "constraint",
    "create",
    "cross",
    "current_date",
    "current_role",
    "current_time",
    "current_timestamp",
    "current_user",
    "default",
    "deferrable",
    "delete",
    "desc",
    "distinct",
    "do",
    "drop",
    "else",
    "end",
    "escape",
    "except",
    "exists",
    "false",
    "fetch",
    "for",
    "foreign",
    "from",
    "full",
    "grant",
    "group",
    "having",
    "ilike",
    "in",
    "index",
    "initially",
    "inner",
    "insert",
    "intersect",
    "into",
    "is",
    "isnull",
    "join",
    "lateral",
    "leading",
    "left",
    "like",
    "limit",
    "localtime",
    "localtimestamp",
    "natural",
    "not",
    "notnull",
    "null",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "outer",
    "over",
    "overlaps",
    "placing",
    "primary",
    "references",
    "returning",
    "right",
    "select",
    "session_user",
    "set",
    "similar",
    "some",
    "symmetric",
    "table",
    "then",
    "to",
    "trailing",
    "transaction",
    "true",
    "union",
    "unique",
    "update",
    "user",
    "using",
    "values",
    "variadic",
    "verbose",
    "when",
    "where",
    "window",
    "with",
];

/// The same, in MySQL and MariaDB only.
const RESERVED_MYSQL: &[&str] = &[
    "accessible",
    "before",
    "bigint",
    "binary",
    "blob",
    "call",
    "cascade",
    "change",
    "char",
    "character",
    "condition",
    "continue",
    "convert",
    "cube",
    "cursor",
    "database",
    "databases",
    "dec",
    "decimal",
    "declare",
    "delayed",
    "describe",
    "div",
    "double",
    "dual",
    "each",
    "elseif",
    "empty",
    "enclosed",
    "escaped",
    "exit",
    "explain",
    "float",
    "force",
    "function",
    "generated",
    "groups",
    "if",
    "ignore",
    "int",
    "integer",
    "interval",
    "key",
    "keys",
    "kill",
    "lag",
    "lead",
    "leave",
    "lines",
    "load",
    "lock",
    "long",
    "loop",
    "match",
    "mod",
    "numeric",
    "of",
    "optimize",
    "option",
    "out",
    "outfile",
    "partition",
    "precision",
    "procedure",
    "purge",
    "range",
    "rank",
    "read",
    "real",
    "recursive",
    "release",
    "rename",
    "repeat",
    "replace",
    "require",
    "restrict",
    "return",
    "revoke",
    "row",
    "row_number",
    "rows",
    "schema",
    "schemas",
    "separator",
    "show",
    "signal",
    "smallint",
    "specific",
    "sql",
    "starting",
    "stored",
    "straight_join",
    "system",
    "terminated",
    "tinyint",
    "trigger",
    "undo",
    "unlock",
    "unsigned",
    "usage",
    "use",
    "varchar",
    "varying",
    "virtual",
    "while",
    "write",
    "xor",
    "zerofill",
];

/// The same, in SQL Server only.
const RESERVED_MSSQL: &[&str] = &[
    "backup",
    "begin",
    "break",
    "browse",
    "bulk",
    "cascade",
    "checkpoint",
    "close",
    "clustered",
    "coalesce",
    "compute",
    "contains",
    "containstable",
    "continue",
    "convert",
    "cursor",
    "database",
    "dbcc",
    "deallocate",
    "declare",
    "deny",
    "disk",
    "distributed",
    "double",
    "dump",
    "errlvl",
    "exec",
    "execute",
    "exit",
    "external",
    "file",
    "fillfactor",
    "freetext",
    "freetexttable",
    "function",
    "goto",
    "holdlock",
    "identity",
    "identity_insert",
    "identitycol",
    "if",
    "key",
    "kill",
    "lineno",
    "load",
    "merge",
    "national",
    "nocheck",
    "nonclustered",
    "nullif",
    "of",
    "off",
    "offsets",
    "open",
    "opendatasource",
    "openquery",
    "openrowset",
    "openxml",
    "option",
    "percent",
    "pivot",
    "plan",
    "precision",
    "print",
    "proc",
    "procedure",
    "public",
    "raiserror",
    "read",
    "readtext",
    "reconfigure",
    "replication",
    "restore",
    "restrict",
    "return",
    "revert",
    "revoke",
    "rollback",
    "rowcount",
    "rowguidcol",
    "rule",
    "save",
    "schema",
    "securityaudit",
    "semantickeyphrasetable",
    "semanticsimilaritydetailstable",
    "semanticsimilaritytable",
    "setuser",
    "shutdown",
    "statistics",
    "system_user",
    "tablesample",
    "textsize",
    "top",
    "tran",
    "trigger",
    "truncate",
    "try_convert",
    "tsequal",
    "unpivot",
    "updatetext",
    "use",
    "varying",
    "view",
    "waitfor",
    "while",
    "within",
    "writetext",
];

/// Whether a word is a keyword rather than a name.
pub(crate) fn is_reserved(word: &str, kind: Kind) -> bool {
    let has = |list: &[&str]| list.iter().any(|w| w.eq_ignore_ascii_case(word));
    has(RESERVED)
        || (kind == Kind::MySql && has(RESERVED_MYSQL))
        || (kind == Kind::MsSql && has(RESERVED_MSSQL))
}

/// A name as it is written in a statement: in quotes only when it needs
/// them.
pub fn name(name: &str, kind: Kind) -> String {
    let plain = name.bytes().enumerate().all(|(i, c)| match c {
        b'a'..=b'z' | b'_' => true,
        // PostgreSQL reads them as small letters
        b'A'..=b'Z' => kind != Kind::Postgres,
        b'0'..=b'9' => i > 0,
        _ => false,
    });
    if plain && !name.is_empty() && !is_reserved(name, kind) {
        name.to_string()
    } else {
        quote_name(name, kind)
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
        // else the letters outside the database's code page are lost
        Kind::MsSql => format!("N'{t}'"),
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
    fn names_are_quoted_when_they_must_be() {
        let (s, p, m) = (Kind::Sqlite, Kind::Postgres, Kind::MySql);
        assert_eq!(name("customer_id2", p), "customer_id2");
        assert_eq!(name("Orders", p), "\"Orders\"");
        assert_eq!(name("Orders", s), "Orders");
        assert_eq!(name("order", s), "\"order\"");
        assert_eq!(name("rank", m), "`rank`");
        assert_eq!(name("rank", p), "rank");
        assert_eq!(name("2nd", m), "`2nd`");
        assert_eq!(name("a b", p), "\"a b\"");
    }

    #[test]
    fn tokens_know_what_is_open() {
        let last = |t: &str, k| tokens(t, k).last().unwrap().what;
        let quoted = |closed| What::Quoted { closed };
        assert_eq!(last("\"a", Kind::Sqlite), quoted(false));
        assert_eq!(last("\"a\"", Kind::Sqlite), quoted(true));
        assert_eq!(last("\"a\"\"", Kind::Sqlite), quoted(false));
        assert_eq!(last("\"", Kind::Sqlite), quoted(false));
        assert_eq!(last("[a", Kind::Sqlite), quoted(false));
        assert_eq!(last("\"a", Kind::MySql), What::Text { closed: false });
        assert_eq!(last("a -- b", Kind::MySql), What::Comment);
        let t: Vec<&str> = tokens("a.b=e'\\'' /* c */+1", Kind::Postgres)
            .iter()
            .map(|t| &"a.b=e'\\'' /* c */+1"[t.start..t.end])
            .collect();
        assert_eq!(t, ["a", ".", "b", "=", "e'\\''", "/* c */", "+", "1"]);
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

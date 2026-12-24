//! What to ask about before a statement runs: whether it drops something, or
//! deletes or changes rows without saying which.
//!
//! It goes by the words of the statement, not by its grammar. A statement
//! that is put together while it runs, or that is inside a routine it calls,
//! is not seen.

use crate::sql::{tokens, Token, What};
use crate::Kind;

/// Why to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harm {
    /// DROP TABLE, DROP DATABASE...
    Drop,
    /// ALTER TABLE ... DROP COLUMN, or a partition.
    DropPart,
    Truncate,
    /// DELETE without WHERE.
    Delete,
    /// UPDATE without WHERE.
    Update,
    /// Anything else that may change the database: only asked about when it
    /// is in production.
    Change,
}

impl Harm {
    pub fn reason(self) -> &'static str {
        match self {
            Harm::Drop => "Deletes what it names, with everything in it",
            Harm::DropPart => "Deletes a part of a table, with its values",
            Harm::Truncate => "Deletes every row",
            Harm::Delete => "Has no WHERE: it can delete every row",
            Harm::Update => "Has no WHERE: it can change every row",
            Harm::Change => "May change the database",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Danger {
    pub harm: Harm,
    /// The part of the statement it is about.
    pub text: String,
}

/// What a statement does that is worth a question. In `production` that is
/// everything that may change something.
pub fn dangers(statement: &str, kind: Kind, production: bool) -> Vec<Danger> {
    let mut out = Vec::new();
    find(statement, kind, 0, &mut out);
    if production && out.is_empty() && writes(statement, kind) {
        out.push(Danger {
            harm: Harm::Change,
            text: statement.to_string(),
        });
    }
    out
}

/// A statement's words, names, literals and signs.
struct Code<'a> {
    sql: &'a str,
    kind: Kind,
    tokens: Vec<Token>,
    /// Upper case; empty for what is no word.
    words: Vec<String>,
}

impl<'a> Code<'a> {
    fn new(sql: &'a str, kind: Kind) -> Self {
        let mut tokens = tokens(sql, kind);
        tokens.retain(|t| t.what != What::Comment);
        let words = tokens
            .iter()
            .map(|t| match t.what {
                What::Word => sql[t.start..t.end].to_ascii_uppercase(),
                _ => String::new(),
            })
            .collect();
        Code {
            sql,
            kind,
            tokens,
            words,
        }
    }

    fn word(&self, i: usize) -> &str {
        self.words.get(i).map_or("", String::as_str)
    }

    fn sign(&self, i: usize, c: u8) -> bool {
        self.tokens.get(i).is_some_and(|t| t.what == What::Sign(c))
    }

    /// A word or a name in quotes.
    fn name(&self, i: usize) -> bool {
        let what = self.tokens.get(i).map(|t| t.what);
        matches!(what, Some(What::Word | What::Quoted { .. }))
    }

    /// SQL Server's `#table` and `@table`: gone with the session anyway.
    fn temporary(&self, i: usize) -> bool {
        self.kind == Kind::MsSql && (self.sign(i, b'#') || self.sign(i, b'@'))
    }

    fn text(&self, from: usize, to: usize) -> String {
        let end = self.tokens[to.max(from + 1) - 1].end;
        self.sql[self.tokens[from].start..end].to_string()
    }

    /// Reads the statement that starts with token `from`.
    fn reach(&self, from: usize) -> Reach {
        // SQL Server needs no `;`: these start the next statement
        const NEXT: &[&str] = &[
            "ALTER",
            "BEGIN",
            "CLOSE",
            "COMMIT",
            "CREATE",
            "DECLARE",
            "DELETE",
            "DROP",
            "ELSE",
            "EXEC",
            "EXECUTE",
            "FETCH",
            "IF",
            "INSERT",
            "OPEN",
            "PRINT",
            "RAISERROR",
            "RETURN",
            "ROLLBACK",
            "SELECT",
            "THROW",
            "TRUNCATE",
            "UPDATE",
            "WHILE",
        ];
        let mut r = Reach::default();
        let (mut depth, mut cases) = (0usize, 0usize);
        let mut i = from + 1;
        while i < self.tokens.len() {
            if self.sign(i, b'(') {
                depth += 1;
            } else if self.sign(i, b')') {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            } else if depth == 0 {
                match self.word(i) {
                    "WHERE" => r.has_where = true,
                    "SET" => r.has_set = true,
                    "CASE" => cases += 1,
                    "END" if cases > 0 => cases -= 1,
                    "END" => break,
                    // DROP TABLE IF EXISTS
                    "IF" if self.word(from) == "DROP" => {}
                    w if self.kind == Kind::MsSql && cases == 0 && NEXT.contains(&w) => break,
                    _ if self.sign(i, b';') => break,
                    _ => {}
                }
            }
            i += 1;
        }
        r.end = i;
        r
    }
}

#[derive(Default)]
struct Reach {
    /// The token after the statement.
    end: usize,
    /// These are in the statement itself, not in a query inside of it.
    has_where: bool,
    has_set: bool,
}

fn find(sql: &str, kind: Kind, depth: usize, out: &mut Vec<Danger>) {
    const WORDS: &[&str] = &[
        "DROP",
        "TRUNCATE",
        "DELETE",
        "UPDATE",
        "REPLACE",
        "DO",
        "EXEC",
        "EXECUTE",
        "PREPARE",
        "SP_EXECUTESQL",
    ];
    let c = Code::new(sql, kind);
    if !c.words.iter().any(|w| WORDS.contains(&w.as_str())) {
        return;
    }
    let first = c.word(0);
    // the body of a routine does not run when it is made
    if matches!(first, "CREATE" | "ALTER") {
        let head = c.words.iter().take(12).take_while(|w| *w != "TABLE");
        let routine = |w: &String| {
            matches!(
                w.as_str(),
                "PROCEDURE" | "PROC" | "FUNCTION" | "TRIGGER" | "VIEW" | "EVENT" | "RULE"
            )
        };
        if head.into_iter().any(routine) {
            return;
        }
    }
    // a plan runs the statement only when it is measured
    let plan = matches!(first, "EXPLAIN" | "DESCRIBE" | "DESC");
    if plan && !c.words.iter().any(|w| w == "ANALYZE" || w == "ANALYSE") {
        return;
    }
    // MariaDB: the table there was is dropped
    if c.words.len() > 3 && c.words[..4] == ["CREATE", "OR", "REPLACE", "TABLE"] {
        out.push(Danger {
            harm: Harm::Drop,
            text: sql.to_string(),
        });
    }
    // where the ALTER being read starts, until one of its parts is found
    let mut alter = None;
    let mut told = false;
    // the strings that follow are run
    let mut runs = false;
    for i in 0..c.tokens.len() {
        if c.sign(i, b';') {
            (alter, told, runs) = (None, false, false);
            continue;
        }
        if let What::Text { .. } = c.tokens[i].what {
            // each is shorter than the one around it, but there may be many
            if runs && depth < 4 {
                let t = c.tokens[i];
                find(&inner(&sql[t.start..t.end]), kind, depth + 1, out);
            }
            continue;
        }
        let before = i.checked_sub(1);
        let prev = before.map_or("", |b| c.word(b));
        // a column of that name, not a statement
        if before.is_some_and(|b| c.sign(b, b'.')) || matches!(prev, "AS" | "SELECT") {
            continue;
        }
        let listed = before.is_some_and(|b| c.sign(b, b','));
        let next = c.word(i + 1);
        let harm = match c.word(i) {
            "ALTER" => {
                if alter.is_none() || prev != "TABLE" && next == "TABLE" {
                    (alter, told) = (Some(i), false);
                }
                None
            }
            "EXEC" | "EXECUTE" | "PREPARE" | "SP_EXECUTESQL" => {
                runs = true;
                None
            }
            "DO" if i == 0 => {
                runs = true;
                None
            }
            // GRANT DROP ON ...
            "DROP" if !c.name(i + 1) || next == "ON" => None,
            "DROP" if alter.is_some() && !(kind == Kind::MsSql && is_object(next)) => {
                // SQL Server: DROP CONSTRAINT a, COLUMN b
                let end = c.reach(i).end;
                let column = (i + 2..end).any(|j| c.sign(j - 1, b',') && c.word(j) == "COLUMN");
                (!told && (column || !keeps_values(next))).then_some(Harm::DropPart)
            }
            "DROP" if listed || matches!(next, "TEMPORARY" | "PREPARE") => None,
            "DROP" => {
                let exists = c.word(i + 2) == "IF" && c.word(i + 3) == "EXISTS";
                let name = if exists { i + 4 } else { i + 2 };
                let more = (name..c.reach(i).end).any(|j| c.sign(j, b','));
                (!c.temporary(name) || more).then_some(Harm::Drop)
            }
            "TRUNCATE" => {
                let name = if next == "TABLE" { i + 2 } else { i + 1 };
                // not TRUNCATE(x, 1), nor GRANT TRUNCATE ON
                (c.name(name) && next != "ON" && !listed).then_some(Harm::Truncate)
            }
            "DELETE" if !listed && deletes(&c, i, prev) => Some(Harm::Delete),
            "UPDATE" if !listed && updates(&c, i, prev) => Some(Harm::Update),
            _ => None,
        };
        let Some(harm) = harm else { continue };
        let from = match (harm, alter) {
            (Harm::DropPart, Some(a)) => {
                told = true;
                a
            }
            _ => i,
        };
        out.push(Danger {
            harm,
            text: c.text(from, c.reach(i).end),
        });
    }
}

/// Things SQL Server drops: DROP TABLE after an ALTER TABLE without `;`.
fn is_object(word: &str) -> bool {
    matches!(
        word,
        "TABLE"
            | "DATABASE"
            | "SCHEMA"
            | "VIEW"
            | "PROCEDURE"
            | "PROC"
            | "FUNCTION"
            | "TRIGGER"
            | "SEQUENCE"
            | "SYNONYM"
            | "TYPE"
            | "USER"
            | "LOGIN"
            | "ROLE"
    )
}

/// What ALTER drops without losing values: ALTER COLUMN a DROP NOT NULL.
fn keeps_values(word: &str) -> bool {
    matches!(
        word,
        "NOT"
            | "DEFAULT"
            | "IDENTITY"
            | "EXPRESSION"
            | "CONSTRAINT"
            | "INDEX"
            | "KEY"
            | "PRIMARY"
            | "FOREIGN"
            | "CHECK"
            | "MEMBER"
    )
}

/// ON DELETE CASCADE, ON UPDATE SET NULL. SQL Server's SET NOCOUNT ON can
/// come right before a statement.
fn is_action(prev: &str, next: &str, kind: Kind) -> bool {
    prev == "ON" && (kind != Kind::MsSql || matches!(next, "NO" | "CASCADE" | "SET"))
}

/// The first token of a statement's table, past the words before it, and
/// whether they show that a table comes.
fn target(c: &Code, i: usize) -> (usize, bool) {
    let mut j = i + 1;
    let mut sure = false;
    loop {
        match c.word(j) {
            "FROM" | "ONLY" => sure = true,
            "LOW_PRIORITY" | "QUICK" | "IGNORE" | "HISTORY" | "PERCENT" => {}
            // SQLite: UPDATE OR REPLACE
            "OR" => j += 1,
            "TOP" if c.sign(j + 1, b'(') => {
                while j < c.tokens.len() && !c.sign(j, b')') {
                    j += 1;
                }
            }
            "TOP" => j += 1,
            _ => return (j, sure),
        }
        j += 1;
    }
}

/// Whether DELETE at `i` starts a statement without WHERE.
fn deletes(c: &Code, i: usize, prev: &str) -> bool {
    let next = c.word(i + 1);
    if is_action(prev, next, c.kind) {
        return false;
    }
    let (table, sure) = target(c, i);
    // MySQL and SQL Server: DELETE a FROM a JOIN b
    let bare = matches!(c.kind, Kind::MySql | Kind::MsSql)
        && c.name(table)
        // GRANT DELETE ON, MERGE ... THEN DELETE OUTPUT
        && !matches!(next, "ON" | "TO" | "WHEN" | "OUTPUT" | "OPTION");
    (sure || bare) && !c.temporary(table) && !c.reach(i).has_where
}

/// Whether UPDATE at `i` starts a statement without WHERE.
fn updates(c: &Code, i: usize, prev: &str) -> bool {
    let next = c.word(i + 1);
    // SELECT ... FOR UPDATE, ON DUPLICATE KEY UPDATE; DO UPDATE SET and
    // MERGE ... THEN UPDATE SET are about the rows already found
    if matches!(prev, "FOR" | "KEY") || next == "SET" || is_action(prev, next, c.kind) {
        return false;
    }
    let (table, sure) = target(c, i);
    if !(sure || c.name(table)) || c.temporary(table) {
        return false;
    }
    let r = c.reach(i);
    r.has_set && !r.has_where
}

/// The text of a string literal: `'a''b'`, `E'a'`, `$x$a$x$`.
fn inner(literal: &str) -> String {
    let t = literal.trim_start_matches(['e', 'E']);
    if let Some(rest) = t.strip_prefix('$') {
        let tag = rest.find('$').map_or(t.len(), |i| i + 2);
        let end = t.len().saturating_sub(tag).max(tag);
        return t.get(tag..end).unwrap_or_default().to_string();
    }
    let Some(q) = t.chars().next() else {
        return String::new();
    };
    let t = &t[q.len_utf8()..];
    let t = t.strip_suffix(q).unwrap_or(t);
    t.replace(&format!("{q}{q}"), &q.to_string())
}

/// Whether a statement may change the database, by its words. A function
/// that a query calls can too: that is not seen.
fn writes(statement: &str, kind: Kind) -> bool {
    let c = Code::new(statement, kind);
    let has = |words: &[&str]| c.words.iter().any(|w| words.contains(&w.as_str()));
    // `(SELECT ...) UNION ...`
    let Some(first) = c.words.iter().position(|w| !w.is_empty()) else {
        return false;
    };
    match c.word(first) {
        "SHOW" | "HELP" | "COMMIT" | "ROLLBACK" | "ABORT" | "SAVEPOINT" | "RELEASE" => {
            return kind == Kind::MsSql && changes(&c)
        }
        "EXPLAIN" | "DESCRIBE" | "DESC" if !has(&["ANALYZE", "ANALYSE"]) => return false,
        "PRAGMA" => return (0..c.tokens.len()).any(|i| c.sign(i, b'=')),
        // of the server, not of this session
        "SET" if has(&["GLOBAL", "PERSIST", "PERSIST_ONLY", "PASSWORD"]) => return true,
        "SELECT" | "WITH" | "VALUES" | "TABLE" | "SET" | "USE" | "BEGIN" | "START" | "END"
        | "SAVE" | "DECLARE" | "IF" | "WHILE" | "PRINT" | "WAITFOR" | "FETCH" | "OPEN"
        | "CLOSE" | "DEALLOCATE" | "EXPLAIN" | "DESCRIBE" | "DESC" => {}
        _ => return true,
    }
    changes(&c)
}

/// Whether one of the words changes something.
fn changes(c: &Code) -> bool {
    (0..c.words.len()).any(|i| match c.word(i) {
        // SELECT ... INTO makes a table, or a file
        "INSERT" | "DELETE" | "MERGE" | "INTO" => true,
        "UPDATE" => i == 0 || !matches!(c.word(i - 1), "FOR" | "KEY"),
        // in a script of SQL Server, whose statements need no `;`
        "DROP" | "TRUNCATE" | "ALTER" | "CREATE" | "EXEC" | "EXECUTE" | "GRANT" | "REVOKE"
        | "DENY" | "BACKUP" | "RESTORE" => c.kind == Kind::MsSql,
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn harms(sql: &str, kind: Kind) -> Vec<Harm> {
        let found = dangers(sql, kind, false);
        found.into_iter().map(|d| d.harm).collect()
    }

    #[test]
    fn asks_about_what_is_lost() {
        for k in Kind::ALL {
            for (sql, harm) in [
                ("DROP TABLE orders", Harm::Drop),
                ("drop table if exists orders", Harm::Drop),
                ("/* old */ DROP VIEW v", Harm::Drop),
                ("ALTER TABLE t DROP COLUMN c", Harm::DropPart),
                ("DELETE FROM t", Harm::Delete),
                ("delete from t -- where id = 1", Harm::Delete),
                ("UPDATE t SET a = 'x where y'", Harm::Update),
                (
                    "UPDATE t SET a = (SELECT b FROM u WHERE u.id = 1)",
                    Harm::Update,
                ),
            ] {
                assert_eq!(harms(sql, k), [harm], "{k:?}: {sql}");
            }
        }
        let k = Kind::Postgres;
        assert_eq!(harms("TRUNCATE orders, items", k), [Harm::Truncate]);
        assert_eq!(
            harms(
                "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d WHERE a = 1",
                k
            ),
            [Harm::Delete]
        );
        assert_eq!(
            harms("DO $$ BEGIN EXECUTE 'DROP TABLE t'; END $$", k),
            [Harm::Drop]
        );
        assert_eq!(harms("EXPLAIN ANALYZE DELETE FROM t", k), [Harm::Delete]);
        let k = Kind::MySql;
        assert_eq!(
            harms("DELETE a FROM a JOIN b ON a.x = b.x", k),
            [Harm::Delete]
        );
        assert_eq!(harms("CREATE OR REPLACE TABLE t (a int)", k), [Harm::Drop]);
        let k = Kind::MsSql;
        let script = "SET NOCOUNT ON DELETE FROM a UPDATE b SET c = CASE WHEN d = 1 THEN 2 ELSE 3 END SELECT * FROM a WHERE x = 1";
        let found = dangers(script, k, false);
        let texts: Vec<&str> = found.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "DELETE FROM a",
                "UPDATE b SET c = CASE WHEN d = 1 THEN 2 ELSE 3 END"
            ]
        );
        assert_eq!(harms("EXEC('DROP TABLE t')", k), [Harm::Drop]);
        assert_eq!(
            harms("ALTER TABLE t DROP CONSTRAINT a, COLUMN b", k),
            [Harm::DropPart]
        );
    }

    #[test]
    fn leaves_the_rest_alone() {
        for k in Kind::ALL {
            for sql in [
                "SELECT * FROM t",
                "SELECT 'DROP TABLE t', \"delete\" FROM t",
                "DELETE FROM t WHERE id = 1",
                "UPDATE t SET a = 1 WHERE id = 1",
                "INSERT INTO log VALUES ('DELETE FROM t')",
                "CREATE TABLE a (b int REFERENCES c (d) ON DELETE CASCADE ON UPDATE SET NULL)",
                "CREATE TRIGGER x AFTER DELETE ON t BEGIN DELETE FROM u; END",
                "ALTER TABLE t DROP CONSTRAINT c",
                "GRANT DELETE, UPDATE, DROP ON t TO ann",
                "EXPLAIN DELETE FROM t",
            ] {
                assert_eq!(harms(sql, k), [], "{k:?}: {sql}");
            }
        }
        for (sql, k) in [
            ("SELECT * FROM t FOR UPDATE", Kind::Postgres),
            (
                "INSERT INTO t VALUES (1) ON CONFLICT (a) DO UPDATE SET a = 2",
                Kind::Postgres,
            ),
            (
                "ALTER TABLE t ALTER COLUMN a DROP NOT NULL",
                Kind::Postgres,
            ),
            (
                "INSERT INTO t VALUES (1) ON DUPLICATE KEY UPDATE a = 2",
                Kind::MySql,
            ),
            ("SELECT TRUNCATE(a, 1) FROM t", Kind::MySql),
            ("DROP TEMPORARY TABLE t", Kind::MySql),
            ("DROP TABLE IF EXISTS #t", Kind::MsSql),
            ("DELETE FROM @t", Kind::MsSql),
            ("UPDATE STATISTICS t", Kind::MsSql),
            (
                "MERGE a USING b ON a.x = b.x WHEN MATCHED THEN UPDATE SET y = 1 WHEN NOT MATCHED BY SOURCE THEN DELETE",
                Kind::MsSql,
            ),
        ] {
            assert_eq!(harms(sql, k), [], "{sql}");
        }
    }

    #[test]
    fn asks_about_every_change_in_production() {
        let asks = |sql: &str, k| !dangers(sql, k, true).is_empty();
        for sql in [
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 1 WHERE id = 1",
            "CREATE TABLE t (a int)",
            "WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x",
        ] {
            for k in Kind::ALL {
                assert!(asks(sql, k), "{k:?}: {sql}");
            }
        }
        for sql in [
            "SELECT * FROM t",
            "(SELECT 1)",
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "BEGIN",
            "COMMIT",
            "ROLLBACK",
        ] {
            for k in Kind::ALL {
                assert!(!asks(sql, k), "{k:?}: {sql}");
            }
        }
        assert!(!asks("SHOW CREATE TABLE t", Kind::MySql));
        assert!(asks("SET GLOBAL max_connections = 1", Kind::MySql));
    }
}

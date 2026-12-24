//! How tables are made: their columns, keys, indexes and links to other
//! tables, read from the database, changed, and the SQL that makes them so.
//!
//! What a design does not know about a table (checks, partial indexes...)
//! is never lost silently: it stays, or the change is refused.

use crate::schema::{rows, text, yes, MSSQL_COLUMNS, MSSQL_KEY, MSSQL_TYPE};
use crate::sql::{self, quote_name, quote_table, quote_text, What};
use crate::{Backend, Kind, Result};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColumnDesign {
    /// Names it within its table, also when its name changes.
    pub id: u32,
    pub name: String,
    /// As a statement writes it: `varchar(20)`.
    pub ty: String,
    /// `COLLATE x`, which belongs to a type of text.
    collation: String,
    pub not_null: bool,
    /// The database counts it up.
    pub auto: bool,
    /// An expression; empty: none.
    pub default: String,
    /// SQL Server names each default.
    default_name: String,
    /// Computed from other columns, by [`ColumnDesign::default`].
    pub generated: bool,
    /// What else its definition says, kept as it is.
    extra: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexDesign {
    pub id: u32,
    pub name: String,
    /// Of columns, by their ids.
    pub columns: Vec<u32>,
    pub unique: bool,
    /// A UNIQUE constraint rather than an index of its own.
    pub constraint: bool,
    /// It has more to it than its columns: it can only be dropped.
    pub locked: bool,
    /// The statement that makes it, in SQLite.
    sql: String,
}

/// A foreign key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Link {
    pub id: u32,
    pub name: String,
    pub columns: Vec<u32>,
    /// Empty: the table's own.
    pub to_schema: String,
    /// Empty: the table itself.
    pub to_table: String,
    /// Empty: the primary key.
    pub to_columns: Vec<String>,
    /// `CASCADE`...; empty: nothing special.
    pub on_delete: String,
    pub on_update: String,
    /// It has options that are not shown: it can only be dropped.
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableDesign {
    pub schema: String,
    pub name: String,
    pub columns: Vec<ColumnDesign>,
    /// The primary key, by the ids of its columns.
    pub key: Vec<u32>,
    pub key_name: String,
    pub indexes: Vec<IndexDesign>,
    pub links: Vec<Link>,
    /// SQLite: why the table cannot be made anew, which some changes need.
    rigid: Option<String>,
    /// SQLite: the statements that make its triggers.
    triggers: Vec<String>,
    /// The last id given.
    last: u32,
}

/// What can happen to a row when the one it refers to is deleted.
pub fn actions(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::MsSql => &["", "CASCADE", "SET NULL", "SET DEFAULT"],
        Kind::MySql => &["", "RESTRICT", "CASCADE", "SET NULL"],
        _ => &["", "RESTRICT", "CASCADE", "SET NULL", "SET DEFAULT"],
    }
}

/// The types offered for a column; others can be typed.
pub fn types(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Sqlite => &["INTEGER", "TEXT", "REAL", "NUMERIC", "BLOB"],
        Kind::Postgres => &[
            "integer",
            "bigint",
            "smallint",
            "numeric(12,2)",
            "double precision",
            "boolean",
            "text",
            "varchar(255)",
            "date",
            "time",
            "timestamp",
            "timestamptz",
            "uuid",
            "jsonb",
            "bytea",
        ],
        Kind::MySql => &[
            "int",
            "bigint",
            "smallint",
            "tinyint(1)",
            "decimal(12,2)",
            "double",
            "varchar(255)",
            "text",
            "date",
            "time",
            "datetime",
            "timestamp",
            "json",
            "blob",
        ],
        Kind::MsSql => &[
            "int",
            "bigint",
            "smallint",
            "bit",
            "decimal(12,2)",
            "float",
            "nvarchar(255)",
            "nvarchar(max)",
            "varchar(255)",
            "date",
            "time",
            "datetime2",
            "datetimeoffset",
            "uniqueidentifier",
            "varbinary(max)",
        ],
    }
}

impl ColumnDesign {
    /// Whether two columns differ in more than the name.
    fn differs(&self, other: &ColumnDesign) -> bool {
        ColumnDesign {
            name: String::new(),
            ..self.clone()
        } != ColumnDesign {
            name: String::new(),
            ..other.clone()
        }
    }

    /// Its type, and how its text is sorted.
    fn full_type(&self) -> String {
        let ty = self.ty.trim();
        let low = ty.to_ascii_lowercase();
        let is_text = ["char", "text", "enum", "set(", "sysname"]
            .iter()
            .any(|w| low.contains(w));
        if self.collation.is_empty() || !is_text || low.contains("collate") {
            ty.to_string()
        } else {
            format!("{ty} {}", self.collation)
        }
    }

    fn default_sql(&self, kind: Kind) -> String {
        let d = self.default.trim();
        // SQLite wants expressions in brackets, and tells them without
        if kind == Kind::Sqlite && !d.is_empty() && !is_literal(d) {
            format!("({d})")
        } else {
            d.to_string()
        }
    }
}

/// Whether `new` is the same type of text with room for more, as in
/// `varchar(40)` and `varchar(60)`.
fn is_longer(old: &str, new: &str) -> bool {
    let parts = |t: &str| {
        let t = t.trim().to_ascii_lowercase();
        let (base, room) = t.strip_suffix(')')?.split_once('(')?;
        let base = base.trim().to_string();
        let room: u32 = room.trim().parse().ok()?;
        let text = ["varchar", "nvarchar", "varbinary"].contains(&base.as_str());
        text.then_some((base, room))
    };
    match (parts(old), parts(new)) {
        (Some(a), Some(b)) => a.0 == b.0 && a.1 <= b.1,
        _ => false,
    }
}

/// Whether SQLite takes a default as it is.
fn is_literal(d: &str) -> bool {
    let word = d.to_ascii_uppercase();
    let number = d.strip_prefix(['-', '+']).unwrap_or(d);
    let quoted = |q: char| d.len() > 1 && d.starts_with(q) && d.ends_with(q);
    let single = || sql::tokens(d, Kind::Sqlite).len() == 1;
    matches!(
        word.as_str(),
        "NULL" | "TRUE" | "FALSE" | "CURRENT_TIMESTAMP" | "CURRENT_DATE" | "CURRENT_TIME"
    ) || (number.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && number.parse::<f64>().is_ok())
        || ((quoted('\'') || quoted('"')) && single())
        || (word.starts_with("X'") && word.ends_with('\''))
        || (d.starts_with('(') && d.ends_with(')') && whole_bracket(d))
}

/// Whether the first bracket closes at the end.
fn whole_bracket(d: &str) -> bool {
    let mut depth = 0;
    let all = sql::tokens(d, Kind::Sqlite);
    for (i, t) in all.iter().enumerate() {
        match t.what {
            What::Sign(b'(') => depth += 1,
            What::Sign(b')') => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return i + 1 == all.len();
        }
    }
    false
}

impl TableDesign {
    /// A new table, with a column to count its rows.
    pub fn new(schema: &str, kind: Kind) -> TableDesign {
        let mut t = TableDesign {
            schema: schema.into(),
            ..Default::default()
        };
        let id = t.add_column(kind);
        let c = &mut t.columns[0];
        c.name = "id".into();
        c.auto = true;
        c.not_null = true;
        t.key.push(id);
        t
    }

    fn id(&mut self) -> u32 {
        self.last += 1;
        self.last
    }

    pub fn column(&self, id: u32) -> Option<&ColumnDesign> {
        self.columns.iter().find(|c| c.id == id)
    }

    pub fn column_named(&self, name: &str) -> Option<&ColumnDesign> {
        self.columns.iter().find(|c| c.name == name)
    }

    pub fn names(&self, ids: &[u32]) -> Vec<String> {
        ids.iter()
            .filter_map(|i| Some(self.column(*i)?.name.clone()))
            .collect()
    }

    pub fn add_column(&mut self, kind: Kind) -> u32 {
        let id = self.id();
        self.columns.push(ColumnDesign {
            id,
            ty: types(kind)[0].into(),
            ..Default::default()
        });
        id
    }

    /// Removes a column, also from the key, the indexes and the links.
    pub fn remove_column(&mut self, id: u32) {
        self.columns.retain(|c| c.id != id);
        self.key.retain(|c| *c != id);
        for i in &mut self.indexes {
            i.columns.retain(|c| *c != id);
        }
        // (an index of expressions has no columns from the start)
        self.indexes.retain(|i| !i.columns.is_empty() || i.locked);
        self.links.retain(|l| !l.columns.contains(&id));
    }

    pub fn add_index(&mut self, columns: Vec<u32>) {
        let id = self.id();
        let name = format!("{}_{}_idx", self.name, self.names(&columns).join("_"));
        let name = name.chars().take(60).collect();
        self.indexes.push(IndexDesign {
            id,
            name,
            columns,
            ..Default::default()
        });
    }

    pub fn add_link(&mut self, link: Link) {
        let id = self.id();
        self.links.push(Link { id, ..link });
    }

    /// What is missing or wrong, before any SQL is made.
    pub fn problem(&self, kind: Kind) -> Option<String> {
        if self.name.trim().is_empty() {
            return Some("The table needs a name.".into());
        }
        if self.columns.is_empty() {
            return Some("The table needs a column.".into());
        }
        for (i, c) in self.columns.iter().enumerate() {
            if c.name.trim().is_empty() {
                return Some(format!("Column {} needs a name.", i + 1));
            }
            let same = |o: &ColumnDesign| o.name.eq_ignore_ascii_case(&c.name);
            if self.columns[..i].iter().any(same) {
                return Some(format!("There are two columns named {}.", c.name));
            }
            if c.ty.trim().is_empty() && kind != Kind::Sqlite && !c.generated {
                return Some(format!("The column {} needs a type.", c.name));
            }
            if c.auto && kind == Kind::Sqlite && self.key != [c.id] {
                return Some(format!(
                    "{} can count up only as the whole primary key.",
                    c.name
                ));
            }
        }
        for i in &self.indexes {
            if i.name.trim().is_empty() && !i.constraint {
                return Some("An index needs a name.".into());
            }
            if i.columns.is_empty() && !i.locked {
                return Some(format!("The index {} needs a column.", i.name));
            }
        }
        for l in &self.links {
            if l.columns.is_empty()
                || (!l.to_columns.is_empty() && l.columns.len() != l.to_columns.len())
                || l.to_columns.iter().any(String::is_empty)
            {
                return Some("A foreign key needs a column on both sides.".into());
            }
        }
        None
    }

    fn quoted(&self, ids: &[u32], kind: Kind) -> String {
        let all: Vec<String> = self
            .names(ids)
            .iter()
            .map(|n| quote_name(n, kind))
            .collect();
        all.join(", ")
    }

    /// Whether a column must have a value: as it says, or by the key.
    fn must(&self, c: &ColumnDesign, kind: Kind) -> bool {
        // SQLite's keys may be NULL
        c.not_null || (kind != Kind::Sqlite && self.key.contains(&c.id))
    }

    /// `"name" type NOT NULL DEFAULT ...`.
    fn column_sql(&self, c: &ColumnDesign, kind: Kind) -> String {
        let name = quote_name(&c.name, kind);
        if c.generated && kind == Kind::MsSql {
            return format!("{name} AS {}{}", c.default, c.extra);
        }
        let mut out = format!("{name} {}", c.full_type()).trim_end().to_string();
        let default = c.default_sql(kind);
        let default = if c.default.trim().is_empty() || c.auto {
            String::new()
        } else {
            format!(" DEFAULT {default}")
        };
        let not_null = if self.must(c, kind) { " NOT NULL" } else { "" };
        match kind {
            Kind::Sqlite if c.auto => {
                return format!("{name} INTEGER PRIMARY KEY AUTOINCREMENT");
            }
            Kind::Sqlite => {
                out.push_str(not_null);
                out.push_str(&default);
            }
            Kind::Postgres => {
                if c.auto {
                    out.push_str(" GENERATED BY DEFAULT AS IDENTITY");
                }
                out.push_str(&default);
                out.push_str(not_null);
            }
            Kind::MySql => {
                out.push_str(if not_null.is_empty() {
                    " NULL"
                } else {
                    not_null
                });
                out.push_str(&default);
                if c.auto {
                    out.push_str(" AUTO_INCREMENT");
                }
                out.push_str(&c.extra);
            }
            Kind::MsSql => {
                if c.auto {
                    out.push_str(if c.extra.is_empty() {
                        " IDENTITY(1,1)"
                    } else {
                        &c.extra
                    });
                }
                out.push_str(&default);
                out.push_str(if not_null.is_empty() {
                    " NULL"
                } else {
                    not_null
                });
            }
        }
        out
    }

    /// `FOREIGN KEY (...) REFERENCES ...`. `own`: the table's name now;
    /// `before`: the columns' names as they were, for a link to itself.
    fn link_sql(&self, l: &Link, own: &str, before: Option<&TableDesign>, kind: Kind) -> String {
        let itself = l.to_table.is_empty();
        let to = match (itself, kind) {
            (true, Kind::Sqlite) => quote_name(own, kind),
            (true, _) => quote_table(&self.schema, own, kind),
            (false, Kind::Sqlite) => quote_name(&l.to_table, kind),
            (false, _) => {
                let schema = if l.to_schema.is_empty() {
                    &self.schema
                } else {
                    &l.to_schema
                };
                quote_table(schema, &l.to_table, kind)
            }
        };
        let columns: Vec<String> = l
            .to_columns
            .iter()
            .map(|c| {
                let now = before
                    .filter(|_| itself)
                    .and_then(|b| self.column(b.column_named(c)?.id));
                quote_name(now.map_or(c, |n| &n.name), kind)
            })
            .collect();
        let mut out = String::new();
        if !l.name.trim().is_empty() && kind != Kind::Sqlite {
            out = format!("CONSTRAINT {} ", quote_name(l.name.trim(), kind));
        }
        out.push_str(&format!(
            "FOREIGN KEY ({}) REFERENCES {to}",
            self.quoted(&l.columns, kind)
        ));
        if !columns.is_empty() {
            out.push_str(&format!(" ({})", columns.join(", ")));
        }
        for (when, what) in [("DELETE", &l.on_delete), ("UPDATE", &l.on_update)] {
            if !what.is_empty() {
                out.push_str(&format!(" ON {when} {what}"));
            }
        }
        out
    }

    fn key_sql(&self, kind: Kind) -> String {
        let name = match kind {
            Kind::Postgres | Kind::MsSql if !self.key_name.is_empty() => {
                format!("CONSTRAINT {} ", quote_name(&self.key_name, kind))
            }
            _ => String::new(),
        };
        format!("{name}PRIMARY KEY ({})", self.quoted(&self.key, kind))
    }

    fn unique_sql(&self, i: &IndexDesign, kind: Kind) -> String {
        let name = match kind {
            Kind::Sqlite => String::new(),
            _ => format!("CONSTRAINT {} ", quote_name(&i.name, kind)),
        };
        format!("{name}UNIQUE ({})", self.quoted(&i.columns, kind))
    }

    /// `CREATE INDEX ...`, on the table with the name `own`.
    fn index_sql(&self, i: &IndexDesign, own: &str, kind: Kind) -> String {
        if i.locked && !i.sql.is_empty() {
            return i.sql.clone();
        }
        let unique = if i.unique { "UNIQUE " } else { "" };
        // SQLite: the index is named with the schema, the table without
        let (name, on) = match kind {
            Kind::Sqlite => (
                quote_table(&self.schema, &i.name, kind),
                quote_name(own, kind),
            ),
            _ => (
                quote_name(&i.name, kind),
                quote_table(&self.schema, own, kind),
            ),
        };
        format!(
            "CREATE {unique}INDEX {name} ON {on} ({})",
            self.quoted(&i.columns, kind)
        )
    }

    /// `CREATE TABLE ...`; `own` is its name for links to itself.
    fn table_sql(&self, name: &str, own: &str, before: Option<&TableDesign>, kind: Kind) -> String {
        let mut lines: Vec<String> = self
            .columns
            .iter()
            .map(|c| self.column_sql(c, kind))
            .collect();
        let counted = kind == Kind::Sqlite && self.columns.iter().any(|c| c.auto);
        if !self.key.is_empty() && !counted {
            lines.push(self.key_sql(kind));
        }
        for i in &self.indexes {
            if i.constraint {
                lines.push(self.unique_sql(i, kind));
            } else if kind == Kind::MySql {
                lines.push(self.mysql_index(i));
            }
        }
        for l in &self.links {
            lines.push(self.link_sql(l, own, before, kind));
        }
        format!(
            "CREATE TABLE {} (\n    {}\n)",
            quote_table(&self.schema, name, kind),
            lines.join(",\n    ")
        )
    }

    fn mysql_index(&self, i: &IndexDesign) -> String {
        format!(
            "{}INDEX {} ({})",
            if i.unique { "UNIQUE " } else { "" },
            quote_name(&i.name, Kind::MySql),
            self.quoted(&i.columns, Kind::MySql)
        )
    }

    /// The statements that make the table, without `;`.
    pub fn create(&self, kind: Kind) -> Vec<String> {
        let mut out = vec![self.table_sql(&self.name, &self.name, None, kind)];
        if kind != Kind::MySql {
            let own = self.indexes.iter().filter(|i| !i.constraint);
            out.extend(own.map(|i| self.index_sql(i, &self.name, kind)));
        }
        out
    }

    /// The statement that drops the table.
    pub fn drop_sql(&self, kind: Kind) -> String {
        format!("DROP TABLE {}", quote_table(&self.schema, &self.name, kind))
    }

    /// The statements that make this table of `old`, without `;`. Empty:
    /// nothing changed.
    pub fn change(
        &self,
        old: &TableDesign,
        kind: Kind,
    ) -> std::result::Result<Vec<String>, String> {
        if let Some(p) = self.problem(kind) {
            return Err(p);
        }
        for c in &self.columns {
            let was = old.column(c.id);
            if was.is_some_and(|o| o.auto != c.auto) && matches!(kind, Kind::Postgres | Kind::MsSql)
            {
                return Err(format!(
                    "Whether {} counts up cannot be changed once the table exists. Add a new column for it.",
                    c.name
                ));
            }
        }
        let list = match kind {
            Kind::Sqlite => self.change_sqlite(old)?,
            Kind::MySql => self.change_mysql(old),
            _ => self.change_server(old, kind),
        };
        // a type or default with a `;` in it, or a quote that stays open
        if let Some(bad) = list.iter().find(|s| sql::split(s, kind).len() != 1) {
            return Err(format!("This would not be a single statement:\n{bad}"));
        }
        Ok(list)
    }

    fn gone<'a>(&self, old: &'a TableDesign) -> Parts<'a> {
        Parts {
            links: old
                .links
                .iter()
                .filter(|l| !self.links.contains(l))
                .collect(),
            indexes: old
                .indexes
                .iter()
                .filter(|i| !self.indexes.contains(i))
                .collect(),
            columns: old
                .columns
                .iter()
                .filter(|c| self.column(c.id).is_none())
                .collect(),
        }
    }

    fn made<'a>(&'a self, old: &TableDesign) -> Parts<'a> {
        old.gone(self)
    }

    /// PostgreSQL and SQL Server.
    fn change_server(&self, old: &TableDesign, kind: Kind) -> Vec<String> {
        let ms = kind == Kind::MsSql;
        let table = quote_table(&old.schema, &old.name, kind);
        let name = |n: &str| quote_name(n, kind);
        let mut out = Vec::new();
        let mut alter = |what: String| out.push(format!("ALTER TABLE {table} {what}"));
        let (mut gone, mut made) = (self.gone(old), self.made(old));
        // SQL Server changes no column that an index, a link or the key
        // uses: they are made again
        let mut again = Vec::new();
        if ms {
            for c in self.columns.iter().filter(|c| !c.generated) {
                let Some(was) = old.column(c.id) else {
                    continue;
                };
                let null = self.must(c, kind) != old.must(was, kind);
                if null || (c.full_type() != was.full_type() && !is_longer(&was.ty, &c.ty)) {
                    again.push(c.id);
                }
            }
        }
        let used = |ids: &[u32]| ids.iter().any(|id| again.contains(id));
        for i in self.indexes.iter().filter(|i| !i.locked) {
            if let Some(was) = old.indexes.iter().find(|o| *o == i && used(&i.columns)) {
                gone.indexes.push(was);
                made.indexes.push(i);
            }
        }
        for l in self.links.iter().filter(|l| !l.locked) {
            if let Some(was) = old.links.iter().find(|o| *o == l && used(&l.columns)) {
                gone.links.push(was);
                made.links.push(l);
            }
        }
        for l in &gone.links {
            alter(format!("DROP CONSTRAINT {}", name(&l.name)));
        }
        for i in gone.indexes.iter().filter(|i| i.constraint) {
            alter(format!("DROP CONSTRAINT {}", name(&i.name)));
        }
        let new_key = self.key != old.key || used(&self.key);
        if new_key && !old.key.is_empty() {
            alter(format!("DROP CONSTRAINT {}", name(&old.key_name)));
        }
        let plain: Vec<String> = gone
            .indexes
            .iter()
            .filter(|i| !i.constraint)
            .map(|i| match ms {
                true => format!("DROP INDEX {} ON {table}", name(&i.name)),
                false => format!("DROP INDEX {}", quote_table(&old.schema, &i.name, kind)),
            })
            .collect();
        out.extend(plain);
        let mut alter = |what: String| out.push(format!("ALTER TABLE {table} {what}"));
        for c in &gone.columns {
            if ms && !c.default_name.is_empty() {
                alter(format!("DROP CONSTRAINT {}", name(&c.default_name)));
            }
            alter(format!("DROP COLUMN {}", name(&c.name)));
        }
        let kept = || {
            self.columns
                .iter()
                .filter_map(|c| Some((c, old.column(c.id)?)))
        };
        for (c, was) in kept().filter(|(c, was)| c.name != was.name) {
            out.push(if ms {
                format!(
                    "EXEC sp_rename {}, {}, N'COLUMN'",
                    quote_text(&format!("{table}.{}", name(&was.name)), kind),
                    quote_text(&c.name, kind)
                )
            } else {
                format!(
                    "ALTER TABLE {table} RENAME COLUMN {} TO {}",
                    name(&was.name),
                    name(&c.name)
                )
            });
        }
        let mut alter = |what: String| out.push(format!("ALTER TABLE {table} {what}"));
        for (c, was) in kept().filter(|(c, _)| !c.generated) {
            let n = name(&c.name);
            let retyped = c.full_type() != was.full_type();
            let (must, had) = (self.must(c, kind), old.must(was, kind));
            let redefault = c.default.trim() != was.default.trim();
            if ms {
                let reshaped = retyped || must != had;
                let undo = (redefault || reshaped) && !was.default_name.is_empty();
                if undo {
                    alter(format!("DROP CONSTRAINT {}", name(&was.default_name)));
                }
                if reshaped {
                    let null = if must { "NOT NULL" } else { "NULL" };
                    alter(format!("ALTER COLUMN {n} {} {null}", c.full_type()));
                }
                if (undo || redefault) && !c.default.trim().is_empty() {
                    let called = match was.default_name.as_str() {
                        "" => String::new(),
                        d => format!("CONSTRAINT {} ", name(d)),
                    };
                    alter(format!("ADD {called}DEFAULT {} FOR {n}", c.default.trim()));
                }
                continue;
            }
            // the old default may not fit the new type
            if redefault && c.default.trim().is_empty() || redefault && retyped {
                alter(format!("ALTER COLUMN {n} DROP DEFAULT"));
            }
            if retyped {
                let ty = c.full_type();
                let bare = c.ty.trim();
                alter(format!("ALTER COLUMN {n} TYPE {ty} USING {n}::{bare}"));
            }
            if redefault && !c.default.trim().is_empty() {
                alter(format!("ALTER COLUMN {n} SET DEFAULT {}", c.default.trim()));
            }
            if must != had {
                let what = if must { "SET" } else { "DROP" };
                alter(format!("ALTER COLUMN {n} {what} NOT NULL"));
            }
        }
        for c in &made.columns {
            let column = if ms { "" } else { "COLUMN " };
            alter(format!("ADD {column}{}", self.column_sql(c, kind)));
        }
        if new_key && !self.key.is_empty() {
            alter(format!("ADD {}", self.key_sql(kind)));
        }
        for i in made.indexes.iter().filter(|i| i.constraint) {
            alter(format!("ADD {}", self.unique_sql(i, kind)));
        }
        let indexes = made.indexes.iter().filter(|i| !i.constraint);
        let indexes: Vec<String> = indexes
            .map(|i| self.index_sql(i, &old.name, kind))
            .collect();
        out.extend(indexes);
        for l in &made.links {
            let link = self.link_sql(l, &old.name, Some(old), kind);
            out.push(format!("ALTER TABLE {table} ADD {link}"));
        }
        if self.name != old.name {
            out.push(if ms {
                format!(
                    "EXEC sp_rename {}, {}",
                    quote_text(&table, kind),
                    quote_text(&self.name, kind)
                )
            } else {
                format!("ALTER TABLE {table} RENAME TO {}", name(&self.name))
            });
        }
        out
    }

    /// MySQL cannot undo a statement: as much as possible is in one.
    fn change_mysql(&self, old: &TableDesign) -> Vec<String> {
        let kind = Kind::MySql;
        let table = quote_table(&old.schema, &old.name, kind);
        let name = |n: &str| quote_name(n, kind);
        let (gone, made) = (self.gone(old), self.made(old));
        // first, as an index they need may go too, and a new one may have
        // the same name
        let links: Vec<String> = gone
            .links
            .iter()
            .map(|l| format!("DROP FOREIGN KEY {}", name(&l.name)))
            .collect();
        let mut parts = Vec::new();
        for i in &gone.indexes {
            parts.push(format!("DROP INDEX {}", name(&i.name)));
        }
        let new_key = self.key != old.key;
        if new_key && !old.key.is_empty() {
            parts.push("DROP PRIMARY KEY".into());
        }
        for c in &gone.columns {
            parts.push(format!("DROP COLUMN {}", name(&c.name)));
        }
        for c in &self.columns {
            let Some(was) = old.column(c.id) else {
                parts.push(format!("ADD COLUMN {}", self.column_sql(c, kind)));
                continue;
            };
            let reshaped = c.differs(was) || self.must(c, kind) != old.must(was, kind);
            if reshaped && !c.generated {
                parts.push(format!(
                    "CHANGE COLUMN {} {}",
                    name(&was.name),
                    self.column_sql(c, kind)
                ));
            } else if c.name != was.name {
                parts.push(format!(
                    "RENAME COLUMN {} TO {}",
                    name(&was.name),
                    name(&c.name)
                ));
            }
        }
        if new_key && !self.key.is_empty() {
            parts.push(format!("ADD {}", self.key_sql(kind)));
        }
        for i in &made.indexes {
            parts.push(format!("ADD {}", self.mysql_index(i)));
        }
        for l in &made.links {
            parts.push(format!(
                "ADD {}",
                self.link_sql(l, &old.name, Some(old), kind)
            ));
        }
        if self.name != old.name {
            parts.push(format!(
                "RENAME TO {}",
                quote_table(&self.schema, &self.name, kind)
            ));
        }
        [links, parts]
            .iter()
            .filter(|p| !p.is_empty())
            .map(|p| format!("ALTER TABLE {table}\n    {}", p.join(",\n    ")))
            .collect()
    }

    /// SQLite can add, rename and drop columns; for the rest the table is
    /// made anew, and its rows copied.
    fn change_sqlite(&self, old: &TableDesign) -> std::result::Result<Vec<String>, String> {
        let kind = Kind::Sqlite;
        let table = quote_table(&old.schema, &old.name, kind);
        let name = |n: &str| quote_name(n, kind);
        let (gone, made) = (self.gone(old), self.made(old));
        let reshaped = self
            .columns
            .iter()
            .any(|c| old.column(c.id).is_some_and(|o| c.differs(o)));
        let addable = |c: &&ColumnDesign| {
            let d = c.default_sql(kind);
            let fixed = !d.starts_with('(') && !d.to_ascii_uppercase().starts_with("CURRENT_");
            let null = c.default.trim().is_empty() || d.eq_ignore_ascii_case("null");
            fixed && !(c.not_null && null) && !c.auto
        };
        let anew = reshaped
            || self.key != old.key
            || !gone.links.is_empty()
            || !made.links.is_empty()
            || gone.indexes.iter().any(|i| i.constraint)
            || made.indexes.iter().any(|i| i.constraint)
            || gone.columns.iter().any(|c| old.key.contains(&c.id))
            || !made.columns.iter().all(addable);
        let mut out = Vec::new();
        // the tables that refer to a column follow its new name
        for c in &self.columns {
            if let Some(was) = old.column(c.id).filter(|o| o.name != c.name) {
                out.push(format!(
                    "ALTER TABLE {table} RENAME COLUMN {} TO {}",
                    name(&was.name),
                    name(&c.name)
                ));
            }
        }
        if anew {
            if let Some(why) = &old.rigid {
                return Err(format!(
                    "SQLite would have to make this table anew for this change, and {why} would be lost. Columns can still be added, renamed and removed; for the rest, write the SQL yourself."
                ));
            }
            let renamed = !out.is_empty();
            let fixed = !old.triggers.is_empty() || old.indexes.iter().any(|i| i.locked);
            if renamed && fixed {
                return Err("Rename the columns first, on their own, and then make the other changes: the table has triggers or special indexes that use the names.".into());
            }
            let new = format!("{}_new", old.name);
            let kept: Vec<u32> = self
                .columns
                .iter()
                .filter(|c| old.column(c.id).is_some())
                .map(|c| c.id)
                .collect();
            let target = quote_table(&old.schema, &new, kind);
            let columns = self.quoted(&kept, kind);
            out.push(self.table_sql(&new, &old.name, Some(old), kind));
            // the numbers that were given once are not given again
            let counts = |t: &TableDesign| t.columns.iter().any(|c| c.auto);
            if counts(self) && counts(old) {
                out.push(format!(
                    "INSERT INTO {}.sqlite_sequence (name, seq) SELECT {}, seq FROM {}.sqlite_sequence WHERE name = {}",
                    name(&old.schema),
                    quote_text(&new, kind),
                    name(&old.schema),
                    quote_text(&old.name, kind)
                ));
            }
            if !kept.is_empty() {
                out.push(format!(
                    "INSERT INTO {target} ({columns}) SELECT {columns} FROM {table}"
                ));
            }
            out.push(format!("DROP TABLE {table}"));
            // else views and triggers that name the table are in the way
            out.push("PRAGMA legacy_alter_table = ON".into());
            out.push(format!(
                "ALTER TABLE {target} RENAME TO {}",
                name(&old.name)
            ));
            out.push("PRAGMA legacy_alter_table = OFF".into());
            for i in self.indexes.iter().filter(|i| !i.constraint) {
                out.push(self.index_sql(i, &old.name, kind));
            }
            out.extend(old.triggers.iter().cloned());
        } else {
            let mut first = Vec::new();
            for i in &gone.indexes {
                first.push(format!(
                    "DROP INDEX {}",
                    quote_table(&old.schema, &i.name, kind)
                ));
            }
            out.splice(0..0, first);
            for c in &gone.columns {
                out.push(format!("ALTER TABLE {table} DROP COLUMN {}", name(&c.name)));
            }
            for c in &made.columns {
                out.push(format!(
                    "ALTER TABLE {table} ADD COLUMN {}",
                    self.column_sql(c, kind)
                ));
            }
            for i in &made.indexes {
                out.push(self.index_sql(i, &old.name, kind));
            }
        }
        if self.name != old.name {
            out.push(format!(
                "ALTER TABLE {table} RENAME TO {}",
                name(&self.name)
            ));
        }
        Ok(out)
    }
}

/// What one design has and another does not.
struct Parts<'a> {
    links: Vec<&'a Link>,
    indexes: Vec<&'a IndexDesign>,
    columns: Vec<&'a ColumnDesign>,
}

// ----- reading -----------------------------------------------------------------

/// The queries of a kind of database. Their rows, in the order of the
/// tables' names:
///
/// * columns: table, name, type, not null, place in the key (0: none),
///   default, generated, auto, collation, extra, name of the default, name
///   of the key
/// * indexes: table, name, unique, constraint, column, special, sql
/// * links: table, name, column, schema, table and column it refers to, on
///   update, on delete, special
struct Queries {
    columns: String,
    indexes: String,
    links: String,
}

/// How the tables of a schema are made, or one of them. Views have no
/// design.
pub(crate) fn load(
    db: &mut dyn Backend,
    kind: Kind,
    schema: &str,
    table: Option<&str>,
) -> Result<Vec<TableDesign>> {
    let q = match kind {
        Kind::Sqlite => sqlite(schema, table),
        Kind::Postgres => postgres(schema, table),
        Kind::MySql => mysql(schema, table),
        Kind::MsSql => mssql(schema, table),
    };
    let maria = db.server().starts_with("MariaDB");
    let mut out: Vec<TableDesign> = Vec::new();
    let columns = rows(db, &q.columns)?;
    for r in &columns {
        let r = r.as_slice();
        let name = text(r, 0);
        if out.last().is_none_or(|t| t.name != name) {
            out.push(TableDesign {
                schema: schema.into(),
                name,
                key_name: text(r, 11),
                ..Default::default()
            });
        }
        let t = out.last_mut().expect("pushed");
        let id = t.id();
        t.columns.push(column(id, r, kind, maria));
    }
    // the keys, in their own order
    let mut places: Vec<(String, usize, String)> = Vec::new();
    for r in &columns {
        if let Some(n) = text(r, 4).parse().ok().filter(|n| *n > 0) {
            places.push((text(r, 0), n, text(r, 1)));
        }
    }
    places.sort();
    for (table, _, column) in places {
        if let Some(t) = out.iter_mut().find(|t| t.name == table) {
            if let Some(id) = t.column_named(&column).map(|c| c.id) {
                t.key.push(id);
            }
        }
    }
    let mut last: Option<(String, String)> = None;
    for r in rows(db, &q.indexes)? {
        let Some(t) = out.iter_mut().find(|t| t.name == text(&r, 0)) else {
            continue;
        };
        let key = (text(&r, 0), text(&r, 1));
        if last.as_ref() != Some(&key) {
            let id = t.id();
            t.indexes.push(IndexDesign {
                id,
                name: key.1.clone(),
                unique: yes(&r, 2),
                constraint: yes(&r, 3),
                locked: yes(&r, 5),
                sql: text(&r, 6),
                ..Default::default()
            });
            last = Some(key);
        }
        let column = t.column_named(&text(&r, 4)).map(|c| c.id);
        let i = t.indexes.last_mut().expect("pushed");
        match column {
            Some(c) => i.columns.push(c),
            // an expression
            None => i.locked = true,
        }
    }
    let mut last: Option<(String, String)> = None;
    for r in rows(db, &q.links)? {
        let Some(t) = out.iter_mut().find(|t| t.name == text(&r, 0)) else {
            continue;
        };
        let key = (text(&r, 0), text(&r, 1));
        if last.as_ref() != Some(&key) {
            let id = t.id();
            let (to_schema, to_table) = (text(&r, 3), text(&r, 4));
            let near = to_schema.is_empty() || to_schema == schema;
            let itself = near && to_table == t.name;
            let action = |i| match text(&r, i).replace('_', " ") {
                a if a == "NO ACTION" => String::new(),
                a => a,
            };
            t.links.push(Link {
                id,
                // SQLite has only a number for it
                name: if kind == Kind::Sqlite {
                    String::new()
                } else {
                    key.1.clone()
                },
                to_schema: if near { String::new() } else { to_schema },
                to_table: if itself { String::new() } else { to_table },
                on_update: action(6),
                on_delete: action(7),
                locked: yes(&r, 8),
                ..Default::default()
            });
            last = Some(key);
        }
        let column = t.column_named(&text(&r, 2)).map(|c| c.id);
        let l = t.links.last_mut().expect("pushed");
        l.columns.extend(column);
        // SQLite: without a column it is the primary key
        l.to_columns.extend(r.get(5).cloned().flatten());
    }
    if kind == Kind::Sqlite {
        rest_of_sqlite(db, schema, &mut out)?;
    }
    Ok(out)
}

fn column(id: u32, r: &[Option<String>], kind: Kind, maria: bool) -> ColumnDesign {
    let mut c = ColumnDesign {
        id,
        name: text(r, 1),
        ty: text(r, 2),
        not_null: yes(r, 3),
        default: text(r, 5),
        generated: yes(r, 6),
        auto: yes(r, 7),
        collation: text(r, 8),
        extra: text(r, 9),
        default_name: text(r, 10),
    };
    match kind {
        // a serial column: it has a default that counts
        Kind::Postgres if c.default.starts_with("nextval(") => c.auto = true,
        Kind::MySql => {
            let extra = c.extra.to_ascii_lowercase();
            let had = r.get(5).is_some_and(Option::is_some);
            if maria {
                // as SQL already
                if c.default.eq_ignore_ascii_case("null") {
                    c.default.clear();
                }
            } else if had && !c.generated {
                c.default = if extra.contains("default_generated") {
                    let time = c
                        .default
                        .to_ascii_uppercase()
                        .starts_with("CURRENT_TIMESTAMP");
                    if time {
                        c.default
                    } else {
                        format!("({})", c.default)
                    }
                } else if c.default.starts_with("b'") || c.default.parse::<f64>().is_ok() {
                    c.default
                } else {
                    quote_text(&c.default, kind)
                };
            }
            let mut more = String::new();
            if let Some(i) = extra.find("on update ") {
                let what = c.extra[i + 10..].split(' ').next().unwrap_or_default();
                more.push_str(&format!(" ON UPDATE {what}"));
            }
            if extra.contains("invisible") {
                more.push_str(" INVISIBLE");
            }
            let comment = text(r, 10);
            if !comment.is_empty() {
                more.push_str(&format!(" COMMENT {}", quote_text(&comment, kind)));
            }
            c.extra = more;
            c.default_name.clear();
        }
        _ => {}
    }
    c
}

/// What SQLite only says in the statement that made a table.
fn rest_of_sqlite(db: &mut dyn Backend, schema: &str, out: &mut [TableDesign]) -> Result<()> {
    let kind = Kind::Sqlite;
    let list = rows(
        db,
        &format!(
            "SELECT type, tbl_name, sql FROM {}.sqlite_schema WHERE type IN ('table', 'trigger') AND sql IS NOT NULL ORDER BY rowid",
            quote_name(schema, kind)
        ),
    )?;
    for r in list {
        let (what, sql) = (text(&r, 0), text(&r, 2));
        let Some(t) = out.iter_mut().find(|t| t.name == text(&r, 1)) else {
            continue;
        };
        if what == "trigger" {
            t.triggers.push(sql);
            continue;
        }
        let words: Vec<String> = sql::tokens(&sql, kind)
            .iter()
            .filter(|t| t.what == What::Word)
            .map(|t| sql[t.start..t.end].to_ascii_uppercase())
            .collect();
        let has = |w: &str| words.iter().any(|x| x == w);
        if has("AUTOINCREMENT") {
            if let [only] = t.key[..] {
                if let Some(c) = t.columns.iter_mut().find(|c| c.id == only) {
                    c.auto = true;
                }
            }
        }
        let computed = t.columns.iter().any(|c| c.generated);
        t.rigid = [
            ("VIRTUAL", "what makes it a virtual table"),
            ("CHECK", "its CHECK constraints"),
            ("COLLATE", "its COLLATE rules"),
            ("CONFLICT", "its ON CONFLICT rules"),
            ("DEFERRABLE", "its DEFERRABLE foreign keys"),
            ("WITHOUT", "its WITHOUT ROWID"),
            ("STRICT", "its STRICT types"),
        ]
        .iter()
        .find(|(w, _)| has(w))
        .map(|(_, why)| *why)
        .or(computed.then_some("its generated columns"))
        .map(str::to_string);
    }
    Ok(())
}

/// `AND <name> = 'table'`, or nothing.
fn only(name: &str, table: Option<&str>, kind: Kind) -> String {
    table.map_or(String::new(), |t| {
        format!(" AND {name} = {}", quote_text(t, kind))
    })
}

fn sqlite(schema: &str, table: Option<&str>) -> Queries {
    let kind = Kind::Sqlite;
    let s = quote_text(schema, kind);
    let all = format!("{}.sqlite_schema", quote_name(schema, kind));
    let of = format!(
        "m.type = 'table' AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\'{}",
        only("m.name", table, kind)
    );
    Queries {
        columns: format!(
            "SELECT m.name, c.name, c.type, c.\"notnull\", c.pk, c.dflt_value, c.hidden > 1, 0, '', '', '', '' \
             FROM {all} m, pragma_table_xinfo(m.name, {s}) c WHERE {of} AND c.hidden <> 1 ORDER BY m.name, c.cid"
        ),
        indexes: format!(
            "SELECT m.name, l.name, l.\"unique\", l.origin = 'u', i.name, \
             l.partial OR i.\"desc\" OR upper(i.coll) <> 'BINARY', x.sql \
             FROM {all} m, pragma_index_list(m.name, {s}) l, pragma_index_xinfo(l.name, {s}) i \
             LEFT JOIN {all} x ON x.type = 'index' AND x.name = l.name \
             WHERE {of} AND l.origin <> 'pk' AND i.\"key\" = 1 ORDER BY m.name, l.seq, i.seqno"
        ),
        links: format!(
            "SELECT m.name, f.id, f.\"from\", '', f.\"table\", f.\"to\", f.on_update, f.on_delete, 0 \
             FROM {all} m, pragma_foreign_key_list(m.name, {s}) f WHERE {of} ORDER BY m.name, f.id, f.seq"
        ),
    }
}

fn postgres(schema: &str, table: Option<&str>) -> Queries {
    let kind = Kind::Postgres;
    let of = format!(
        "n.nspname = {} AND c.relkind IN ('r', 'p'){}",
        quote_text(schema, kind),
        only("c.relname", table, kind)
    );
    let from =
        "FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace";
    let action = |c: &str| {
        format!("CASE {c} WHEN 'r' THEN 'RESTRICT' WHEN 'c' THEN 'CASCADE' WHEN 'n' THEN 'SET NULL' WHEN 'd' THEN 'SET DEFAULT' ELSE '' END")
    };
    Queries {
        columns: format!(
            "SELECT c.relname, a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
             COALESCE((SELECT p.n FROM pg_catalog.pg_index i, unnest(i.indkey::int2[]) WITH ORDINALITY AS p(att, n) \
             WHERE i.indrelid = c.oid AND i.indisprimary AND p.att = a.attnum), 0), \
             pg_get_expr(d.adbin, d.adrelid), COALESCE(to_jsonb(a) ->> 'attgenerated', '') <> '', \
             COALESCE(to_jsonb(a) ->> 'attidentity', '') <> '', \
             (SELECT 'COLLATE ' || quote_ident(o.collname) FROM pg_catalog.pg_collation o, pg_catalog.pg_type y \
             WHERE o.oid = a.attcollation AND y.oid = a.atttypid AND a.attcollation <> y.typcollation), '', '', \
             (SELECT k.conname FROM pg_catalog.pg_constraint k WHERE k.conrelid = c.oid AND k.contype = 'p') \
             {from} JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
             LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum \
             WHERE {of} ORDER BY c.relname, a.attnum"
        ),
        indexes: format!(
            "SELECT c.relname, x.relname, i.indisunique, k.oid IS NOT NULL, a.attname, \
             i.indpred IS NOT NULL OR i.indexprs IS NOT NULL OR m.amname <> 'btree' OR COALESCE(k.contype = 'x', false) \
             OR COALESCE((to_jsonb(i) ->> 'indnkeyatts')::int, i.indnatts) <> i.indnatts \
             OR EXISTS (SELECT 1 FROM unnest(i.indoption::int2[]) o WHERE o <> 0) \
             OR EXISTS (SELECT 1 FROM unnest(i.indclass::oid[]) o JOIN pg_catalog.pg_opclass y ON y.oid = o WHERE NOT y.opcdefault), '' \
             {from} JOIN pg_catalog.pg_index i ON i.indrelid = c.oid AND NOT i.indisprimary \
             JOIN pg_catalog.pg_class x ON x.oid = i.indexrelid \
             JOIN pg_catalog.pg_am m ON m.oid = x.relam \
             LEFT JOIN pg_catalog.pg_constraint k ON k.conindid = i.indexrelid AND k.contype IN ('u', 'x') \
             CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS p(att, n) \
             LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum = p.att AND p.att > 0 \
             WHERE {of} ORDER BY c.relname, x.relname, p.n"
        ),
        links: format!(
            "SELECT c.relname, k.conname, a.attname, tn.nspname, tc.relname, ta.attname, {}, {}, \
             k.condeferrable OR k.confmatchtype <> 's' OR NOT k.convalidated \
             {from} JOIN pg_catalog.pg_constraint k ON k.conrelid = c.oid AND k.contype = 'f' \
             JOIN pg_catalog.pg_class tc ON tc.oid = k.confrelid \
             JOIN pg_catalog.pg_namespace tn ON tn.oid = tc.relnamespace \
             CROSS JOIN LATERAL unnest(k.conkey, k.confkey) WITH ORDINALITY AS p(att, toatt, n) \
             JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum = p.att \
             JOIN pg_catalog.pg_attribute ta ON ta.attrelid = tc.oid AND ta.attnum = p.toatt \
             WHERE {of} ORDER BY c.relname, k.conname, p.n",
            action("k.confupdtype"),
            action("k.confdeltype")
        ),
    }
}

fn mysql(schema: &str, table: Option<&str>) -> Queries {
    let kind = Kind::MySql;
    let s = quote_text(schema, kind);
    let of = |a: &str| {
        format!(
            "{a}.table_schema = {s}{}",
            only(&format!("{a}.table_name"), table, kind)
        )
    };
    Queries {
        columns: format!(
            "SELECT c.table_name, c.column_name, c.column_type, c.is_nullable = 'NO', COALESCE(k.seq_in_index, 0), \
             c.column_default, c.extra LIKE '% GENERATED%', c.extra LIKE '%auto_increment%', \
             CASE WHEN c.collation_name IS NULL OR c.collation_name = t.table_collation THEN '' \
             ELSE CONCAT('CHARACTER SET ', c.character_set_name, ' COLLATE ', c.collation_name) END, c.extra, c.column_comment, '' \
             FROM information_schema.columns c \
             JOIN information_schema.tables t ON t.table_schema = c.table_schema AND t.table_name = c.table_name AND t.table_type = 'BASE TABLE' \
             LEFT JOIN information_schema.statistics k ON k.table_schema = c.table_schema AND k.table_name = c.table_name \
             AND k.index_name = 'PRIMARY' AND k.column_name = c.column_name \
             WHERE {} ORDER BY c.table_name, c.ordinal_position",
            of("c")
        ),
        indexes: format!(
            "SELECT i.table_name, i.index_name, i.non_unique = 0, 0, i.column_name, \
             i.sub_part IS NOT NULL OR i.index_type <> 'BTREE' OR COALESCE(i.collation = 'D', 0), '' \
             FROM information_schema.statistics i WHERE {} AND i.index_name <> 'PRIMARY' \
             ORDER BY i.table_name, i.index_name, i.seq_in_index",
            of("i")
        ),
        links: format!(
            "SELECT k.table_name, k.constraint_name, k.column_name, k.referenced_table_schema, k.referenced_table_name, \
             k.referenced_column_name, r.update_rule, r.delete_rule, 0 \
             FROM information_schema.key_column_usage k \
             JOIN information_schema.referential_constraints r ON r.constraint_schema = k.constraint_schema \
             AND r.constraint_name = k.constraint_name AND r.table_name = k.table_name \
             WHERE {} AND k.referenced_table_name IS NOT NULL \
             ORDER BY k.table_name, k.constraint_name, k.ordinal_position",
            of("k")
        ),
    }
}

fn mssql(schema: &str, table: Option<&str>) -> Queries {
    let kind = Kind::MsSql;
    let of = format!(
        "s.name = {} AND o.type = 'U' AND o.is_ms_shipped = 0{}",
        quote_text(schema, kind),
        only("o.name", table, kind)
    );
    let from = "FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id";
    Queries {
        columns: format!(
            "SELECT o.name, c.name, {MSSQL_TYPE}, CASE WHEN c.is_nullable = 0 THEN 1 ELSE 0 END, {MSSQL_KEY}, \
             COALESCE(m.definition, d.definition), c.is_computed, c.is_identity, \
             CASE WHEN c.collation_name <> CONVERT(sysname, DATABASEPROPERTYEX(DB_NAME(), 'Collation')) THEN 'COLLATE ' + c.collation_name END, \
             CASE WHEN c.is_identity = 1 THEN ' IDENTITY(' + CONVERT(varchar(40), y.seed_value) + ',' + CONVERT(varchar(40), y.increment_value) + ')' \
             WHEN m.is_persisted = 1 THEN ' PERSISTED' END, d.name, \
             (SELECT k.name FROM sys.key_constraints k WHERE k.parent_object_id = o.object_id AND k.type = 'PK') \
             {MSSQL_COLUMNS} \
             LEFT JOIN sys.default_constraints d ON d.object_id = c.default_object_id \
             LEFT JOIN sys.computed_columns m ON m.object_id = c.object_id AND m.column_id = c.column_id \
             LEFT JOIN sys.identity_columns y ON y.object_id = c.object_id AND y.column_id = c.column_id \
             WHERE {of} ORDER BY o.name, c.column_id"
        ),
        // (a clustered index, and one with more columns than its key, would
        // not come back the same)
        indexes: format!(
            "SELECT o.name, i.name, i.is_unique, i.is_unique_constraint, c.name, \
             CASE WHEN i.type <> 2 OR i.has_filter = 1 OR i.is_disabled = 1 OR EXISTS (SELECT 1 FROM sys.index_columns x \
             WHERE x.object_id = i.object_id AND x.index_id = i.index_id AND (x.is_included_column = 1 OR x.is_descending_key = 1)) \
             THEN 1 ELSE 0 END, '' \
             {from} JOIN sys.indexes i ON i.object_id = o.object_id AND i.type > 0 AND i.is_primary_key = 0 AND i.is_hypothetical = 0 \
             LEFT JOIN sys.index_columns k ON k.object_id = i.object_id AND k.index_id = i.index_id AND k.is_included_column = 0 \
             LEFT JOIN sys.columns c ON c.object_id = k.object_id AND c.column_id = k.column_id \
             WHERE {of} ORDER BY o.name, i.name, k.key_ordinal"
        ),
        links: format!(
            "SELECT o.name, f.name, c.name, SCHEMA_NAME(r.schema_id), r.name, rc.name, \
             f.update_referential_action_desc, f.delete_referential_action_desc, \
             CASE WHEN f.is_disabled = 1 OR f.is_not_for_replication = 1 THEN 1 ELSE 0 END \
             {from} JOIN sys.foreign_keys f ON f.parent_object_id = o.object_id \
             JOIN sys.foreign_key_columns k ON k.constraint_object_id = f.object_id \
             JOIN sys.columns c ON c.object_id = k.parent_object_id AND c.column_id = k.parent_column_id \
             JOIN sys.objects r ON r.object_id = f.referenced_object_id \
             JOIN sys.columns rc ON rc.object_id = k.referenced_object_id AND rc.column_id = k.referenced_column_id \
             WHERE {of} ORDER BY o.name, f.name, k.constraint_column_id"
        ),
    }
}

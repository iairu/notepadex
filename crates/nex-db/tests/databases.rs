//! Real databases. SQLite always; PostgreSQL, MySQL and SQL Server when
//! `NEX_DB_POSTGRES`, `NEX_DB_MYSQL` and `NEX_DB_MSSQL` name a server to test on, as
//! `user:password@host:port/database` (an empty database: the test makes
//! and drops tables in it).

use nex_db::*;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

struct Db {
    conn: Connection,
    wake: Receiver<()>,
}

/// Not a test: this program as the process that reads SQLite files.
#[test]
#[ignore = "the process that the others start"]
fn process() {
    std::process::exit(serve());
}

impl Db {
    fn open(config: Config, password: &str) -> Result<Db, String> {
        start_with(&["process", "--exact", "--ignored", "--nocapture"]);
        let (tx, wake) = channel();
        let password = password.to_string();
        let conn = Connection::open(
            config,
            move || Ok(password),
            move || {
                let _ = tx.send(());
            },
        );
        let mut db = Db { conn, wake };
        match db.next() {
            Event::Connected(s) => {
                assert!(s.contains(|c: char| c.is_ascii_digit()), "{s}");
                Ok(db)
            }
            Event::Failed(e) => Err(e.message),
            e => panic!("{e:?}"),
        }
    }

    fn next(&mut self) -> Event {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(e) = self.conn.poll() {
                return e;
            }
            assert!(Instant::now() < until, "no answer");
            let _ = self.wake.recv_timeout(Duration::from_secs(1));
        }
    }

    /// The results of each statement, and whether a transaction is open.
    fn finish(&mut self) -> (Vec<Result<Vec<ResultSet>, Error>>, bool) {
        let mut out = Vec::new();
        loop {
            match self.next() {
                Event::Statement { index, result, .. } => {
                    assert_eq!(index, out.len());
                    out.push(result);
                }
                Event::Done { in_transaction, .. } => return (out, in_transaction),
                e => panic!("{e:?}"),
            }
        }
    }

    fn run(&mut self, statements: &[&str], limit: usize) -> Vec<Result<Vec<ResultSet>, Error>> {
        let list = statements.iter().map(|s| s.to_string()).collect();
        self.conn.run(list, Limit::rows(limit));
        self.finish().0
    }

    fn one(&mut self, sql: &str) -> ResultSet {
        self.run(&[sql], 1000).remove(0).unwrap().remove(0)
    }

    fn details(&mut self, schema: &str, table: &str) -> Details {
        self.conn.load_details(schema, table);
        match self.next() {
            Event::Details { result, .. } => result.unwrap(),
            e => panic!("{e:?}"),
        }
    }
}

fn server(var: &str, kind: Kind) -> Option<(Config, String)> {
    let spec = std::env::var(var).ok()?;
    let (login, at) = spec.rsplit_once('@').expect("user:password@host");
    let (user, password) = login.split_once(':').expect("user:password");
    let (host, database) = at.split_once('/').expect("host/database");
    let (host, port) = host.split_once(':').expect("host:port");
    Some((
        Config {
            kind,
            host: host.into(),
            port: port.parse().unwrap(),
            user: user.into(),
            database: database.into(),
            ..Default::default()
        },
        password.into(),
    ))
}

fn temp(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("nex-db-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db").display().to_string()
}

/// What every database does alike; `schema` is where its tables are.
fn common(config: &Config, password: &str, schema: &str) {
    let kind = config.kind;
    let mut db = Db::open(config.clone(), password).unwrap();
    let key = if kind == Kind::Postgres {
        "serial primary key"
    } else if kind == Kind::MySql {
        "int auto_increment primary key"
    } else {
        "integer primary key"
    };
    let script = format!(
        "drop view if exists nex_v; drop table if exists nex_b; drop table if exists nex_a;
         create table nex_a (id {key}, name varchar(40) not null default 'x;y', n decimal(20,4));
         create table nex_b (a_id int, k int, foreign key (a_id) references nex_a (id));
         create unique index nex_i on nex_b (k, a_id);
         create view nex_v as select name from nex_a;
         insert into nex_a (name, n) values ('é ''q''', 1.5), ('b', null), ('', -2);
         select id, name, n from nex_a order by id"
    );
    let statements: Vec<&str> = sql::split(&script, kind)
        .into_iter()
        .map(|r| &script[r])
        .collect();
    assert_eq!(statements.len(), 9);
    let out = db.run(&statements, 2);
    let sets = out.last().unwrap().as_ref().unwrap();
    let s = &sets[0];
    let names: Vec<&str> = s.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "name", "n"]);
    assert_eq!((s.rows.len(), s.truncated), (2, true));
    assert_eq!(s.rows[0][0], Value::Int(1));
    assert_eq!(s.rows[0][1], Value::Text("é 'q'".into()));
    assert!(
        s.rows[0][2].to_string().starts_with("1.5"),
        "{:?}",
        s.rows[0]
    );
    assert_eq!(s.rows[1][2], Value::Null);
    assert!(s.columns[0].numeric && s.columns[2].numeric && !s.columns[1].numeric);
    assert_eq!(out[7].as_ref().unwrap()[0].affected, Some(3));

    // the tables, and one of them
    db.conn.load_schema();
    let all = match db.next() {
        Event::Schema(r) => r.unwrap(),
        e => panic!("{e:?}"),
    };
    assert_eq!(all[0].name, schema);
    let has = |n: &str, k| all[0].tables.iter().any(|t| t.name == n && t.kind == k);
    assert!(has("nex_a", TableKind::Table) && has("nex_v", TableKind::View));
    let d = db.details(schema, "nex_a");
    assert_eq!(d.columns.len(), 3);
    assert!(d.columns[0].primary && !d.columns[1].primary);
    assert!(d.columns[1].not_null && !d.columns[2].not_null);
    assert!(d.columns[1].ty.contains("40"), "{d:?}");
    assert!(d.columns[1].default.as_deref().unwrap().contains("x;y"));
    assert!(
        d.definition.to_uppercase().contains("CREATE TABLE"),
        "{d:?}"
    );
    let d = db.details(schema, "nex_b");
    assert!(
        d.indexes.contains(&"nex_i (k, a_id) unique".into()),
        "{d:?}"
    );
    assert_eq!(d.foreign_keys.len(), 1);
    assert!(d.foreign_keys[0].contains("nex_a"), "{d:?}");
    let d = db.details(schema, "nex_v");
    assert_eq!(d.columns.len(), 1);
    assert!(d.definition.to_uppercase().contains("VIEW"), "{d:?}");

    // the definition makes the table again
    let a = db.details(schema, "nex_a").definition;
    let make: Vec<&str> = sql::split(&a, kind).into_iter().map(|r| &a[r]).collect();
    let mut again = vec!["drop view nex_v", "drop table nex_b", "drop table nex_a"];
    // PostgreSQL's serial owns its sequence, which went with the table
    let sequence = "create sequence nex_a_id_seq";
    if kind == Kind::Postgres {
        again.push(sequence);
    }
    again.extend(make);
    for r in db.run(&again, 10) {
        r.unwrap();
    }

    // exported and read in again, value for value
    db.run(
        &["insert into nex_a (id, name, n) values (7, 'a\\b''c\nd', 0.25), (8, 'z', null)"],
        10,
    )
    .remove(0)
    .unwrap();
    let query = "select id, name, n from nex_a order by id";
    let before = db.one(query);
    let table = sql::quote_table("", "nex_a", kind);
    let text = export(&before, &[0, 1], Format::Insert, kind, Some(&table));
    let mut list = vec!["delete from nex_a"];
    list.extend(sql::split(&text, kind).into_iter().map(|r| &text[r]));
    assert_eq!(list.len(), 3);
    for r in db.run(&list, 10) {
        r.unwrap();
    }
    assert_eq!(db.one(query).rows, before.rows);

    // an error stops the script
    let out = db.run(&["select 1", "select nope from nex_a", "select 2"], 10);
    assert_eq!(out.len(), 2);
    let e = out[1].as_ref().unwrap_err();
    assert!(e.message.contains("nope"), "{e:?}");
    if kind != Kind::MySql {
        assert_eq!(e.offset, Some(7));
    }

    // transactions
    db.conn.run(
        vec!["begin".into(), "delete from nex_a".into()],
        Limit::rows(1),
    );
    assert!(db.finish().1);
    db.conn.run(vec!["rollback".into()], Limit::rows(1));
    assert!(!db.finish().1);
    assert_eq!(
        db.one("select count(*) from nex_a").rows[0][0],
        Value::Int(2)
    );

    edits(config, password, schema);

    // Stop
    let slow = match kind {
        Kind::Sqlite => {
            "with recursive c(x) as (select 1 union all select x+1 from c) select count(*) from c"
        }
        Kind::Postgres => "select pg_sleep(25)",
        Kind::MySql => "select sleep(25), count(*) from nex_a",
        Kind::MsSql => "waitfor delay '00:00:25'",
    };
    let started = Instant::now();
    db.conn
        .run(vec![slow.into(), "select 1".into()], Limit::rows(1));
    std::thread::sleep(Duration::from_millis(300));
    db.conn.cancel();
    let (out, _) = db.finish();
    assert!(started.elapsed() < Duration::from_secs(10));
    // MySQL's sleep() may return rather than fail; the script stops all the same
    assert!(out.last().unwrap().is_err(), "{out:?}");
    // and the connection goes on
    assert_eq!(db.one("select 5").rows[0][0].to_string(), "5");

    // read-only
    let mut ro = Db::open(
        Config {
            read_only: true,
            ..config.clone()
        },
        password,
    )
    .unwrap();
    assert!(ro.run(&["delete from nex_a"], 1)[0].is_err());
    assert_eq!(
        ro.one("select count(*) from nex_a").rows[0][0],
        Value::Int(2)
    );
    drop(ro);
    db.run(&["drop table nex_a"], 1).remove(0).unwrap();
    if kind == Kind::Postgres {
        db.run(&["drop sequence nex_a_id_seq"], 1)
            .remove(0)
            .unwrap();
    }
}

/// Rows changed as the grid does it.
fn edits(config: &Config, password: &str, schema: &str) {
    let kind = config.kind;
    let mut db = Db::open(config.clone(), password).unwrap();
    let (generated, text, begin) = match kind {
        Kind::MsSql => ("as (a + 1) persisted", "nvarchar(max)", "begin transaction"),
        _ => ("int generated always as (a + 1) stored", "text", "begin"),
    };
    let bytes = match kind {
        Kind::Postgres => "bytea",
        Kind::MsSql => "varbinary(max)",
        _ => "blob",
    };
    // "b" and "a": the key is not in the order of the columns
    for s in [
        "drop table if exists nex_e".to_string(),
        format!("create table nex_e (a int not null, b varchar(20) not null, t {text}, f float, y {bytes}, g {generated}, n int default 7, primary key (b, a))"),
        "insert into nex_e (a, b, t, f) values (1, 'it''s \\x', 'one', 1.5), (2, 'b', 'two', null), (3, 'c', null, 0)".into(),
    ] {
        let s = if kind == Kind::MySql { s.replace('\\', "\\\\") } else { s };
        db.run(&[&s], 1).remove(0).unwrap();
    }
    let d = db.details(schema, "nex_e");
    let made: Vec<&str> = d
        .columns
        .iter()
        .filter(|c| c.generated)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(made, ["g"]);
    let key: Vec<String> = d
        .columns
        .iter()
        .filter(|c| c.primary)
        .map(|c| c.name.clone())
        .collect();
    let table = sql::quote_table(schema, "nex_e", kind);
    let query = "select * from nex_e order by a";
    let read = db.one(query);
    let new = |text: &str, r: usize, c: usize| {
        typed(text, &read.rows[r][c], &d.columns[c], kind).unwrap()
    };
    let mut c = Changes::default();
    c.set(&read, 0, 2, new("a 'b' \\ \n; -- c", 0, 2));
    c.set(&read, 0, 3, new("2.25", 0, 3));
    let hex = if kind == Kind::Postgres {
        "\\x00ff"
    } else {
        "0x00ff"
    };
    c.set(&read, 0, 4, new(hex, 0, 4));
    c.set(&read, 2, 0, new("30", 2, 0));
    c.set(&read, 2, 3, Value::Null);
    c.delete(1, true);
    let mut row = vec![None; read.columns.len()];
    row[0] = Some(Value::Int(40));
    row[1] = Some(Value::Text("b".into()));
    c.added.push(row);
    let list = c.statements(&read, &table, &key, kind).unwrap();
    assert_eq!(list.len(), 4);
    let apply = |db: &mut Db, list: Vec<String>| {
        db.conn.apply(list);
        let r = match db.next() {
            Event::Applied { result, .. } => result,
            e => panic!("{e:?}"),
        };
        match db.next() {
            Event::Done { in_transaction, .. } => (r, in_transaction),
            e => panic!("{e:?}"),
        }
    };
    let (r, open) = apply(&mut db, list.clone());
    assert_eq!((r, open), (Ok(vec![]), false));
    let after = db.one(query);
    let cell = |r: usize, c: usize| after.rows[r][c].to_string();
    assert_eq!(after.rows.len(), 3);
    assert_eq!(after.rows[0][2], Value::Text("a 'b' \\ \n; -- c".into()));
    assert_eq!((cell(0, 3).as_str(), cell(0, 4).as_str()), ("2.25", hex));
    assert_eq!((cell(1, 0).as_str(), cell(1, 5).as_str()), ("30", "31"));
    assert_eq!(after.rows[1][3], Value::Null);
    assert_eq!((cell(2, 0).as_str(), cell(2, 6).as_str()), ("40", "7"));

    // the rows are not there any more: nothing is changed, the first
    // statement neither
    let first = format!("UPDATE {table} SET t = 'no' WHERE a = 40");
    let (r, open) = apply(&mut db, vec![first.clone(), list[0].clone()]);
    let e = r.unwrap_err();
    assert_eq!((e.index, open), (Some(1), false));
    assert!(e.message.contains("not found"), "{e:?}");
    // more than one row, and an error
    let (r, _) = apply(
        &mut db,
        vec![first.clone(), format!("UPDATE {table} SET t = 'no'")],
    );
    assert!(r.unwrap_err().message.contains("3 rows"));
    let (r, _) = apply(
        &mut db,
        vec![first.clone(), format!("DELETE FROM {table} WHERE nope = 1")],
    );
    assert!(r.unwrap_err().message.contains("nope"));
    assert_eq!(db.one(query).rows, after.rows);
    // the values it has already: still the one row
    let same = format!("UPDATE {table} SET n = 7 WHERE a = 40");
    assert_eq!(apply(&mut db, vec![same]).0, Ok(vec![]));

    // in an open transaction: a part of it, also after an error
    db.run(&[begin, "update nex_e set n = 8 where a = 1"], 1);
    let bad = format!("DELETE FROM {table} WHERE a = 99");
    let (r, open) = apply(&mut db, vec![first.clone(), bad]);
    assert!(r.is_err() && open);
    let (r, open) = apply(&mut db, vec![first]);
    assert!(r.is_ok() && open);
    let now = db.one(query);
    assert_eq!(
        (now.rows[0][6].clone(), now.rows[2][2].to_string()),
        (Value::Int(8), "no".into())
    );
    db.run(&["rollback"], 1).remove(0).unwrap();
    assert_eq!(db.one(query).rows, after.rows);
    if kind == Kind::MySql {
        // autocommit off: what is open is not committed
        let off = ["set autocommit = 0", "update nex_e set n = 9 where a = 1"];
        db.run(&off, 1);
        let ok = format!("UPDATE {table} SET n = 9 WHERE a = 40");
        let (r, open) = apply(&mut db, vec![ok]);
        assert!(r.is_ok() && open);
        db.run(&["rollback", "set autocommit = 1"], 1);
        assert_eq!(db.one(query).rows, after.rows);
    }
    db.run(&["drop table nex_e"], 1).remove(0).unwrap();
}

/// The columns the SQL editor suggests, and the plan of a query.
fn columns_and_plans(config: &Config, password: &str, schema: &str) {
    let kind = config.kind;
    let mut db = Db::open(config.clone(), password).unwrap();
    let script = [
        "drop table if exists nex_p2",
        "drop table if exists nex_p1",
        "create table nex_p1 (id int primary key, city varchar(20) not null)",
        "create table nex_p2 (id int primary key, p1_id int, total int)",
        "insert into nex_p1 values (1, 'x'), (2, 'y')",
        "insert into nex_p2 values (1, 1, 5), (2, 2, 6), (3, 1, 7)",
    ];
    for r in db.run(&script, 1) {
        r.unwrap();
    }
    db.conn.load_schema();
    let Event::Schema(Ok(schemas)) = db.next() else {
        panic!("no schema")
    };
    assert!(schemas.iter().any(|n| n.name == schema && n.default));
    db.conn.load_columns();
    let Event::Columns(Ok(columns)) = db.next() else {
        panic!("no columns")
    };
    let of = &columns[&(schema.to_string(), "nex_p1".to_string())];
    let seen: Vec<_> = of.iter().map(|c| (c.name.as_str(), c.primary)).collect();
    assert_eq!(seen, [("id", true), ("city", false)]);
    assert!(of[1].not_null && of[1].ty.contains("20"));
    let get = |s: &str, t: &str| {
        let key = (s.to_string(), t.to_string());
        columns.get(&key).map(Vec::as_slice)
    };
    let text = "select b. from nex_p1 a join nex_p2 b on a.id = b.p1_id";
    let found = complete(text, 9, &schemas, &get, kind).unwrap();
    let names: Vec<&str> = found.list.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(names, ["id", "p1_id", "total"]);

    let mut plan = |sql: &str, measure| {
        db.conn.explain(sql.into(), measure);
        let Event::Plan { result, .. } = db.next() else {
            panic!("no plan")
        };
        assert!(matches!(db.next(), Event::Done { .. }));
        result
    };
    let query = "select a.city, sum(b.total) from nex_p1 a join nex_p2 b on a.id = b.p1_id where b.total > 5 group by a.city order by 2";
    let p = plan(query, false).unwrap();
    assert!(p.steps.len() > 2 && !p.measured, "{p:#?}");
    assert!(p.steps.iter().any(|s| s.full_scan), "{p:#?}");
    assert!(p.steps.iter().all(|s| s.actual_rows.is_none()));
    // nothing runs for it
    assert!(plan("delete from nex_p2 where id = 1", false).is_ok());
    let e = plan("select nope from nex_p1", false).unwrap_err();
    assert!(e.message.contains("nope"), "{e}");
    if !matches!(kind, Kind::MySql | Kind::MsSql) {
        assert_eq!(e.offset, Some(7));
    }
    assert!(plan("explain select 1", false).is_err());
    assert!(plan("drop table nex_p1", false).is_err());
    assert!(plan("delete from nex_p2 where id = 1", true).is_err());
    match plan(query, true) {
        Ok(p) => {
            assert!(p.measured, "{p:#?}");
            assert!(
                p.steps
                    .iter()
                    .any(|s| s.ms.is_some_and(|m| m > 0.0 || kind == Kind::MsSql)),
                "{p:#?}"
            );
            assert!(
                p.steps
                    .iter()
                    .any(|s| s.actual_rows == Some(3.0) || s.actual_rows == Some(2.0)),
                "{p:#?}"
            );
            let shares: f32 = p.steps.iter().filter_map(|s| s.share).sum();
            assert!((shares - 1.0).abs() < 0.01);
        }
        Err(e) => assert!(!can_measure(kind), "{e}"),
    }
    assert_eq!(
        db.one("select count(*) from nex_p2").rows[0][0],
        Value::Int(3)
    );
    db.run(&["drop table nex_p2", "drop table nex_p1"], 1);
}

/// Tables made and changed by their designs: read again, each is what was
/// wanted.
fn designs(config: &Config, password: &str, schema: &str) {
    use nex_db::design::{Link, TableDesign};
    let kind = config.kind;
    let mut db = Db::open(config.clone(), password).unwrap();
    for t in ["nex_d2", "nex_d3", "nex_d1"] {
        let drop = format!("drop table if exists {t}");
        db.run(&[&drop], 1).remove(0).unwrap();
    }
    let alter = |db: &mut Db, sql: Vec<String>| {
        db.conn.alter(sql.clone());
        let Event::Applied { result, .. } = db.next() else {
            panic!("not applied")
        };
        let Event::Done { in_transaction, .. } = db.next() else {
            panic!("not done")
        };
        assert!(!in_transaction);
        result.map_err(|e| format!("{e:?}\n{sql:#?}"))
    };
    let load = |db: &mut Db, table: Option<&str>| {
        db.conn.load_designs(schema, table);
        match db.next() {
            Event::Designs { result, .. } => result.unwrap(),
            e => panic!("{e:?}"),
        }
    };
    let (text, int) = match kind {
        Kind::Sqlite => ("TEXT", "INTEGER"),
        Kind::Postgres => ("text", "integer"),
        Kind::MySql => ("varchar(40)", "int"),
        Kind::MsSql => ("nvarchar(40)", "int"),
    };
    let add = |t: &mut TableDesign, name: &str, ty: &str| {
        let id = t.add_column(kind);
        let c = t.columns.last_mut().unwrap();
        (c.name, c.ty) = (name.into(), ty.into());
        id
    };
    let mut a = TableDesign::new(schema, kind);
    a.name = "nex_d1".into();
    let name = add(&mut a, "full ]name", text);
    a.columns[1].not_null = true;
    a.add_index(vec![name]);
    assert_eq!(a.problem(kind), None);
    alter(&mut db, a.create(kind)).unwrap();
    let mut b = TableDesign::new(schema, kind);
    b.name = "nex_d2".into();
    let to = add(&mut b, "a", &a.columns[0].ty);
    add(&mut b, "n", int);
    b.columns[2].default = "1".into();
    b.add_link(Link {
        columns: vec![to],
        to_table: "nex_d1".into(),
        to_columns: vec!["id".into()],
        on_delete: "CASCADE".into(),
        ..Default::default()
    });
    alter(&mut db, b.create(kind)).unwrap();
    let column = sql::quote_name("full ]name", kind);
    let insert = format!("insert into nex_d1 ({column}) values ('x'), ('y')");
    for s in [&insert, "insert into nex_d2 (a) values (1), (2)"] {
        db.run(&[s], 1).remove(0).unwrap();
    }
    // without what the database adds: ((1)), 'x'::text
    let shape = |t: &TableDesign| {
        let default = |d: &str| {
            let d = d.split("::").next().unwrap_or_default();
            d.trim_matches(['(', ')']).to_string()
        };
        let mut out = vec![t.name.clone(), format!("key {:?}", t.names(&t.key))];
        for c in &t.columns {
            let needed = c.not_null || t.key.contains(&c.id);
            let ty = c.ty.to_lowercase();
            let d = default(&c.default);
            out.push(format!("{} {ty} {needed} {} {d}", c.name, c.auto));
        }
        for l in &t.links {
            let columns = t.names(&l.columns);
            let (table, to, on) = (&l.to_table, &l.to_columns, &l.on_delete);
            out.push(format!("{columns:?} {table} {to:?} {on}"));
        }
        let indexes = t.indexes.iter();
        let mut indexes: Vec<_> = indexes
            .map(|i| format!("{:?} {}", t.names(&i.columns), i.unique))
            .collect();
        indexes.sort();
        out.extend(indexes);
        out
    };
    let mut change = |table: &str, change: &dyn Fn(&mut TableDesign)| {
        let old = load(&mut db, Some(table)).remove(0);
        let mut new = old.clone();
        change(&mut new);
        assert_eq!(new.problem(kind), None);
        let sql = new.change(&old, kind).unwrap();
        assert!(!sql.is_empty());
        alter(&mut db, sql.clone()).unwrap();
        let now = load(&mut db, Some(&new.name)).remove(0);
        assert_eq!(shape(&now), shape(&new), "{sql:#?}");
    };
    change("nex_d1", &|t| {
        add(t, "city", text);
        let c = t.columns.last_mut().unwrap();
        c.default = "'x y'".into();
        c.not_null = true;
    });
    change("nex_d1", &|t| t.columns[1].name = "it's".into());
    change("nex_d1", &|t| t.columns[2].default.clear());
    change("nex_d2", &|t| {
        let c = &mut t.columns[2];
        c.ty = if kind == Kind::Sqlite {
            "REAL"
        } else {
            "bigint"
        }
        .into();
        c.default = "2".into();
        c.not_null = true;
    });
    change("nex_d1", &|t| {
        let columns = vec![t.columns[1].id, t.columns[2].id];
        t.add_index(columns);
        t.indexes.last_mut().unwrap().unique = true;
    });
    // a column in an index changes its type
    if matches!(kind, Kind::MySql | Kind::MsSql) {
        change("nex_d1", &|t| t.columns[2].ty = text.replace("40", "60"));
        change("nex_d1", &|t| t.columns[2].ty = text.replace("40", "50"));
    }
    // one that a link uses
    if kind == Kind::MsSql {
        change("nex_d2", &|t| t.columns[1].not_null = true);
        change("nex_d2", &|t| t.columns[1].not_null = false);
        change("nex_d2", &|t| {
            let columns = vec![t.columns[0].id, t.columns[2].id];
            t.key = columns;
        });
        change("nex_d2", &|t| t.columns[2].ty = "int".into());
    }
    change("nex_d2", &|t| t.links[0].on_delete = "SET NULL".into());
    change("nex_d1", &|t| {
        let c = t.columns[2].id;
        t.remove_column(c);
    });
    change("nex_d1", &|t| t.name = "nex_d3".into());
    // all of them, as the diagram asks
    let all = load(&mut db, None);
    let of = |n: &str| all.iter().find(|t| t.name == n).unwrap();
    assert_eq!(of("nex_d2").links[0].to_table, "nex_d3");
    assert_eq!(of("nex_d3").names(&of("nex_d3").key), ["id"]);
    // all the statements or none, but in MySQL
    let twice = "alter table nex_d2 add zz int".to_string();
    assert!(alter(&mut db, vec![twice.clone(), twice]).is_err());
    let left = load(&mut db, Some("nex_d2")).remove(0);
    assert_eq!(left.column_named("zz").is_some(), kind == Kind::MySql);
    let kept = db.one("select n from nex_d2 order by id");
    assert_eq!(kept.rows.len(), 2);
    assert!(kept.rows[0][0].to_string().starts_with('1'));
    let drops = ["nex_d2", "nex_d3"].map(|t| of(t).drop_sql(kind));
    alter(&mut db, drops.to_vec()).unwrap();
}

/// Through SSH, when `NEX_DB_SSH` names a server that lets this user in
/// (`user@host:port`) and from which the database is at the same address.
/// `NEX_DB_SSH_REFUSED`: one that does not.
fn through_ssh(config: &Config, password: &str) {
    if let Ok(ssh) = std::env::var("NEX_DB_SSH") {
        let through = Config {
            ssh,
            ..config.clone()
        };
        let mut db = Db::open(through.clone(), password).unwrap();
        // more than a buffer of it
        let long = db.one("select repeat('x', 3000000)");
        assert_eq!(long.rows[0][0].to_string().len(), 3_000_000);
        // Stop has a connection of its own
        let sleep = match config.kind {
            Kind::Postgres => "select pg_sleep(20)",
            _ => "select sleep(20) from (select 1 union select 2) x",
        };
        let started = Instant::now();
        db.conn.run(vec![sleep.into()], Limit::rows(1));
        std::thread::sleep(Duration::from_millis(500));
        db.conn.cancel();
        db.finish();
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(db.one("select 1").rows.len(), 1);
        // the database's own answer comes through, and at once
        let started = Instant::now();
        let e = Db::open(through.clone(), "wrong").err().unwrap();
        assert!(e.contains("password") || e.contains("denied"), "{e}");
        assert!(started.elapsed() < Duration::from_secs(5));
        // nothing listens there
        let nobody = Config { port: 1, ..through };
        let e = Db::open(nobody, password).err().unwrap();
        assert!(e.starts_with("SSH: "), "{e}");
    }
    if let Ok(ssh) = std::env::var("NEX_DB_SSH_REFUSED") {
        let config = Config {
            ssh,
            ..config.clone()
        };
        let mut conn = Connection::open(config, || Ok(String::new()), || {});
        let until = Instant::now() + Duration::from_secs(20);
        let e = loop {
            if let Some(e) = conn.poll() {
                break e;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            matches!(&e, Event::SshRefused(m) if m.contains("Permission denied")),
            "{e:?}"
        );
    }
}

#[test]
fn sqlite_itself() {
    let path = temp("common");
    create_sqlite(path.as_ref()).unwrap();
    assert!(is_sqlite(path.as_ref()));
    assert!(create_sqlite(path.as_ref()).is_err());
    let config = Config {
        path,
        ..Default::default()
    };
    common(&config, "", "main");
    columns_and_plans(&config, "", "main");
    designs(&config, "", "main");
}

#[test]
fn sqlite_files_and_values() {
    let path = temp("values");
    let config = Config {
        path: path.clone(),
        ..Default::default()
    };
    // a file that is not there is not made
    assert!(Db::open(config.clone(), "").is_err());
    assert!(!std::path::Path::new(&path).exists());
    std::fs::write(&path, "not a database, but long enough to look at").unwrap();
    let e = Db::open(config.clone(), "").err().unwrap();
    assert!(e.contains("not a database"), "{e}");
    std::fs::remove_file(&path).unwrap();
    create_sqlite(path.as_ref()).unwrap();
    let mut db = Db::open(config, "").unwrap();
    let s = db.one("select x'00ff', 1.0, 9e999, null, 'a' as \"a b\", 9223372036854775807");
    let shown: Vec<String> = s.rows[0].iter().map(Value::to_string).collect();
    assert_eq!(
        shown,
        ["0x00ff", "1.0", "inf", "NULL", "a", "9223372036854775807"]
    );
    let t = "create table t(a); create trigger g after insert on t begin update t set a = 1; delete from t where a = 2; end; insert into t values (5) returning a";
    let list: Vec<&str> = sql::split(t, Kind::Sqlite)
        .into_iter()
        .map(|r| &t[r])
        .collect();
    assert_eq!(list.len(), 3);
    for r in db.run(&list, 10) {
        r.unwrap();
    }
    let e = db.run(&["select :id"], 1).remove(0);
    assert!(e.is_ok() || e.unwrap_err().message.contains("parameters"));
}

#[test]
fn postgres() {
    let Some((config, password)) = server("NEX_DB_POSTGRES", Kind::Postgres) else {
        return;
    };
    common(&config, &password, "public");
    columns_and_plans(&config, &password, "public");
    designs(&config, &password, "public");
    through_ssh(&config, &password);
    let mut db = Db::open(config.clone(), &password).unwrap();
    let s = db.one("select true, 1.10::numeric, now()::date, '{\"a\":1}'::jsonb, array[1,2], '\\x01'::bytea, 1.5::float8");
    assert_eq!(s.rows[0][0], Value::Bool(true));
    assert_eq!(s.rows[0][1], Value::Number("1.10".into()));
    assert_eq!(s.rows[0][3], Value::Text("{\"a\": 1}".into()));
    assert_eq!(s.rows[0][4], Value::Text("{1,2}".into()));
    assert_eq!(s.columns[3].ty, "jsonb");
    // every row counted, few kept
    let s = db.run(&["select generate_series(1, 5000)"], 10).remove(0);
    let s = &s.unwrap()[0];
    assert_eq!((s.rows.len(), s.total), (10, Some(5000)));
    let s = db.one("do $$ begin raise notice 'hello; you'; end $$");
    assert_eq!(s.messages, ["NOTICE: hello; you"]);
    assert!(db.run(&["copy (select 1) to stdout"], 1)[0].is_err());
    assert_eq!(db.one("select 1").rows.len(), 1);
    let e = Db::open(config.clone(), "wrong").err().unwrap();
    assert!(e.contains("password") && !e.contains("wrong"), "{e}");
    encrypted(
        config,
        &password,
        "select ssl::text from pg_stat_ssl where pid = pg_backend_pid()",
        "true",
    );
}

#[test]
fn mysql() {
    let Some((config, password)) = server("NEX_DB_MYSQL", Kind::MySql) else {
        return;
    };
    common(&config, &password, &config.database);
    columns_and_plans(&config, &password, &config.database);
    designs(&config, &password, &config.database);
    through_ssh(&config, &password);
    let mut db = Db::open(config.clone(), &password).unwrap();
    let s =
        db.one("select 1.10, date('2024-02-03'), x'01ff', 18446744073709551615, b'101', 1e3, 'é'");
    let shown: Vec<String> = s.rows[0].iter().map(Value::to_string).collect();
    assert_eq!(shown[1], "2024-02-03");
    assert_eq!(s.rows[0][2], Value::Blob(vec![1, 0xFF]));
    assert_eq!(
        (shown[0].as_str(), shown[3].as_str()),
        ("1.10", "18446744073709551615")
    );
    assert_eq!(shown[6], "é");
    let script = "drop procedure if exists nex_p;\nDELIMITER //\ncreate procedure nex_p() begin select 1; select 2, 3; end//\nDELIMITER ;\ncall nex_p(); drop procedure nex_p;";
    let list: Vec<&str> = sql::split(script, Kind::MySql)
        .into_iter()
        .map(|r| &script[r])
        .collect();
    let out = db.run(&list, 10);
    let call = out[2].as_ref().unwrap();
    assert_eq!(call.iter().filter(|s| !s.columns.is_empty()).count(), 2);
    let e = Db::open(config.clone(), "wrong").err().unwrap();
    assert!(e.contains("denied"), "{e}");
    encrypted(config, &password, "show status like 'Ssl_version'", "TLS");
}

#[test]
fn mssql() {
    let Some((config, password)) = server("NEX_DB_MSSQL", Kind::MsSql) else {
        return;
    };
    let mut db = Db::open(config.clone(), &password).unwrap();
    let script = "drop view if exists nex_v; drop table if exists nex_b; drop table if exists nex_a;
         create table nex_a (id int identity primary key, name nvarchar(40) not null default 'x;y', n decimal(20,4));
         create table nex_b (a_id int references nex_a (id), k int);
         create unique index nex_i on nex_b (k, a_id);\ngo\ncreate view nex_v as select name from nex_a;\nGO\n
         insert into nex_a (name, n) values (N'é ''q', 1.5), ('b', null), ('', -2);";
    let all = |db: &mut Db, script: &str| {
        let list = sql::split(script, Kind::MsSql).into_iter();
        let list: Vec<&str> = list.map(|r| &script[r]).collect();
        for r in db.run(&list, 10) {
            r.unwrap();
        }
    };
    all(&mut db, script);
    db.conn.load_schema();
    let Event::Schema(Ok(schemas)) = db.next() else {
        panic!("no schema")
    };
    let dbo = schemas.iter().find(|n| n.name == "dbo").unwrap();
    assert!(dbo.default);
    let has = |n: &str, k| dbo.tables.iter().any(|t| t.name == n && t.kind == k);
    assert!(has("nex_a", TableKind::Table) && has("nex_v", TableKind::View));
    let d = db.details("dbo", "nex_b");
    let index = "nex_i (k, a_id) unique".to_string();
    assert!(d.indexes.contains(&index), "{d:?}");
    assert!(d.foreign_keys[0].contains("nex_a"), "{d:?}");
    let view = db.details("dbo", "nex_v").definition;
    assert!(view.contains("create view"), "{view}");
    let d = db.details("dbo", "nex_a");
    assert!(d.columns[0].primary && d.columns[1].not_null && !d.columns[2].not_null);
    assert_eq!(d.columns[1].ty, "nvarchar(40)");
    // the definition makes the table again
    all(
        &mut db,
        "drop view nex_v; drop table nex_b; drop table nex_a",
    );
    all(&mut db, &d.definition);
    assert_eq!(db.details("dbo", "nex_a").columns.len(), 3);

    for (value, want) in [
        ("cast(1.10 as decimal(9,2))", "1.10"),
        ("cast(-0.05 as decimal(38,10))", "-0.0500000000"),
        ("cast(12.5 as money)", "12.5000"),
        ("cast(1.5 as float)", "1.5"),
        ("cast(9223372036854775807 as bigint)", "9223372036854775807"),
        ("cast('2024-02-03' as date)", "2024-02-03"),
        ("cast('04:05:06' as time(0))", "04:05:06"),
        (
            "cast('2024-02-03 04:05:06' as datetime)",
            "2024-02-03T04:05:06.000",
        ),
        (
            "cast('2024-02-03 04:05:06.789' as datetime2(3))",
            "2024-02-03 04:05:06.789",
        ),
        (
            "cast('2024-02-03 04:05:06 +02:00' as datetimeoffset(0))",
            "2024-02-03 04:05:06 +02:00",
        ),
        ("0x01ff", "0x01ff"),
        ("N'é€😀'", "é€😀"),
        ("cast('<a/>' as xml)", "<a/>"),
        (
            "cast('00112233-4455-6677-8899-AABBCCDDEEFF' as uniqueidentifier)",
            "00112233-4455-6677-8899-AABBCCDDEEFF",
        ),
    ] {
        let s = db.one(&format!("select {value} as v"));
        let got = s.rows[0][0].to_string();
        assert_eq!(got.to_lowercase(), want.to_lowercase(), "{value}");
    }
    let s = db.one("select cast(1 as bit), cast(null as int)");
    assert_eq!(s.rows[0], [Value::Bool(true), Value::Null]);
    // every row counted, few kept
    let many = "select top 5000 a.object_id from sys.all_columns a cross join sys.all_columns b";
    let s = db.run(&[many], 10).remove(0).unwrap().remove(0);
    assert_eq!((s.rows.len(), s.total), (10, Some(5000)));
    let s = db.run(&["print 'hello; you'"], 1).remove(0).unwrap();
    let mut told = s.iter().flat_map(|s| &s.messages);
    assert!(told.any(|m| m.contains("hello; you")), "{s:?}");
    let s = db.run(&["select 1; select 2, 3"], 9).remove(0).unwrap();
    assert_eq!(s.iter().filter(|s| !s.columns.is_empty()).count(), 2);
    let out = db.run(&["select 1", "select nope from nex_a", "select 2"], 9);
    assert_eq!(out.len(), 2);
    assert!(out[1].as_ref().unwrap_err().message.contains("nope"));

    // transactions, Stop and read-only
    let two = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
    db.conn
        .run(two("begin tran", "delete from nex_a"), Limit::rows(1));
    assert!(db.finish().1);
    db.conn.run(vec!["rollback".into()], Limit::rows(1));
    assert!(!db.finish().1);
    let started = Instant::now();
    db.conn
        .run(two("waitfor delay '00:00:25'", "select 1"), Limit::rows(1));
    std::thread::sleep(Duration::from_millis(300));
    db.conn.cancel();
    let (out, _) = db.finish();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(out.last().unwrap().is_err(), "{out:?}");
    assert_eq!(db.one("select 5").rows[0][0].to_string(), "5");
    let locked = Config {
        read_only: true,
        ..config.clone()
    };
    let mut ro = Db::open(locked, &password).unwrap();
    assert!(ro.run(&["delete from nex_a"], 1)[0].is_err());
    assert_eq!(ro.one("select count(*) from nex_a").rows.len(), 1);
    drop(ro);
    db.run(&["drop table nex_a"], 1).remove(0).unwrap();

    edits(&config, &password, "dbo");
    columns_and_plans(&config, &password, "dbo");
    designs(&config, &password, "dbo");
    through_ssh(&config, &password);
    let e = Db::open(config.clone(), "wrong").err().unwrap();
    assert!(e.contains("Login failed"), "{e}");
    let query = "select encrypt_option from sys.dm_exec_connections where session_id = @@spid";
    encrypted(config, &password, query, "TRUE");
}

/// `NEX_DB_CA`: the PEM file of the authority of the servers' certificate.
fn encrypted(config: Config, password: &str, query: &str, want: &str) {
    let Ok(ca) = std::env::var("NEX_DB_CA") else {
        return;
    };
    let with = |tls, ca: &str| Config {
        tls,
        ca_file: ca.into(),
        ..config.clone()
    };
    let shows = |c: Config| {
        let s = Db::open(c, password).unwrap().one(query);
        s.rows[0].last().unwrap().to_string()
    };
    // unknown authority: refused, unless told to accept it
    let e = Db::open(with(Tls::Verify, ""), password).err().unwrap();
    assert!(e.to_lowercase().contains("certificate"), "{e}");
    assert!(shows(with(Tls::Insecure, "")).starts_with(want));
    assert!(shows(with(Tls::Verify, &ca)).starts_with(want));
    assert!(!shows(with(Tls::Off, "")).starts_with(want));
}

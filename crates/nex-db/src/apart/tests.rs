//! SQLite in its process, next to SQLite as it always was.

use super::*;
use crate::sqlite::Sqlite;
use crate::{Backend, Config, Limit};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Not a test: this program as the process.
#[test]
#[ignore = "the process that the others start"]
fn process() {
    std::process::exit(serve());
}

fn temp(name: &str) -> PathBuf {
    start_with(&[
        "apart::tests::process",
        "--exact",
        "--ignored",
        "--nocapture",
    ]);
    let dir = std::env::temp_dir().join(format!("nex-db-apart-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::create_sqlite(&dir.join("a.db")).unwrap();
    dir
}

fn config(dir: &std::path::Path) -> Config {
    Config {
        path: dir.join("a.db").display().to_string(),
        ..Default::default()
    }
}

fn apart(config: &Config) -> Apart {
    Apart::open(config).unwrap()
}

fn here(config: &Config) -> Sqlite {
    Sqlite::open(config).unwrap()
}

/// The first value of the first row.
fn one(db: &mut dyn Backend, sql: &str) -> String {
    match db.query(sql, Limit::rows(1)) {
        Ok(mut sets) => sets
            .remove(0)
            .rows
            .first()
            .map_or(String::new(), |r| r[0].to_string()),
        Err(e) => format!("error: {e}"),
    }
}

fn all(db: &mut dyn Backend, statements: &[&str]) {
    for s in statements {
        db.query(s, Limit::rows(1))
            .unwrap_or_else(|e| panic!("{s}: {e}"));
    }
}

const MANY: &str = "insert into t (b, c) with recursive n(x) as \
                    (select 1 union all select x + 1 from n where x < 20000) \
                    select 'row ' || x, zeroblob(x % 300) from n";

#[test]
fn gives_what_sqlite_gives() {
    let (one, two) = (temp("same-one"), temp("same-two"));
    let mut a = apart(&config(&one));
    let mut b = here(&config(&two));
    let mut wrong = Vec::new();
    for sql in [
        "create table t (id integer primary key, b text unique, c blob)",
        MANY,
        "select * from t order by b limit 700",
        "select * from t",
        "select count(*), sum(length(c)), avg(id), null, 1.5 from t",
        "insert into t (b) values ('x'), ('y') returning id, b",
        "insert into t (b) values ('x')",
        "select nope from t",
        "select ?",
        "syntax",
        "begin",
        "update t set b = b || '!' where id % 3 = 0",
        "savepoint s",
        "delete from t where id > 100",
        "rollback to s",
        "commit",
        "create index i on t (c, b)",
        "with x as (select a.id from t a join t b on a.id = b.id + 1) select count(*) from x",
        "select b from t order by c desc, b limit 5",
        "pragma integrity_check",
        "create temp table u as select * from t",
        "select count(*) from u",
        "vacuum",
        "pragma journal_mode = wal",
        "delete from t where id % 2 = 0",
        "pragma wal_checkpoint(truncate)",
        "pragma journal_mode = truncate",
        "drop table t",
        "select count(*) from sqlite_schema",
    ] {
        for limit in [Limit::rows(100_000), Limit { rows: 9, bytes: 40 }] {
            // (what changes something is done once)
            if limit.rows == 9 && !sql.starts_with("select") {
                continue;
            }
            let (x, y) = (a.query(sql, limit), b.query(sql, limit));
            if x != y {
                wrong.push(format!("{sql}: {x:.200?} instead of {y:.200?}"));
            }
            if a.in_transaction() != b.in_transaction() {
                wrong.push(format!("{sql}: in a transaction: {:?}", a.in_transaction()));
            }
        }
    }
    all(&mut a, &["create table t (id integer primary key, b)"]);
    all(&mut b, &["create table t (id integer primary key, b)"]);
    for sql in [
        "insert into t (b) values (1), (2)",
        "update t set b = 3",
        "update no set b = 3",
    ] {
        let (x, y) = (a.change(sql), b.change(sql));
        if x != y {
            wrong.push(format!("{sql}: {x:?} instead of {y:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Several connections count up one number, each reading it first.
fn count_up(name: &str, mode: &str) {
    const EACH: usize = 60;
    let dir = temp(name);
    let config = config(&dir);
    let mut first = here(&config);
    all(
        &mut first,
        &[
            &format!("pragma journal_mode = {mode}"),
            "create table n (x int, pad)",
            "insert into n values (0, zeroblob(3000))",
        ],
    );
    std::thread::scope(|s| {
        for who in 0..4 {
            let config = &config;
            s.spawn(move || {
                let mut db: Box<dyn Backend> = match who {
                    0 | 1 => Box::new(apart(config)),
                    _ => Box::new(here(config)),
                };
                for i in 0..EACH {
                    let until = Instant::now() + Duration::from_secs(60);
                    while let Err(e) = db.query("begin immediate", Limit::rows(1)) {
                        assert!(Instant::now() < until, "{who}: {e}");
                    }
                    let x = one(&mut *db, "select x from n");
                    let set = format!("update n set x = {x} + 1, pad = zeroblob({})", 3000 + i * 9);
                    all(&mut *db, &[&set, "commit"]);
                }
            });
        }
    });
    assert_eq!(one(&mut first, "select x from n"), (4 * EACH).to_string());
    assert_eq!(one(&mut first, "pragma integrity_check"), "ok");
    // whoever is last takes the log away
    let mut last = apart(&config);
    drop(first);
    assert_eq!(one(&mut last, "select x from n"), (4 * EACH).to_string());
    drop(last);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        one(&mut here(&config), "select x from n"),
        (4 * EACH).to_string()
    );
}

#[test]
fn shares_a_write_ahead_log() {
    count_up("wal", "wal");
}

#[test]
fn shares_a_rollback_journal() {
    count_up("journal", "delete");
}

#[test]
fn sees_what_others_write() {
    let dir = temp("others");
    let config = config(&dir);
    let mut other = here(&config);
    for mode in ["delete", "wal"] {
        all(
            &mut other,
            &[
                &format!("pragma journal_mode = {mode}"),
                "drop table if exists t",
                "create table t (x)",
            ],
        );
        let mut db = apart(&config);
        for i in 1..=50 {
            all(&mut other, &["insert into t values (zeroblob(5000))"]);
            assert_eq!(
                one(&mut db, "select count(*) from t"),
                i.to_string(),
                "{mode}"
            );
        }
        all(&mut db, &["begin", "select * from t"]);
        if mode == "wal" {
            // what a transaction reads stays as it was
            all(&mut other, &["insert into t values (1)"]);
        }
        assert_eq!(one(&mut db, "select count(*) from t"), "50", "{mode}");
        all(&mut db, &["commit"]);
    }
}

#[test]
fn other_databases_only_when_named() {
    let dir = temp("attach");
    let path = |n: &str| dir.join(n).display().to_string();
    let mut db = apart(&config(&dir));
    all(
        &mut db,
        &[
            "create table t (x)",
            "insert into t values (5)",
            &format!("vacuum into '{}'", path("copy.db")),
            &format!("vacuum into '{}'", path("new.db")),
            &format!("attach '{}' as c", path("copy.db")),
            &format!("attach \"{}\" as d", path("new.db")),
            "delete from d.t",
            // one transaction in three files
            "begin",
            "insert into d.t select x + 1 from c.t",
            "update c.t set x = 9",
            "update main.t set x = 10",
            "commit",
        ],
    );
    assert_eq!(one(&mut db, "select x from d.t"), "6");
    assert_eq!(one(&mut db, "select x from c.t"), "9");
    let hidden = path("hidden.db");
    crate::create_sqlite(hidden.as_ref()).unwrap();
    let (a, b) = hidden.split_at(hidden.len() - 4);
    let said = one(&mut db, &format!("attach '{a}' || '{b}' as h"));
    assert!(
        said.contains("opens only databases") && said.contains("hidden.db"),
        "{said}"
    );
    // and it goes on
    assert_eq!(one(&mut db, "select x from t"), "10");
}

#[test]
fn stops_and_goes_on() {
    let dir = temp("stop");
    let mut db = apart(&config(&dir));
    let stop = db.interrupt();
    stop(); // nothing runs: nothing happens
    let started = Instant::now();
    let said = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            stop();
        });
        one(
            &mut db,
            "with recursive c(x) as (select 1 union all select x+1 from c) select count(*) from c",
        )
    });
    assert!(said.contains("interrupted"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(one(&mut db, "select 5"), "5");
}

#[test]
fn a_process_that_ends_leaves_a_whole_database() {
    for mode in ["delete", "wal"] {
        let dir = temp(&format!("killed-{mode}"));
        let config = config(&dir);
        let mut db = apart(&config);
        all(
            &mut db,
            &[
                &format!("pragma journal_mode = {mode}"),
                "create table t (id integer primary key, b, c)",
                MANY,
                // so little memory that the pages go to the file before the end
                "pragma cache_size = 5",
                "begin",
                "update t set b = 'half'",
            ],
        );
        assert_eq!(db.in_transaction(), Some(true));
        db.kill_for_tests();
        let said = one(&mut db, "select 1");
        assert!(said.contains("has ended"), "{said}");
        assert!(db.broken() && !db.alive());
        assert_eq!(db.in_transaction(), Some(false));
        // (its locks are gone, though `db` is still there)
        let mut next = apart(&config);
        assert_eq!(
            one(&mut next, "select count(*) from t where b = 'half'"),
            "0",
            "{mode}"
        );
        assert_eq!(one(&mut next, "pragma integrity_check"), "ok");
        all(&mut next, &["delete from t"]);
    }
}

#[test]
fn read_only_and_what_is_no_database() {
    let dir = temp("read-only");
    let mut config = config(&dir);
    all(
        &mut here(&config),
        &["create table t (x)", "pragma journal_mode = wal"],
    );
    config.read_only = true;
    let mut db = apart(&config);
    assert_eq!(one(&mut db, "select count(*) from t"), "0");
    let said = one(&mut db, "insert into t values (1)");
    assert!(said.contains("readonly"), "{said}");
    std::fs::write(&config.path, "no database at all, whatever its name is").unwrap();
    let said = Apart::open(&config).err().unwrap().message;
    assert_eq!(said, Sqlite::open(&config).err().unwrap().message);
}

#[test]
fn the_time_here() {
    let dir = temp("time");
    let config = config(&dir);
    let (mut a, mut b) = (apart(&config), here(&config));
    for sql in [
        "select datetime(1700000000, 'unixepoch', 'localtime')",
        "select datetime(1720000000, 'unixepoch', 'localtime')",
        "select length(randomblob(9)), date('now')",
    ] {
        assert_eq!(one(&mut a, sql), one(&mut b, sql), "{sql}");
    }
}

#[test]
fn copies_of_the_shared_memory() {
    let words = || -> Vec<AtomicU32> { (0..WORDS).map(|_| AtomicU32::new(0)).collect() };
    let (a, b) = ([words(), words()], [words(), words()]);
    // SAFETY: they live until the end of the test.
    let regions =
        |m: &[Vec<AtomicU32>; 2]| m.each_ref().map(|w| unsafe { Region::new(w.as_ptr()) });
    let (mut ra, mut rb) = (regions(&a), regions(&b));
    for (r, i) in [(0, 0), (0, 1), (0, WORDS - 1), (1, 0), (1, 77)] {
        a[r][i].store(i as u32 + 7, Ordering::Relaxed);
    }
    let said = changes(&mut ra);
    assert_eq!(said.len(), 4 * (4 * 3 + 5));
    take_over(&mut rb, &said).unwrap();
    for r in 0..2 {
        for i in 0..WORDS {
            assert_eq!(
                a[r][i].load(Ordering::Relaxed),
                b[r][i].load(Ordering::Relaxed)
            );
        }
    }
    // neither says again what the other knows
    assert!(changes(&mut ra).is_empty() && changes(&mut rb).is_empty());
    for odd in [
        &said[..said.len() - 1],
        &said[..said.len() - 4],
        &[2, 0, 0, 0],
    ] {
        assert!(take_over(&mut rb, odd).is_none());
    }
}

/// How much longer it takes: `cargo test --release -p nex-db -- --ignored speed --nocapture`
#[test]
#[ignore = "a measurement"]
fn speed() {
    let dir = temp("speed");
    let config = config(&dir);
    all(
        &mut here(&config),
        &[
            "create table t (id integer primary key, b, c)",
            "insert into t (b, c) with recursive n(x) as (select 1 union all select x + 1 from n \
             where x < 2000000) select 'row ' || x, randomblob(80) from n",
            "create index i on t (b)",
        ],
    );
    println!(
        "{} MB",
        std::fs::metadata(&config.path).unwrap().len() >> 20
    );
    for sql in [
        "select count(*) from t where c like 'a%'",
        "select * from t limit 100000",
        "select sum(length(c)) from t where b in (select 'row ' || (id * 7) from t limit 50000)",
        "select b from t order by c limit 10",
        "update t set b = b || '!' where id % 10 = 0",
    ] {
        let time = |db: &mut dyn Backend| {
            let started = Instant::now();
            db.query(sql, Limit::rows(200_000)).unwrap();
            started.elapsed()
        };
        println!(
            "{:>9.1?} here, {:>9.1?} apart: {sql}",
            time(&mut here(&config)),
            time(&mut apart(&config))
        );
    }
    let started = Instant::now();
    apart(&config);
    println!("{:?} to open", started.elapsed());
    let _ = std::fs::remove_dir_all(dir);
}

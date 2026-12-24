//! How a database runs a statement: its EXPLAIN, read into steps.

use crate::sql::{self, What};
use crate::{Backend, Error, Kind, Limit, Result, Value};
use serde_json::Value as Json;

/// One step of a plan. Its parts, which run first, follow it, one deeper.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Step {
    pub depth: usize,
    /// "Seq Scan on orders o".
    pub title: String,
    /// "Filter: (total > 3)".
    pub details: Vec<String>,
    /// The rows the database expects it to give.
    pub rows: Option<f64>,
    /// The rows it gave, over all the times it ran.
    pub actual_rows: Option<f64>,
    /// How often it ran.
    pub loops: Option<f64>,
    /// In the database's own unit, with its parts.
    pub cost: Option<f64>,
    /// Milliseconds, over all the times it ran.
    pub ms: Option<f64>,
    /// Its own part of the whole, without its parts': 0 to 1.
    pub share: Option<f32>,
    /// It reads a whole table.
    pub full_scan: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// The statement ran, and its steps were timed.
    pub measured: bool,
    /// As the server wrote it.
    pub text: String,
}

/// Whether the kind of database can time the steps of a statement.
pub fn can_measure(kind: Kind) -> bool {
    kind != Kind::Sqlite
}

/// Asks for the plan of a statement. `measure` runs it, to time its steps:
/// only a statement that changes nothing.
pub(crate) fn explain(
    db: &mut dyn Backend,
    kind: Kind,
    statement: &str,
    measure: bool,
) -> Result<Plan> {
    let first = sql::first_word(statement, kind);
    match first.as_str() {
        "SELECT" | "WITH" | "VALUES" | "TABLE" | "INSERT" | "UPDATE" | "DELETE" | "MERGE"
        | "REPLACE" => {}
        "EXPLAIN" => {
            return Err(Error::new(
                "This statement asks for a plan already. Run it, or leave out EXPLAIN.",
            ))
        }
        _ => {
            return Err(Error::new(
                "Only a query, or a statement that changes rows, has a plan.",
            ))
        }
    }
    if measure {
        if !can_measure(kind) {
            return Err(Error::new(format!(
                "{} does not measure the steps of a plan.",
                kind.label()
            )));
        }
        if changes(statement, kind) || sql::split(statement, kind).len() != 1 {
            return Err(Error::new(
                "To measure a plan the statement has to run, and this one changes the database. Explain Statement shows its plan without running it.",
            ));
        }
    }
    if kind == Kind::MsSql {
        return showplan(db, statement, measure);
    }
    let maria = db.server().contains("MariaDB");
    let mut ask = |before: &str| -> Result<String> {
        let sets = db
            .query(&format!("{before} {statement}"), Limit::rows(100_000))
            .map_err(|mut e| {
                e.offset = e.offset.and_then(|o| o.checked_sub(before.len() + 1));
                e
            })?;
        let rows = sets.into_iter().next().map(|s| s.rows).unwrap_or_default();
        // SQLite: (id, parent, not used, text)
        Ok(rows
            .iter()
            .map(|r| {
                let cells: Vec<String> = r.iter().map(cell).collect();
                cells.join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n"))
    };
    let text = match kind {
        Kind::Sqlite => ask("EXPLAIN QUERY PLAN")?,
        Kind::Postgres if measure => ask("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)")?,
        Kind::Postgres => ask("EXPLAIN (FORMAT JSON)")?,
        // see above
        Kind::MsSql => String::new(),
        Kind::MySql => {
            match (maria, measure) {
                (true, true) => ask("ANALYZE FORMAT=JSON")?,
                (true, false) => ask("EXPLAIN FORMAT=JSON")?,
                (false, true) => ask("EXPLAIN ANALYZE")?,
                // older servers do not know TREE, and newer ones not for
                // every statement
                (false, false) => match ask("EXPLAIN FORMAT=TREE") {
                    Ok(t) if t.trim_start().starts_with("->") => t,
                    _ => ask("EXPLAIN FORMAT=JSON")?,
                },
            }
        }
    };
    let mut plan = read(&text, kind);
    if plan.steps.is_empty() {
        return Err(Error::new(format!(
            "The database gave no plan that can be shown:\n{}",
            text.chars().take(500).collect::<String>()
        )));
    }
    plan.measured = measure;
    plan.text = if kind == Kind::Sqlite {
        outline(&plan.steps)
    } else {
        text
    };
    Ok(plan)
}

/// A value as text; MySQL's plans may be typed as bytes.
fn cell(v: &Value) -> String {
    match v {
        Value::Blob(b) => String::from_utf8_lossy(b).into_owned(),
        v => v.to_string(),
    }
}

/// Whether a statement can change something, by its words.
fn changes(statement: &str, kind: Kind) -> bool {
    let words: Vec<String> = sql::tokens(statement, kind)
        .iter()
        .filter(|t| t.what == What::Word)
        .map(|t| statement[t.start..t.end].to_ascii_uppercase())
        .collect();
    let query = ["SELECT", "WITH", "VALUES", "TABLE"]
        .iter()
        .any(|w| words.first().is_some_and(|f| f == w));
    !query
        || words.iter().enumerate().any(|(i, w)| match w.as_str() {
            // SELECT ... INTO makes a table, or a file
            "INSERT" | "DELETE" | "MERGE" | "INTO" => true,
            // FOR UPDATE, FOR NO KEY UPDATE
            "UPDATE" => i == 0 || !matches!(words[i - 1].as_str(), "FOR" | "KEY"),
            _ => false,
        })
}

fn read(text: &str, kind: Kind) -> Plan {
    let mut steps = Vec::new();
    // the time of a step does not hold that of its parts
    let mut own = false;
    match kind {
        Kind::Sqlite => sqlite(text, &mut steps),
        Kind::MsSql => {
            if let Ok(doc) = roxmltree::Document::parse(text) {
                operators(doc.root_element(), 0, &mut steps);
            }
        }
        Kind::MySql if text.trim_start().starts_with("->") => tree(text, &mut steps),
        _ => {
            let v: Json = serde_json::from_str(text).unwrap_or_default();
            if kind == Kind::Postgres {
                postgres(&v[0]["Plan"], 0, 1.0, &mut steps);
            } else {
                own = true;
                block(&v["query_block"], 0, &mut steps);
            }
        }
    }
    shares(&mut steps, own);
    Plan {
        steps,
        ..Default::default()
    }
}

/// SQL Server gives its plans as XML, once a SET option asks for them.
fn showplan(db: &mut dyn Backend, statement: &str, measure: bool) -> Result<Plan> {
    let option = if measure {
        "STATISTICS XML"
    } else {
        "SHOWPLAN_XML"
    };
    let none = Limit::rows(1);
    db.query(&format!("SET {option} ON"), none)?;
    let answer = db.query(statement, none);
    // (else every statement after it gives a plan)
    let off = db.query(&format!("SET {option} OFF"), none);
    let sets = answer?;
    off?;
    // measured, it comes after the statement's own rows
    let text = sets.iter().rev().find_map(|s| {
        let cell = cell(s.rows.first()?.first()?);
        cell.contains("<ShowPlanXML").then_some(cell)
    });
    let text = text.ok_or_else(|| Error::new("The database gave no plan."))?;
    let mut plan = read(&text, Kind::MsSql);
    if plan.steps.is_empty() {
        return Err(Error::new("This statement has no plan."));
    }
    plan.measured = measure;
    plan.text = text;
    Ok(plan)
}

/// The `RelOp` elements in `node`, each with those in it one deeper.
fn operators(node: roxmltree::Node, depth: usize, out: &mut Vec<Step>) {
    for n in node.children().filter(roxmltree::Node::is_element) {
        if n.tag_name().name() == "RelOp" {
            out.push(operator(n));
            if let Some(s) = out.last_mut() {
                s.depth = depth;
            }
            operators(n, depth + 1, out);
        } else {
            operators(n, depth, out);
        }
    }
}

fn operator(n: roxmltree::Node) -> Step {
    let number = |n: roxmltree::Node, k: &str| n.attribute(k).and_then(|v| v.parse::<f64>().ok());
    let name = n.attribute("PhysicalOp").unwrap_or("Step");
    let logical = n.attribute("LogicalOp").unwrap_or(name);
    let mut title = name.to_string();
    if logical != name {
        title.push_str(&format!(" ({logical})"));
    }
    let mut step = Step {
        // (it says the rows of each run)
        rows: number(n, "EstimateRows").map(|r| {
            let more = |k| number(n, k).unwrap_or(0.0);
            r * (1.0 + more("EstimateRebinds") + more("EstimateRewinds"))
        }),
        cost: number(n, "EstimatedTotalSubtreeCost"),
        full_scan: matches!(name, "Table Scan" | "Clustered Index Scan"),
        ..Default::default()
    };
    let is = |n: &roxmltree::Node, name: &str| n.tag_name().name() == name;
    // what belongs to this step, not to the ones in it
    for part in n.children().filter(roxmltree::Node::is_element) {
        if is(&part, "RunTimeInformation") {
            let sum = |k: &str| {
                let all: Vec<f64> = part.children().filter_map(|t| number(t, k)).collect();
                (!all.is_empty()).then(|| all.iter().sum::<f64>())
            };
            step.actual_rows = sum("ActualRows");
            step.loops = sum("ActualExecutions");
            // the threads run side by side
            step.ms = part
                .children()
                .filter_map(|t| number(t, "ActualElapsedms"))
                .reduce(f64::max);
            continue;
        }
        for child in part.children().filter(roxmltree::Node::is_element) {
            if is(&child, "Object") {
                let names: Vec<&str> = ["Table", "Index"]
                    .iter()
                    .filter_map(|k| child.attribute(*k))
                    .collect();
                if !names.is_empty() && !title.contains(" on ") {
                    title.push_str(&format!(" on {}", names.join(" ")));
                }
            }
            if is(&child, "Predicate") || is(&child, "SeekPredicates") {
                let label = if is(&child, "Predicate") {
                    "Filter"
                } else {
                    "Seek"
                };
                let texts: Vec<&str> = child
                    .descendants()
                    .filter_map(|d| d.attribute("ScalarString"))
                    .collect();
                if let Some(first) = texts.first() {
                    step.details.push(format!("{label}: {first}"));
                }
            }
        }
    }
    step.title = title;
    step
}

/// Works out each step's own part of the time, or else of the cost.
fn shares(steps: &mut [Step], own: bool) {
    // SQL Server counts whole milliseconds: a quick query took none
    let timed = steps.iter().any(|s| s.ms.is_some_and(|m| m > 0.0));
    let value = |s: &Step| if timed { s.ms } else { s.cost };
    // with its parts; a step that does not say has theirs
    let mut whole = vec![0.0f64; steps.len()];
    let mut mine = vec![0.0f64; steps.len()];
    for i in (0..steps.len()).rev() {
        let depth = steps[i].depth;
        let parts: f64 = (i + 1..steps.len())
            .take_while(|j| steps[*j].depth > depth)
            .filter(|j| steps[*j].depth == depth + 1)
            .map(|j| whole[j])
            .sum();
        let v = value(&steps[i]);
        mine[i] = match v {
            Some(v) if own && timed => v,
            // a LIMIT can stop its parts early: they say more than it
            Some(v) => (v - parts).max(0.0),
            None => 0.0,
        };
        whole[i] = mine[i] + parts;
    }
    let total: f64 = mine.iter().sum();
    if total > 0.0 {
        for (s, m) in steps.iter_mut().zip(mine) {
            s.share = Some((m / total) as f32);
        }
    }
}

/// The steps as text, for a database that has no text of its own.
fn outline(steps: &[Step]) -> String {
    steps
        .iter()
        .map(|s| format!("{}{}\n", "    ".repeat(s.depth), s.title))
        .collect()
}

/// EXPLAIN QUERY PLAN: a step in each row, with its number and its
/// parent's.
fn sqlite(text: &str, out: &mut Vec<Step>) {
    let mut depths: Vec<(&str, usize)> = Vec::new();
    for line in text.lines() {
        let mut it = line.splitn(4, '\t');
        let (Some(id), Some(parent), _, Some(title)) = (it.next(), it.next(), it.next(), it.next())
        else {
            continue;
        };
        let depth = depths
            .iter()
            .find(|(p, _)| *p == parent)
            .map_or(0, |(_, d)| d + 1);
        depths.push((id, depth));
        out.push(Step {
            depth,
            title: title.to_string(),
            full_scan: title.starts_with("SCAN ")
                && !title.contains(" USING ")
                && !title.contains("CONSTANT ROW")
                && !title.contains("VIRTUAL TABLE")
                && !title.starts_with("SCAN ("),
            ..Default::default()
        });
    }
}

fn words(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Array(a) => a.iter().map(words).collect::<Vec<_>>().join(", "),
        Json::Null => String::new(),
        v => v.to_string(),
    }
}

/// A number, which MySQL may write in quotes.
fn number(v: &Json) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok())
}

/// `side`: how many processes run the step side by side.
fn postgres(p: &Json, depth: usize, side: f64, out: &mut Vec<Step>) {
    let Some(node) = p["Node Type"].as_str() else {
        return;
    };
    let mut title = match (node, p["Join Type"].as_str(), p["Operation"].as_str()) {
        ("ModifyTable", _, Some(op)) => op.to_string(),
        (_, Some(join), _) if join != "Inner" => match node.strip_suffix(" Join") {
            Some(n) => format!("{n} {join} Join"),
            None => format!("{node} {join} Join"),
        },
        ("Aggregate", _, _) => match p["Strategy"].as_str() {
            Some("Hashed") => "Hash Aggregate".into(),
            Some("Sorted") => "Group Aggregate".into(),
            _ => node.to_string(),
        },
        _ => node.to_string(),
    };
    if p["Parallel Aware"] == true {
        title = format!("Parallel {title}");
    }
    if let Some(i) = p["Index Name"].as_str() {
        title.push_str(&format!(" using {i}"));
    }
    let of = ["Relation Name", "CTE Name", "Function Name"]
        .iter()
        .find_map(|k| p[*k].as_str());
    if let Some(t) = of {
        title.push_str(&format!(" on {t}"));
    }
    if let Some(a) = p["Alias"].as_str().filter(|a| Some(*a) != of) {
        title.push_str(&format!(" {}{a}", if of.is_none() { "on " } else { "" }));
    }
    let mut details = Vec::new();
    if let Some(s) = p["Subplan Name"].as_str() {
        details.push(s.to_string());
    }
    for k in [
        "Index Cond",
        "Recheck Cond",
        "Hash Cond",
        "Merge Cond",
        "Join Filter",
        "Filter",
        "One-Time Filter",
        "Sort Key",
        "Presorted Key",
        "Group Key",
        "Cache Key",
        "Rows Removed by Filter",
        "Rows Removed by Join Filter",
        "Rows Removed by Index Recheck",
        "Heap Fetches",
        "Sort Method",
        "Workers Planned",
        "Workers Launched",
    ] {
        let v = &p[k];
        if !v.is_null() && *v != 0 {
            details.push(format!("{k}: {}", words(v)));
        }
    }
    if p["Sort Space Type"] == "Disk" {
        details.push(format!(
            "Sorted on disk: {} kB",
            words(&p["Sort Space Used"])
        ));
    }
    let (hit, read) = (&p["Shared Hit Blocks"], &p["Shared Read Blocks"]);
    if number(hit).unwrap_or(0.0) + number(read).unwrap_or(0.0) > 0.0 {
        details.push(format!(
            "Pages: {} from memory, {} read",
            words(hit),
            words(read)
        ));
    }
    let loops = number(&p["Actual Loops"]);
    if loops == Some(0.0) {
        details.push("Never ran".into());
    }
    let times = |k: &str| Some(number(&p[k])? * loops?);
    out.push(Step {
        depth,
        title,
        details,
        // as often as it ran, to be compared with the rows it gave
        rows: number(&p["Plan Rows"]).map(|r| r * loops.unwrap_or(1.0).max(1.0)),
        actual_rows: times("Actual Rows"),
        loops,
        cost: number(&p["Total Cost"]),
        // what ran side by side took the time once
        ms: times("Actual Total Time").map(|t| t / side.min(loops.unwrap_or(1.0)).max(1.0)),
        share: None,
        full_scan: node == "Seq Scan",
    });
    let side = number(&p["Workers Launched"]).map_or(side, |w| w + 1.0);
    for part in p["Plans"].as_array().into_iter().flatten() {
        postgres(part, depth + 1, side, out);
    }
}

/// MySQL's FORMAT=TREE:
/// `    -> Table scan on o  (cost=0.35 rows=3) (actual time=0.1..0.2 rows=3 loops=1)`.
fn tree(text: &str, out: &mut Vec<Step>) {
    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("-> ") else {
            // a condition with line breaks
            if let Some(last) = out.last_mut().filter(|_| !trimmed.is_empty()) {
                last.title = format!("{} {}", last.title, trimmed);
            }
            continue;
        };
        let ends = ["(cost=", "(actual time=", "(never executed)"]
            .iter()
            .filter_map(|m| rest.rfind(&format!("  {m}")))
            .min();
        let (title, numbers) = rest.split_at(ends.unwrap_or(rest.len()));
        let (estimate, actual) = match numbers.find("(actual time=") {
            Some(i) => numbers.split_at(i),
            None => (numbers, ""),
        };
        // the end of a range, `0.1..0.2`
        let get = |part: &str, key: &str| -> Option<f64> {
            let from = part.find(&format!("{key}="))? + key.len() + 1;
            let v = part[from..].split([' ', ')']).next()?;
            v.rsplit("..").next()?.parse().ok()
        };
        let loops = get(actual, "loops");
        let title = title.trim_end();
        let table = title.strip_prefix("Table scan on ");
        let mut details = Vec::new();
        if numbers.contains("(never executed)") {
            details.push("Never ran".into());
        }
        out.push(Step {
            depth: (line.len() - trimmed.len()) / 4,
            title: title.to_string(),
            details,
            rows: get(estimate, "rows").map(|r| r * loops.unwrap_or(1.0).max(1.0)),
            actual_rows: get(actual, "rows").zip(loops).map(|(r, l)| r * l),
            loops,
            cost: get(estimate, "cost"),
            ms: get(actual, "time").zip(loops).map(|(t, l)| t * l),
            share: None,
            full_scan: table.is_some_and(|t| !t.starts_with('<')),
        });
    }
}

/// FORMAT=JSON of MariaDB, and of MySQL where it has no TREE: a query, or
/// what is done with its rows, with the parts in it.
fn block(v: &Json, depth: usize, out: &mut Vec<Step>) {
    let Some(all) = v.as_object() else {
        return;
    };
    for (key, v) in all {
        let named = match key.as_str() {
            "table" => {
                table(v, depth, out);
                continue;
            }
            "nested_loop" | "query_specifications" => {
                let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
                let mut depth = depth;
                if list.len() > 1 && key == "nested_loop" {
                    out.push(Step {
                        depth,
                        title: "Nested loop".into(),
                        ..Default::default()
                    });
                    depth += 1;
                }
                for part in list {
                    block(part, depth, out);
                }
                continue;
            }
            "query_block" => format!("Query {}", words(&v["select_id"])),
            "filesort" | "ordering_operation" => "Sort".into(),
            "grouping_operation" => "Group".into(),
            "duplicates_removal" => "Remove duplicates".into(),
            "temporary_table" => "Temporary table".into(),
            "block-nl-join" => "Join with a buffer".into(),
            "union_result" => "Union".into(),
            "materialized" | "materialized_from_subquery" => "Materialize".into(),
            "subqueries"
            | "attached_subqueries"
            | "optimized_away_subqueries"
            | "having_subqueries"
            | "select_list_subqueries"
            | "order_by_subqueries"
            | "group_by_subqueries" => "Subquery".into(),
            "windowing" | "window_functions_computation" => "Window functions".into(),
            "read_sorted_file" | "expression_cache" | "query_plan" => {
                block(v, depth, out);
                continue;
            }
            _ => continue,
        };
        let list = match v {
            Json::Array(a) => a.as_slice(),
            v => std::slice::from_ref(v),
        };
        for v in list {
            // the array's objects are blocks themselves
            let v = v
                .get("query_block")
                .filter(|_| key != "query_block")
                .unwrap_or(v);
            let sorts = key == "filesort";
            out.push(Step {
                depth,
                title: named.clone(),
                details: facts(v),
                actual_rows: number(&v["r_output_rows"]),
                loops: number(&v["r_loops"]),
                cost: number(&v["cost_info"]["query_cost"]).or_else(|| number(&v["cost"])),
                ms: sorts.then(|| number(&v["r_total_time_ms"])).flatten(),
                ..Default::default()
            });
            block(v, depth + 1, out);
        }
    }
}

fn facts(v: &Json) -> Vec<String> {
    [
        ("message", "Note"),
        ("sort_key", "Sort key"),
        ("join_type", "Join"),
        ("attached_condition", "Filter"),
        ("index_condition", "Index condition"),
        ("having_condition", "Having"),
        ("ref", "Looked up by"),
        ("using_index", "Reads only the index"),
        ("first_match", "First match of"),
    ]
    .iter()
    .filter(|(k, _)| !v[*k].is_null())
    .map(|(k, label)| match &v[*k] {
        Json::Bool(_) => label.to_string(),
        v => format!("{label}: {}", words(v)),
    })
    .collect()
}

fn table(v: &Json, depth: usize, out: &mut Vec<Step>) {
    let name = words(&v["table_name"]);
    let access = v["access_type"].as_str().unwrap_or_default();
    let mut title = match access {
        "ALL" => "Table scan",
        "index" => "Index scan",
        "range" => "Index range scan",
        "" => "Table",
        _ => "Index lookup",
    }
    .to_string();
    if !name.is_empty() {
        title.push_str(&format!(" on {name}"));
    }
    if let Some(k) = v["key"].as_str() {
        title.push_str(&format!(" using {k}"));
    }
    let loops = number(&v["r_loops"]);
    let times = loops.unwrap_or(1.0).max(1.0);
    let rows = ["rows", "rows_examined_per_scan"]
        .iter()
        .find_map(|k| number(&v[*k]));
    let ms = number(&v["r_table_time_ms"])
        .map(|t| t + number(&v["r_other_time_ms"]).unwrap_or(0.0))
        .or_else(|| number(&v["r_total_time_ms"]));
    out.push(Step {
        depth,
        title,
        details: facts(v),
        rows: rows.map(|r| r * times),
        actual_rows: number(&v["r_rows"]).zip(loops).map(|(r, l)| r * l),
        loops,
        cost: number(&v["cost_info"]["prefix_cost"]).or_else(|| number(&v["cost"])),
        ms,
        share: None,
        full_scan: access == "ALL" && !name.starts_with('<'),
    });
    block(v, depth + 1, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(p: &Plan) -> Vec<String> {
        p.steps
            .iter()
            .map(|s| format!("{}{}", " ".repeat(s.depth), s.title))
            .collect()
    }

    fn share(p: &Plan, i: usize) -> i32 {
        (p.steps[i].share.unwrap() * 100.0).round() as i32
    }

    #[test]
    fn postgres_steps() {
        let p = read(
            r#"[{"Plan": {"Node Type": "Hash Join", "Join Type": "Left", "Total Cost": 100.0, "Plan Rows": 12,
              "Actual Total Time": 10.0, "Actual Rows": 9, "Actual Loops": 1, "Hash Cond": "(a.x = b.y)",
              "Plans": [
                {"Node Type": "Seq Scan", "Relation Name": "a", "Alias": "a", "Total Cost": 60.0, "Plan Rows": 5,
                 "Actual Total Time": 4.0, "Actual Rows": 5, "Actual Loops": 1, "Rows Removed by Filter": 0},
                {"Node Type": "Index Scan", "Index Name": "b_pkey", "Relation Name": "b", "Alias": "q",
                 "Total Cost": 8.0, "Plan Rows": 1, "Actual Total Time": 0.5, "Actual Rows": 2, "Actual Loops": 3}]}}]"#,
            Kind::Postgres,
        );
        assert_eq!(
            titles(&p),
            [
                "Hash Left Join",
                " Seq Scan on a",
                " Index Scan using b_pkey on b q"
            ]
        );
        assert_eq!(p.steps[0].details, ["Hash Cond: (a.x = b.y)"]);
        assert!(p.steps[1].details.is_empty() && p.steps[1].full_scan);
        // over its three times
        let s = &p.steps[2];
        assert_eq!(
            (s.rows, s.actual_rows, s.ms),
            (Some(3.0), Some(6.0), Some(1.5))
        );
        assert_eq!([0, 1, 2].map(|i| share(&p, i)), [45, 40, 15]);
    }

    #[test]
    fn postgres_workers_share_the_time() {
        let text = r#"[{"Plan": {"Node Type": "Gather", "Actual Total Time": 24.0, "Actual Rows": 8,
            "Actual Loops": 1, "Workers Launched": 1, "Plans": [
                {"Node Type": "Sort", "Actual Total Time": 20.0, "Actual Rows": 4, "Actual Loops": 2},
                {"Node Type": "Result", "Actual Total Time": 1.0, "Actual Rows": 1, "Actual Loops": 1}]}}]"#;
        let p = read(text, Kind::Postgres);
        let got: Vec<_> = p.steps.iter().map(|s| (s.ms, s.actual_rows)).collect();
        assert_eq!(
            got,
            [
                (Some(24.0), Some(8.0)),
                (Some(20.0), Some(8.0)),
                (Some(1.0), Some(1.0))
            ]
        );
    }

    #[test]
    fn mysql_steps() {
        let p = read(
            "-> Sort: `sum(o.total)` DESC  (actual time=0.299..0.3 rows=1 loops=1)\n\
             \x20   -> Inner hash join (o.customer_id = c.id)  (cost=1 rows=1) (actual time=0.0197..0.2 rows=2 loops=1)\n\
             \x20       -> Table scan on o  (cost=0.35 rows=3) (actual time=0.003..0.05 rows=3 loops=2)\n\
             \x20       -> Hash\n\
             \x20           -> Table scan on <temporary>  (cost=0.45 rows=1.2e+3) (never executed)\n",
            Kind::MySql,
        );
        assert_eq!(p.steps.len(), 5);
        assert_eq!(p.steps[1].title, "Inner hash join (o.customer_id = c.id)");
        let s = &p.steps[2];
        assert!(s.full_scan && s.depth == 2);
        assert_eq!(
            (s.cost, s.rows, s.actual_rows),
            (Some(0.35), Some(6.0), Some(6.0))
        );
        assert!((s.ms.unwrap() - 0.1).abs() < 1e-9);
        assert_eq!([0, 1, 2, 3].map(|i| share(&p, i)), [33, 33, 33, 0]);
        let s = &p.steps[4];
        assert!(!s.full_scan);
        assert_eq!((s.rows, s.details.len()), (Some(1200.0), 1));
    }

    #[test]
    fn mariadb_steps() {
        let p = read(
            r#"{"query_block": {"select_id": 1, "r_total_time_ms": 9, "filesort": {"sort_key": "x", "r_loops": 1,
              "r_total_time_ms": 1, "r_output_rows": 4, "temporary_table": {"nested_loop": [
                {"table": {"table_name": "c", "access_type": "ALL", "rows": 2, "r_loops": 1, "r_rows": 2,
                  "r_table_time_ms": 2, "r_other_time_ms": 1, "attached_condition": "c.city = 'x'"}},
                {"table": {"table_name": "o", "access_type": "ref", "key": "k", "rows": 1, "r_loops": 2, "r_rows": 1.5,
                  "r_table_time_ms": 4, "r_other_time_ms": 0}}],
                "subqueries": [{"query_block": {"select_id": 2, "table": {"message": "No tables used"}}}]}}}}"#,
            Kind::MySql,
        );
        assert_eq!(
            titles(&p),
            [
                "Sort",
                " Temporary table",
                "  Nested loop",
                "   Table scan on c",
                "   Index lookup on o using k",
                "  Subquery",
                "   Table"
            ]
        );
        assert_eq!(p.steps[3].details, ["Filter: c.city = 'x'"]);
        assert_eq!(p.steps[4].actual_rows, Some(3.0));
        assert_eq!([0, 3, 4].map(|i| share(&p, i)), [13, 38, 50]);
    }

    #[test]
    fn sqlite_steps() {
        let p = read(
            "3\t0\t0\tMERGE (UNION)\n5\t3\t0\tLEFT\n9\t5\t0\tSCAN o\n12\t3\t0\tRIGHT\n14\t12\t0\tSEARCH c USING INTEGER PRIMARY KEY (rowid=?)",
            Kind::Sqlite,
        );
        assert_eq!(
            p.steps.iter().map(|s| s.depth).collect::<Vec<_>>(),
            [0, 1, 2, 1, 2]
        );
        assert!(p.steps[2].full_scan && !p.steps[4].full_scan);
        assert!(p.steps[0].share.is_none());
        assert!(outline(&p.steps).contains("\n        SCAN o\n"));
    }

    #[test]
    fn only_queries_are_measured() {
        let c = |s: &str| changes(s, Kind::Postgres);
        assert!(!c("select * from t for update"));
        assert!(!c("(select 'delete', \"insert\" from t for no key update)"));
        assert!(!c("with a as (select 1) select * from a"));
        for s in [
            "delete from t",
            "with a as (delete from t returning *) select * from a",
            "select * into u from t",
            "with a as (select 1) update t set x = 1",
        ] {
            assert!(c(s), "{s}");
        }
    }
}

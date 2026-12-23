//! Connectors run as in mxGraph: `routes.json` holds the points that its own
//! code gives.

use nex_diagram::geom::{p, r, P, R};
use nex_diagram::route::{self, Ends, ALL};
use serde_json::Value;

fn nums(v: &Value) -> Vec<f64> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default()
}

fn point(v: &Value) -> Option<P> {
    let n = nums(v);
    (n.len() == 2).then(|| p(n[0], n[1]))
}

fn rect(v: &Value) -> Option<R> {
    let n = nums(v);
    (n.len() == 4).then(|| r(n[0], n[1], n[2], n[3]))
}

#[test]
fn as_mxgraph() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("routes.json")).unwrap();
    let mut wrong = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let hints: Vec<P> = c["h"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(point)
            .collect();
        let e = Ends {
            from: point(&c["a"]),
            to: point(&c["b"]),
            source: rect(&c["s"]),
            target: rect(&c["t"]),
            same: false,
            jetty: (c["js"].as_f64().unwrap(), c["jt"].as_f64().unwrap()),
            ports: (ALL, ALL),
            hints: &hints,
        };
        let way = match c["kind"].as_str().unwrap() {
            "OrthConnector" => route::orthogonal(&e),
            "SegmentConnector" => route::segments(&e),
            "ElbowConnector" => route::elbow(&e, c["v"] == true),
            _ => route::entity(&e, 30.0, (None, None)),
        };
        let want: Vec<P> = c["way"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(point)
            .collect();
        let same = way.len() == want.len() && way.iter().zip(&want).all(|(a, b)| a.dist(*b) < 0.11);
        if !same {
            wrong.push(format!("{i} {c}\n   ours {way:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        cases.len(),
        wrong[..wrong.len().min(6)].join("\n")
    );
}

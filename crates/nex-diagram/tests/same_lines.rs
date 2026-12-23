//! The hand-drawn lines are those of rough.js 4.6.4 and perfect-freehand
//! 1.2.0, point for point: `rough.json` was written by them.

use nex_diagram::geom::{p, Path, Seg, P};
use nex_diagram::{freehand, rough};

fn check(name: &str, kind: &str, path: &Path, want: &serde_json::Value) {
    let mut all = Vec::new();
    for s in &path.0 {
        match *s {
            Seg::M(a) | Seg::L(a) => all.extend([a]),
            Seg::Q(a, b) => all.extend([a, b]),
            Seg::C(a, b, c) => all.extend([a, b, c]),
            Seg::Z => {}
        }
    }
    assert_eq!(want[1], kind, "{name}");
    assert_eq!(
        path.0.len() as u64,
        want[2].as_u64().unwrap(),
        "{name} {kind}"
    );
    numbers(name, all, want);
}

fn numbers(name: &str, all: Vec<P>, want: &serde_json::Value) {
    let all: Vec<f64> = all.iter().flat_map(|q| [q.x, q.y]).collect();
    let n = all.len();
    let got = all
        .iter()
        .enumerate()
        .filter(|(i, _)| *i < 24 || *i >= n.saturating_sub(12))
        .map(|(_, v)| *v);
    let want: Vec<f64> = want[3]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for (i, (g, w)) in got.zip(&want).enumerate() {
        assert!((g - w).abs() < 1e-4, "{name}: number {i} is {g}, not {w}");
    }
}

#[test]
fn as_rough_js() {
    let all: Vec<serde_json::Value> = serde_json::from_str(include_str!("rough.json")).unwrap();
    let mut i = 0;
    while i < all.len() {
        let name = all[i][0].as_str().unwrap().to_string();
        let part: Vec<&str> = name.split('/').collect();
        if part[0] == "freehand" {
            let mut pts: Vec<P> = (0..40)
                .map(|i| {
                    let x = i as f64;
                    let up = if i > 25 { (x - 25.0) * -9.0 } else { 0.0 };
                    p(x * 4.0, (x / 4.0).sin() * 30.0 + up)
                })
                .collect();
            pts.extend([p(60.0, 40.0), p(20.0, 45.0), p(80.0, 42.0)]);
            let mut pressures = Vec::new();
            match part[1] {
                "pen" => pressures = (0..pts.len()).map(|k| (k % 10) as f64 / 10.0).collect(),
                "dot" => pts = vec![p(5.0, 5.0)],
                "two" => pts = vec![p(0.0, 0.0), p(50.0, 9.0)],
                _ => {}
            }
            let got = freehand::outline(&pts, &pressures, 8.5, part[1] != "open");
            assert_eq!(got.len() as u64, all[i][2].as_u64().unwrap(), "{name}");
            numbers(&name, got, &all[i]);
            i += 1;
            continue;
        }
        let roughness: f64 = part[2].parse().unwrap();
        let o = rough::Options {
            seed: part[3].parse().unwrap(),
            roughness,
            gap: 8.0,
            curve_fitting: if part[0] == "ellipse" { 1.0 } else { 0.95 },
            single: part[0] == "single",
            keep_vertices: part[0] == "path" || (roughness < 2.0 && part[1] != "none"),
            fill: match part[1] {
                "hachure" => Some(rough::FillStyle::Hachure),
                "cross-hatch" => Some(rough::FillStyle::CrossHatch),
                "zigzag" => Some(rough::FillStyle::Zigzag),
                "solid" => Some(rough::FillStyle::Solid),
                _ => None,
            },
            ..rough::Options::default()
        };
        let bent = [p(0.0, 0.0), p(300.0, 20.0), p(310.0, 600.0)];
        let d = match part[0] {
            "polygon" => rough::polygon(
                &[p(0.0, 0.0), p(200.0, 0.0), p(200.0, 100.0), p(0.0, 100.0)],
                &o,
            ),
            "ellipse" => rough::ellipse(p(60.0, 40.0), 120.0, 80.0, &o),
            "path" => {
                let mut path = Path::new();
                path.m(32.0, 0.0)
                    .l(168.0, 0.0)
                    .q(200.0, 0.0, 200.0, 32.0)
                    .l(200.0, 68.0)
                    .q(200.0, 100.0, 168.0, 100.0)
                    .l(32.0, 100.0)
                    .q(0.0, 100.0, 0.0, 68.0)
                    .l(0.0, 32.0)
                    .q(0.0, 0.0, 32.0, 0.0);
                rough::path(&path, &o)
            }
            "curve" => rough::curve(
                &[p(0.0, 0.0), p(40.0, 90.0), p(120.0, -30.0), p(2.0, 3.0)],
                &o,
            ),
            _ => rough::linear_path(&bent, &o),
        };
        for (kind, path) in [
            ("fillPath", d.solid.as_ref()),
            ("fillSketch", d.hatch.as_ref()),
            ("path", Some(&d.outline)),
        ] {
            if let Some(path) = path {
                check(&name, kind, path, &all[i]);
                i += 1;
            }
        }
    }
}

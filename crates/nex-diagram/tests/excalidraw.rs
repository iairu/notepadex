use nex_diagram::excalidraw::{Scene, EMPTY};
use nex_diagram::geom::*;
use nex_diagram::model::*;
use nex_diagram::text::Rough;
use std::sync::Arc;

fn read(s: &str) -> Scene {
    Scene::parse(s, Arc::new(Rough)).unwrap()
}

fn shape(s: &mut Scene, kind: &str, b: R) -> Id {
    s.add(New::Shape(kind.into(), b)).unwrap()
}

#[test]
fn an_unchanged_file_stays_as_it_is() {
    let file = include_str!("sample.excalidraw");
    let mut s = read(file);
    assert_eq!(s.write(1.0), file);
    assert_eq!(read(EMPTY).write(1.0), EMPTY);
    // written on one line, with fields nobody knows
    let one = r##"{"type":"excalidraw","version":2,"mine":{"a":[1]},"elements":[{"id":"a","type":"rectangle","x":1,"y":2,"width":30,"height":40,"custom":{"z":1,"b":[[1,2]]}}],"appState":{}}"##;
    let mut s = read(one);
    assert_eq!(s.write(1.0), one);
    s.translate(&["a".into()], p(10.0, 0.0));
    let out = s.write(5.0);
    assert!(out.starts_with(r#"{"type":"excalidraw","version":2,"mine":{"a":[1]},"elements":[{"id":"a","type":"rectangle","x":11,"y":2,"#), "{out}");
    assert!(out.contains(r#""custom":{"z":1,"b":[[1,2]]}"#));
    assert!(out.contains(r#""updated":5"#));
    // and again, from what it wrote itself
    s.translate(&["a".into()], p(1.0, 0.0));
    assert!(s.write(6.0).contains(r#""x":12,"#));
}

#[test]
fn lines_end_as_in_the_file() {
    let unix = include_str!("sample.excalidraw").replace("\r\n", "\n");
    let windows = unix.replace('\n', "\r\n");
    assert_eq!(read(&windows).write(1.0), windows);
    for text in [unix, windows] {
        let mut s = read(&text);
        let id = s.shapes()[0].id.clone();
        s.set_prop(&[id], "opacity", Value::Num(50.0));
        shape(&mut s, "ellipse", r(0.0, 0.0, 10.0, 10.0));
        // the second time from what it wrote itself
        for _ in 0..2 {
            let out = s.write(1.0);
            let ends = out.matches('\n').count();
            assert!(ends > text.matches('\n').count());
            let crlf = if text.contains('\r') { ends } else { 0 };
            assert_eq!(out.matches("\r\n").count(), crlf);
        }
    }
}

#[test]
fn only_the_changed_shape_is_written_anew() {
    let file = include_str!("sample.excalidraw");
    let mut s = read(file);
    let id = s.shapes()[0].id.clone();
    s.set_prop(&[id], "opacity", Value::Num(50.0));
    let out = s.write(1800000000000.0);
    let before: Vec<&str> = file.lines().collect();
    let after: Vec<&str> = out.lines().collect();
    assert_eq!(before.len(), after.len());
    let changed: Vec<&str> = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a != b)
        .map(|(_, b)| b.trim().split(':').next().unwrap())
        .collect();
    // the shape and its label
    let one = [
        "\"opacity\"",
        "\"version\"",
        "\"versionNonce\"",
        "\"updated\"",
    ];
    assert_eq!(changed, [one, one].concat());
}

#[test]
fn arrows_follow_their_shapes() {
    let mut s = read("");
    let a = shape(&mut s, "rectangle", r(0.0, 0.0, 100.0, 60.0));
    let b = shape(&mut s, "ellipse", r(300.0, 0.0, 100.0, 60.0));
    let l = s
        .add(New::Line(
            "arrow".into(),
            vec![p(105.0, 30.0), p(295.0, 30.0)],
        ))
        .unwrap();
    s.attach(&l, End::Start, Some((&a, p(105.0, 30.0))));
    s.attach(&l, End::Finish, Some((&b, p(295.0, 30.0))));
    let ends = |s: &Scene| {
        let v = &s.shape(&l).unwrap().points;
        (v[0], v[v.len() - 1])
    };
    let (f, t) = ends(&s);
    assert!(
        (f.x - 105.0).abs() < 0.5 && (t.x - 295.0).abs() < 0.5,
        "{f:?} {t:?}"
    );
    assert_eq!(s.attached(&l, End::Finish), Some(b.clone()));
    s.translate(std::slice::from_ref(&b), p(0.0, 400.0));
    let (f, t) = ends(&s);
    // out of the bottom of the one, into the top of the other
    assert!(f.y > 60.0 && f.y < 70.0, "{f:?}");
    assert!(t.y < 412.0 && t.y > 380.0, "{t:?}");
    // both together: nothing changes but the place
    let n = s.shape(&l).unwrap().rev;
    s.translate(&[a.clone(), b.clone(), l.clone()], p(5.0, 5.0));
    assert_eq!(s.shape(&l).unwrap().rev, n);
    // the file has it too
    let again = read(&s.write(1.0));
    assert_eq!(again.shape(&l).unwrap().points, s.shape(&l).unwrap().points);
    // without its shape an arrow stays where it is
    s.remove(&[b]);
    assert_eq!(s.attached(&l, End::Finish), None);
    assert!(s.shape(&l).is_some());
}

#[test]
fn elbow_arrows_keep_right_angles() {
    let mut s = read("");
    let a = shape(&mut s, "rectangle", r(0.0, 0.0, 100.0, 60.0));
    let b = shape(&mut s, "rectangle", r(300.0, 200.0, 100.0, 60.0));
    s.set_prop(&[], "arrow", Value::Text("elbow".into()));
    let l = s
        .add(New::Line(
            "arrow".into(),
            vec![p(105.0, 30.0), p(295.0, 230.0)],
        ))
        .unwrap();
    s.attach(&l, End::Start, Some((&a, p(105.0, 30.0))));
    s.attach(&l, End::Finish, Some((&b, p(295.0, 230.0))));
    for by in [p(0.0, 0.0), p(-500.0, 0.0), p(200.0, -500.0), p(0.0, 700.0)] {
        s.translate(std::slice::from_ref(&b), by);
        let v = &s.shape(&l).unwrap().points;
        assert!(v.len() >= 2);
        for w in v.windows(2) {
            assert!(
                (w[0].x - w[1].x).abs() < 0.2 || (w[0].y - w[1].y).abs() < 0.2,
                "{v:?}"
            );
        }
    }
}

#[test]
fn labels_wrap_and_make_room() {
    let mut s = read("");
    let a = shape(&mut s, "rectangle", r(0.0, 0.0, 100.0, 30.0));
    s.set_text(&a, "a few words that do not fit on one line");
    assert_eq!(s.words(&a), "a few words that do not fit on one line");
    assert_eq!(s.shapes().len(), 2);
    let label = s.shapes()[1].id.clone();
    assert_eq!(s.owner(&label), a);
    let b = s.shape(&a).unwrap().rect;
    assert!(b.h > 100.0, "{b:?}");
    assert!(b.holds(&s.shape(&label).unwrap().rect));
    // it moves, and goes, with its shape
    s.translate(std::slice::from_ref(&a), p(500.0, 0.0));
    assert!(s.shape(&label).unwrap().rect.x > 500.0);
    s.set_text(&a, "");
    assert_eq!(s.shapes().len(), 1);
    s.set_text(&a, "x");
    s.remove(&[a]);
    assert_eq!(s.shapes().len(), 0);
}

#[test]
fn copies_are_new_shapes() {
    let mut s = read("");
    let a = shape(&mut s, "rectangle", r(0.0, 0.0, 100.0, 60.0));
    let b = shape(&mut s, "diamond", r(200.0, 0.0, 100.0, 60.0));
    s.set_text(&a, "x");
    let l = s
        .add(New::Line(
            "arrow".into(),
            vec![p(105.0, 30.0), p(195.0, 30.0)],
        ))
        .unwrap();
    s.attach(&l, End::Start, Some((&a, p(105.0, 30.0))));
    s.attach(&l, End::Finish, Some((&b, p(195.0, 30.0))));
    s.group(&[a.clone(), b.clone(), l.clone()]);
    assert_eq!(s.group_of(&b).len(), 3);
    let copied = s.copy(&s.group_of(&a));
    let new = s.paste(&copied, Some(p(1000.0, 1000.0))).unwrap();
    assert_eq!(new.len(), 3);
    assert_eq!(s.shapes().len(), 8);
    assert!(s.grouped(&new));
    // the copy of the arrow is tied to the copies
    let l2 = new
        .iter()
        .find(|i| s.shape(i).unwrap().kind == Kind::Line)
        .unwrap();
    let t = s.attached(l2, End::Start).unwrap();
    assert!(new.contains(&t) && t != a);
    assert_eq!(s.group_of(&new[0]).len(), 3);
    s.ungroup(&new);
    assert!(!s.grouped(&new));
    assert!(s.paste("just text", None).is_none());
}

#[test]
fn order_and_locks() {
    let mut s = read("");
    let ids: Vec<Id> = (0..4)
        .map(|i| shape(&mut s, "rectangle", r(i as f64 * 10.0, 0.0, 50.0, 50.0)))
        .collect();
    let at = |s: &Scene| -> Vec<usize> {
        s.shapes()
            .iter()
            .map(|x| ids.iter().position(|i| *i == x.id).unwrap())
            .collect()
    };
    s.order(&[ids[0].clone()], Order::Front);
    assert_eq!(at(&s), [1, 2, 3, 0]);
    s.order(&[ids[0].clone()], Order::Backward);
    assert_eq!(at(&s), [1, 2, 0, 3]);
    s.order(&[ids[1].clone(), ids[2].clone()], Order::Forward);
    assert_eq!(at(&s), [0, 1, 2, 3]);
    s.order(&[ids[3].clone()], Order::Back);
    assert_eq!(at(&s), [3, 0, 1, 2]);
    s.lock(&[ids[2].clone()], true);
    assert!(s.shape(&ids[2]).unwrap().locked);
    let again = read(&s.write(1.0));
    assert!(again.shape(&ids[2]).unwrap().locked);
}

#[test]
fn frames_carry_what_is_in_them() {
    let mut s = read("");
    let a = shape(&mut s, "rectangle", r(20.0, 20.0, 50.0, 50.0));
    let f = shape(&mut s, "frame", r(0.0, 0.0, 200.0, 200.0));
    let b = shape(&mut s, "ellipse", r(100.0, 100.0, 50.0, 50.0));
    s.set_text(&f, "Inbox");
    s.translate(std::slice::from_ref(&f), p(100.0, 0.0));
    assert_eq!(s.shape(&a).unwrap().rect.x, 120.0);
    assert_eq!(s.shape(&b).unwrap().rect.x, 200.0);
    assert_eq!(s.shape(&b).unwrap().clip.unwrap().x, 100.0);
    assert!(s.write(1.0).contains("\"name\": \"Inbox\""));
}

#[test]
fn damaged_files_only_fail() {
    for bad in [
        "{}",
        "[]",
        "{\"type\":\"other\",\"elements\":[]}",
        "{\"elements\":",
        "x",
    ] {
        assert!(Scene::parse(bad, Arc::new(Rough)).is_err(), "{bad}");
    }
    // odd values draw something or nothing
    let mut s = read(
        r#"{"elements":[1,null,{"type":"arrow","id":"a"},{"type":"arrow","id":"a","points":[[1,2]]},
        {"type":"rectangle","width":-5,"height":1e300,"x":null},{"type":"freedraw","points":[]},{"type":"new"},
        {"type":"ellipse","id":"e","width":0,"height":0,"backgroundColor":"red","fillStyle":"hachure"},
        {"type":"image","fileId":"no"},{"type":"text","containerId":"gone","fontSize":-1},
        {"type":"line","points":[[0,0],["x",1]],"startBinding":{"elementId":"e"},"boundElements":[{"id":"a","type":"arrow"}]}]}"#,
    );
    let ids: Vec<Id> = s.shapes().iter().map(|x| x.id.clone()).collect();
    for id in &ids {
        s.translate(std::slice::from_ref(id), p(1.0, 1.0));
        s.set_rect(id, r(0.0, 0.0, 10.0, 10.0), true);
        s.set_angle(id, 1.0);
        s.set_text(id, "t");
    }
    read(&s.write(1.0));
}

#[test]
fn dropped_into_a_frame() {
    let mut s = Scene::parse(
        nex_diagram::excalidraw::EMPTY,
        Arc::new(nex_diagram::text::Rough),
    )
    .unwrap();
    let frame = s
        .add(New::Shape("frame".into(), r(0.0, 0.0, 300.0, 300.0)))
        .unwrap();
    let a = s
        .add(New::Shape("rectangle".into(), r(500.0, 0.0, 50.0, 50.0)))
        .unwrap();
    s.translate(std::slice::from_ref(&a), p(-400.0, 50.0));
    s.dropped(std::slice::from_ref(&a));
    s.translate(&[frame], p(10.0, 0.0));
    assert_eq!(s.shape(&a).unwrap().rect.x, 110.0);
    s.translate(std::slice::from_ref(&a), p(400.0, 0.0));
    s.dropped(std::slice::from_ref(&a));
    assert!(s.shape(&a).unwrap().clip.is_none());
}

/// Every part goes along or down, and the fixed ones are as the file says.
fn right_angles(s: &mut Scene, id: &Id) -> usize {
    let v = s.shape(id).unwrap().points.clone();
    for w in v.windows(2) {
        assert!(
            (w[0].x - w[1].x).abs() < 0.01 || (w[0].y - w[1].y).abs() < 0.01,
            "{v:?}"
        );
    }
    let file: serde_json::Value = serde_json::from_str(&s.write(0.0)).unwrap();
    let e = file["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == **id)
        .unwrap()
        .clone();
    let fixed = e["fixedSegments"].as_array().cloned().unwrap_or_default();
    for f in &fixed {
        let k = f["index"].as_u64().unwrap() as usize;
        assert!(k > 1 && k + 1 < v.len(), "{fixed:?} {v:?}");
        assert_eq!(f["start"], e["points"][k - 1]);
        assert_eq!(f["end"], e["points"][k]);
    }
    fixed.len()
}

#[test]
fn parts_of_elbow_arrows_move() {
    let mut s = read("");
    let a = shape(&mut s, "rectangle", r(0.0, 0.0, 100.0, 60.0));
    let b = shape(&mut s, "rectangle", r(300.0, 200.0, 100.0, 60.0));
    s.set_prop(&[], "arrow", Value::Text("elbow".into()));
    let ends = vec![p(105.0, 30.0), p(295.0, 230.0)];
    let l = s.add(New::Line("arrow".into(), ends)).unwrap();
    s.attach(&l, End::Start, Some((&a, p(105.0, 30.0))));
    s.attach(&l, End::Finish, Some((&b, p(295.0, 230.0))));
    let auto = s.shape(&l).unwrap().points.clone();
    assert_eq!((auto.len(), right_angles(&mut s, &l)), (4, 0), "{auto:?}");
    // the middle part to the right
    let drag = |s: &mut Scene, k: usize, to: P| {
        let mut part = s.hold_part(&l, k).unwrap();
        let k = part.k;
        let (a, b) = (part.points[k - 1], part.points[k]);
        for i in [k - 1, k] {
            if (a.x - b.x).abs() < (a.y - b.y).abs() {
                part.points[i].x = to.x;
            } else {
                part.points[i].y = to.y;
            }
        }
        s.set_part(&l, &part);
        s.settle(&l);
    };
    drag(&mut s, 2, p(250.0, 0.0));
    assert_eq!(right_angles(&mut s, &l), 1);
    assert_eq!(s.shape(&l).unwrap().points[1], p(250.0, 30.0));
    // it stays there when the shapes move, whatever side they are on
    for by in [
        p(0.0, 100.0),
        p(100.0, -400.0),
        p(-600.0, 300.0),
        p(500.0, 0.0),
    ] {
        s.translate(std::slice::from_ref(&b), by);
        assert_eq!(right_angles(&mut s, &l), 1);
        let v = &s.shape(&l).unwrap().points;
        assert!(
            v.windows(2).any(|w| w[0].x == 250.0 && w[1].x == 250.0),
            "{v:?}"
        );
        assert_eq!(v[0], p(105.0, 30.0));
    }
    // back where it was, it can be read again and has its way
    assert_eq!(s.shape(&l).unwrap().points.len(), 4);
    let mut s2 = read(&s.write(0.0));
    assert_eq!(right_angles(&mut s2, &l), 1);
    // the first part: out of the shape, then up and along
    drag(&mut s, 1, p(0.0, -40.0));
    assert_eq!(right_angles(&mut s, &l), 2);
    let v = s.shape(&l).unwrap().points.clone();
    assert_eq!(
        (v[0], v[1], v[2]),
        (p(105.0, 30.0), p(145.0, 30.0), p(145.0, -40.0))
    );
    // the last one too
    drag(&mut s, v.len() - 1, p(0.0, 300.0));
    assert_eq!(right_angles(&mut s, &l), 3);
    assert!(s.straighten(&l) && !s.straighten(&l));
    assert_eq!(right_angles(&mut s, &l), 0);
    // in line with its neighbour it is no part of its own
    drag(&mut s, 2, p(105.0, 0.0));
    right_angles(&mut s, &l);
    // with free ends the first part moves as a whole
    let free = vec![p(0.0, 500.0), p(200.0, 600.0)];
    let l = s.add(New::Line("arrow".into(), free)).unwrap();
    let part = s.hold_part(&l, 1).unwrap();
    s.set_part(&l, &part);
    s.settle(&l);
    assert_eq!(right_angles(&mut s, &l), 0);
    let mut part = s.hold_part(&l, 1).unwrap();
    for i in [part.k - 1, part.k] {
        part.points[i] = part.points[i] + p(-30.0, -30.0);
    }
    part.points[part.k - 1].x = 0.0;
    part.points[part.k] = s.shape(&l).unwrap().points[1] + p(0.0, -30.0);
    s.set_part(&l, &part);
    s.settle(&l);
    let v = s.shape(&l).unwrap().points.clone();
    assert_eq!((v[0], v[1]), (p(0.0, 500.0), p(0.0, 470.0)), "{v:?}");
    // an end that is dragged leaves it there
    s.set_points(&l, vec![p(-50.0, 550.0), p(200.0, 600.0)]);
    let v = &s.shape(&l).unwrap().points;
    assert_eq!((v[0], v[1]), (p(-50.0, 550.0), p(-50.0, 470.0)), "{v:?}");
    assert_eq!(right_angles(&mut s, &l), 1);
}

/// Found by the damaged files (crates/nex-damaged): it took all the memory.
#[test]
fn a_gigantic_ellipse_is_drawn() {
    let o = nex_diagram::rough::Options {
        fill: Some(nex_diagram::rough::FillStyle::Zigzag),
        ..Default::default()
    };
    for size in [1e19, 1e300] {
        nex_diagram::rough::ellipse(Default::default(), 160.0, size, &o);
    }
}

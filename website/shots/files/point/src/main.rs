use std::fmt;

struct Point {
    x: i32,
    y: i32,
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {})", self.x, self.y)
    }
}

mod geometry {
    use super::Point;

    pub fn distance(a: &Point, b: &Point) -> f64 {
        let dx = f64::from(a.x - b.x);
        let dy = f64::from(a.y - b.y);
        dx.hypot(dy)
    }
}

fn add(a: i32, b: i32) -> i32 {
    a + b
}

fn main() {
    let p = Point { x: 1, y: 2 };
    let q = Point { x: add(p.x, 3), y: add(p.y, 4) };
    let d = geometry::distance(&p, &q);
    println!("{p} and {q} are {d:.1} apart");
}

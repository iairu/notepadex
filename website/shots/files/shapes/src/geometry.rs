//! Points and the shapes made of them.

use std::fmt;

/// A place on the page, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const ORIGIN: Point = Point { x: 0.0, y: 0.0 };

    pub fn distance(self, other: Point) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    pub fn moved(self, by: Point) -> Point {
        Point { x: self.x + by.x, y: self.y + by.y }
    }
}

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({:.1}, {:.1})", self.x, self.y)
    }
}

/// A closed shape: its corners, in order.
#[derive(Clone, Debug, Default)]
pub struct Polygon {
    pub corners: Vec<Point>,
}

impl Polygon {
    pub fn rectangle(width: f64, height: f64) -> Polygon {
        let corners = vec![
            Point::ORIGIN,
            Point { x: width, y: 0.0 },
            Point { x: width, y: height },
            Point { x: 0.0, y: height },
        ];
        Polygon { corners }
    }

    /// Each side as its two ends.
    fn sides(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let next = self.corners.iter().cycle().skip(1);
        self.corners.iter().copied().zip(next.copied())
    }

    pub fn perimeter(&self) -> f64 {
        self.sides().map(|(a, b)| a.distance(b)).sum()
    }

    pub fn area(&self) -> f64 {
        let twice: f64 = self.sides().map(|(a, b)| a.x * b.y - b.x * a.y).sum();
        twice.abs() / 2.0
    }
}

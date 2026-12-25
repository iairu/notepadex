/// Everything at the same distance from a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub center: Point,
    pub radius: f64,
}

impl Circle {
    pub fn area(self) -> f64 {
        std::f64::consts::PI * self.radius.powi(2)
    }

    pub fn contains(self, point: Point) -> bool {
        self.center.distance(point) <= self.radius
    }
}


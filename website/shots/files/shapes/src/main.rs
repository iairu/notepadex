mod geometry;

use geometry::{Point, Polygon};

fn describe(name: &str, shape: &Polygon) -> String {
    let area = shape.area();
    let perimeter = shape.perimeter();
    format!("{name}: {area:.1} mm², {perimeter:.1} mm around")
}

fn main() {
    let sheet = Polygon::rectangle(210.0, 297.0);
    let card = Polygon::rectangle(85.6, 54.0);
    for (name, shape) in [("A4 sheet", &sheet), ("Bank card", &card)] {
        println!("{}", describe(name, shape));
    }
    let corner = Point::ORIGIN.moved(Point { x: 3.0, y: 4.0 });
    println!("The corner {corner} is {} mm away", corner.distance(Point::ORIGIN));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_of_a_rectangle() {
        assert_eq!(Polygon::rectangle(4.0, 5.0).area(), 20.0);
    }

    #[test]
    fn perimeter_of_a_rectangle() {
        assert_eq!(Polygon::rectangle(4.0, 5.0).perimeter(), 18.0);
    }

    #[test]
    fn distance_of_two_points() {
        let far = Point { x: 3.0, y: 4.0 };
        assert_eq!(far.distance(Point::ORIGIN), 5.0);
    }
}

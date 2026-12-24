"""An older version of geometry.rs, for the comparison."""
import sys

text = open(sys.argv[1]).read()
for new, old in [
    ("A place on the page, in mm.", "A place on the page."),
    ("(self.x - other.x).hypot(self.y - other.y)", "((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()"),
    ("""    pub fn moved(self, by: Point) -> Point {
        Point { x: self.x + by.x, y: self.y + by.y }
    }
""", ""),
    ('"({:.1}, {:.1})"', '"({}, {})"'),
    ("#[derive(Clone, Debug, Default)]", "#[derive(Clone, Debug)]"),
]:
    assert new in text, new
    text = text.replace(new, old)
open(sys.argv[2], "w").write(text)

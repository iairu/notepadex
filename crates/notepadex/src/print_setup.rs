//! How a document is printed, beyond Preferences > Print: what the Print
//! window (crate::print_ui) offers, kept from one time to the next; and which
//! pages go where on the sheets ([`arrange`]).

use crate::print::{PageRanges, Paper, Sheet, MM};
use serde::{Deserialize, Serialize};

/// Which pages of those asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Parity {
    #[default]
    All,
    Odd,
    Even,
}

/// How a picture or a page of a PDF is fitted on the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Fit {
    /// Made smaller when it does not fit.
    #[default]
    Shrink,
    /// As large as the paper lets it be.
    Fit,
    /// Its own size.
    Actual,
}

/// Whether the printer prints on both sides of the paper (macOS and Linux;
/// Windows and the browsers ask for it themselves).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Duplex {
    /// As the printer is set.
    #[default]
    Printer,
    Off,
    Long,
    Short,
}

/// The font of formatted text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextFont {
    #[default]
    Sans,
    Serif,
    /// The editor's.
    Editor,
}

/// The kind of PDF that is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Standard {
    #[default]
    Pdf17,
    Pdf14,
    Pdf20,
    /// PDF/A-2b, for archives.
    A2b,
    /// PDF/A-3b.
    A3b,
}

impl Standard {
    pub const ALL: [(Standard, &'static str); 5] = [
        (Standard::Pdf17, "PDF 1.7"),
        (Standard::Pdf20, "PDF 2.0"),
        (Standard::Pdf14, "PDF 1.4 (older readers)"),
        (Standard::A2b, "PDF/A-2b (archives)"),
        (Standard::A3b, "PDF/A-3b (archives)"),
    ];

    pub fn archive(self) -> bool {
        matches!(self, Standard::A2b | Standard::A3b)
    }
}

/// The paper that was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum PaperChoice {
    /// That of the region; for a PDF, the size of its own pages.
    #[default]
    Automatic,
    Named(Paper),
    /// Width and height in millimetres.
    Custom(f32, f32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    // ----- what is printed -----
    /// Markdown as its preview shows it, not its source.
    pub markdown: bool,
    /// CSV as a table.
    pub tables: bool,
    /// Web pages as text with headings and pictures.
    pub web: bool,
    /// Notebooks with their formatted text and results.
    pub notebooks: bool,
    pub text_font: TextFont,
    /// A first page with the headings.
    pub contents: bool,
    /// A heading of the first level starts a page.
    pub break_at_headings: bool,
    /// The address of a link after its text.
    pub addresses: bool,
    pub pictures: bool,
    // ----- how it looks -----
    /// Percent.
    pub scale: u32,
    pub grey: bool,
    /// The header and the footer of Preferences > Print.
    pub margins_text: bool,
    /// The page's number in the footer, when that has nothing in its middle.
    pub page_numbers: bool,
    pub watermark: String,
    // ----- the sheets -----
    pub paper: PaperChoice,
    pub landscape: bool,
    pub per_sheet: u32,
    pub booklet: bool,
    /// A line around each page, when there are several on a sheet.
    pub frames: bool,
    pub parity: Parity,
    pub reverse: bool,
    pub duplex: Duplex,
    pub fit: Fit,
    /// Turned, when it fits the paper better so.
    pub turn: bool,
    /// The comments and form fields of a PDF.
    pub notes: bool,
    // ----- the PDF -----
    pub author: String,
    pub bookmarks: bool,
    pub links: bool,
    pub standard: Standard,
    pub compress: bool,
    pub open_after: bool,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            markdown: true,
            tables: true,
            web: false,
            notebooks: true,
            text_font: TextFont::Sans,
            contents: false,
            break_at_headings: false,
            addresses: false,
            pictures: true,
            scale: 100,
            grey: false,
            margins_text: true,
            page_numbers: false,
            watermark: String::new(),
            paper: PaperChoice::Automatic,
            landscape: false,
            per_sheet: 1,
            booklet: false,
            frames: true,
            parity: Parity::All,
            reverse: false,
            duplex: Duplex::Printer,
            fit: Fit::Shrink,
            turn: true,
            notes: true,
            author: String::new(),
            bookmarks: true,
            links: true,
            standard: Standard::Pdf17,
            compress: true,
            open_after: false,
        }
    }
}

/// The numbers of pages a sheet may have.
pub const PER_SHEET: [u32; 6] = [1, 2, 4, 6, 9, 16];

impl Setup {
    /// As config.xml keeps it; empty when nothing was changed.
    pub fn value(&self) -> String {
        if *self == Setup::default() {
            return String::new();
        }
        serde_json::to_string(self).unwrap_or_default()
    }

    /// What [`Setup::value`] wrote. What makes no sense in it is left out.
    pub fn read(text: &str) -> Setup {
        let mut s: Setup = serde_json::from_str(text).unwrap_or_default();
        s.scale = s.scale.clamp(25, 400);
        if !PER_SHEET.contains(&s.per_sheet) {
            s.per_sheet = 1;
        }
        if let PaperChoice::Custom(w, h) = s.paper {
            s.paper = custom(w, h);
        }
        s
    }

    /// Pages side by side on a sheet.
    pub fn each_sheet(&self) -> u32 {
        if self.booklet {
            2
        } else {
            self.per_sheet
        }
    }

    /// The paper's size in points, upright, or None for the document's own.
    pub fn paper_size(&self, region: Paper, own: bool) -> Option<(f32, f32)> {
        match self.paper {
            PaperChoice::Automatic if own => None,
            PaperChoice::Automatic => Some(region.points()),
            PaperChoice::Named(p) => Some(p.points()),
            PaperChoice::Custom(w, h) => Some((w * MM, h * MM)),
        }
    }

    /// The sheet that comes out of the printer, of paper `size`.
    pub fn sheet(&self, size: (f32, f32)) -> Sheet {
        // two pages lie side by side on a sheet that is turned
        let turned = self.landscape != matches!(self.each_sheet(), 2 | 6);
        let (w, h) = size;
        Sheet {
            size: if turned { (h, w) } else { (w, h) },
            unprintable: [5.0 * MM; 4],
        }
    }

    /// The page the text is laid out on for a `sheet`: with several on it,
    /// each has the paper's shape and is made smaller.
    pub fn page_on(&self, sheet: &Sheet) -> Sheet {
        if !matches!(self.each_sheet(), 2 | 6) {
            return *sheet;
        }
        let (w, h) = sheet.size;
        let [t, l, r, b] = sheet.unprintable;
        Sheet {
            size: (h, w),
            unprintable: [l, t, b, r],
        }
    }
}

/// A paper of the user's own size, within what a PDF can have.
pub fn custom(w: f32, h: f32) -> PaperChoice {
    let side = |v: f32| {
        if v.is_finite() {
            v.clamp(20.0, 5000.0)
        } else {
            210.0
        }
    };
    PaperChoice::Custom(side(w), side(h))
}

/// Where a page is on a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    pub page: usize,
    /// Its top left corner, in points from that of the sheet.
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Turned by a quarter, clockwise: (x, y) is the corner of the box it
    /// fills then.
    pub turned: bool,
}

/// A sheet and what is on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Laid {
    pub size: (f32, f32),
    pub cells: Vec<Cell>,
}

/// The pages of `count` that are printed, in their order.
pub fn chosen(count: usize, ranges: &PageRanges, setup: &Setup) -> Vec<usize> {
    let mut pages: Vec<usize> = (0..count)
        .filter(|i| ranges.contains(i + 1))
        .filter(|i| match setup.parity {
            Parity::All => true,
            Parity::Odd => i % 2 == 0,
            Parity::Even => i % 2 == 1,
        })
        .collect();
    if setup.reverse && !setup.booklet {
        pages.reverse();
    }
    pages
}

/// The columns and rows of `n` pages on a sheet of `size`.
fn grid(n: u32, size: (f32, f32)) -> (usize, usize) {
    let wide = size.0 > size.1;
    match n {
        2 if wide => (2, 1),
        2 => (1, 2),
        4 => (2, 2),
        6 if wide => (3, 2),
        6 => (2, 3),
        9 => (3, 3),
        16 => (4, 4),
        _ => (1, 1),
    }
}

/// Puts the pages `order`, whose sizes are `sizes`, on sheets. `sheet`: the
/// paper; None for sheets as large as the pages. `whole`: the pages are laid
/// out for the paper, margins included, and fill it.
pub fn arrange(
    order: &[usize],
    sizes: &dyn Fn(usize) -> (f32, f32),
    sheet: Option<&Sheet>,
    setup: &Setup,
    whole: bool,
) -> Vec<Laid> {
    let n = setup.each_sheet();
    let Some(sheet) = sheet else {
        let own = |p: usize| {
            let (w, h) = sizes(p);
            let turned = setup.landscape && h > w;
            Laid {
                size: if turned { (h, w) } else { (w, h) },
                cells: vec![Cell {
                    page: p,
                    x: 0.0,
                    y: 0.0,
                    scale: 1.0,
                    turned,
                }],
            }
        };
        if n == 1 {
            return order.iter().map(|p| own(*p)).collect();
        }
        // several on a sheet of the size of the first of them
        let first = order.first().map_or(Paper::A4.points(), |p| sizes(*p));
        let turned = matches!(n, 2 | 6);
        let sheet = Sheet {
            size: if turned { (first.1, first.0) } else { first },
            unprintable: [0.0; 4],
        };
        return arrange(order, sizes, Some(&sheet), setup, whole);
    };
    let mut slots: Vec<Option<usize>> = order.iter().copied().map(Some).collect();
    if setup.booklet {
        // folded in the middle: the last page is beside the first
        slots.resize(slots.len().next_multiple_of(4), None);
        let last = slots.len();
        slots = (0..last / 2)
            .flat_map(|i| {
                let (outer, inner) = (slots[last - 1 - i], slots[i]);
                if i % 2 == 0 {
                    [outer, inner]
                } else {
                    [inner, outer]
                }
            })
            .collect();
    }
    let (w, h) = sheet.size;
    let (columns, rows) = grid(n, sheet.size);
    let single = n == 1;
    let [top, left, right, bottom] = if single && whole {
        [0.0; 4]
    } else {
        sheet.unprintable
    };
    let (room_w, room_h) = (w - left - right, h - top - bottom);
    let gap = if single { 0.0 } else { 6.0 };
    let box_w = (room_w - gap * (columns - 1) as f32) / columns as f32;
    let box_h = (room_h - gap * (rows - 1) as f32) / rows as f32;
    slots
        .chunks(columns * rows)
        .map(|on_it| Laid {
            size: sheet.size,
            cells: on_it
                .iter()
                .enumerate()
                .filter_map(|(k, page)| {
                    let page = (*page)?;
                    let (pw, ph) = sizes(page);
                    let (pw, ph) = (pw.max(1.0), ph.max(1.0));
                    let fits = |w: f32, h: f32| (box_w / w).min(box_h / h);
                    // (what is small enough stays upright)
                    let gain = |w, h| match setup.fit {
                        Fit::Shrink | Fit::Actual if single => fits(w, h).min(1.0),
                        _ => fits(w, h),
                    };
                    let turned = !whole && setup.turn && gain(ph, pw) > gain(pw, ph) * 1.01;
                    let (pw, ph) = if turned { (ph, pw) } else { (pw, ph) };
                    let fit = fits(pw, ph).max(0.001);
                    let asked = setup.scale as f32 / 100.0;
                    let scale = match setup.fit {
                        _ if !single => fit,
                        _ if whole => 1.0,
                        Fit::Shrink => fit.min(1.0) * asked,
                        Fit::Fit => fit * asked,
                        Fit::Actual => asked,
                    };
                    let (column, row) = (k % columns, k / columns);
                    Some(Cell {
                        page,
                        x: left + column as f32 * (box_w + gap) + (box_w - pw * scale) / 2.0,
                        y: top + row as f32 * (box_h + gap) + (box_h - ph * scale) / 2.0,
                        scale,
                        turned,
                    })
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: fn(usize) -> (f32, f32) = |_| (595.0, 842.0);

    fn pages(laid: &[Laid]) -> Vec<Vec<usize>> {
        laid.iter()
            .map(|l| l.cells.iter().map(|c| c.page + 1).collect())
            .collect()
    }

    #[test]
    fn kept_and_read_again() {
        let mut s = Setup::default();
        assert_eq!(s.value(), "");
        assert_eq!(Setup::read(""), s);
        s.per_sheet = 4;
        s.paper = custom(100.0, 1e9);
        s.watermark = "Draft \"1\"".into();
        assert_eq!(s.paper, PaperChoice::Custom(100.0, 5000.0));
        assert_eq!(Setup::read(&s.value()), s);
        // written by hand
        let odd = Setup::read("{\"scale\": 9000, \"per_sheet\": 7, \"new\": 1}");
        assert_eq!((odd.scale, odd.per_sheet), (400, 1));
    }

    #[test]
    fn which_pages() {
        let mut s = Setup::default();
        let all = PageRanges::default();
        s.parity = Parity::Odd;
        assert_eq!(chosen(5, &all, &s), [0, 2, 4]);
        s.reverse = true;
        assert_eq!(chosen(5, &all, &s), [4, 2, 0]);
        s.parity = Parity::Even;
        let some = PageRanges::parse("2-3, 5-").unwrap();
        assert_eq!(chosen(6, &some, &s), [5, 1]);
    }

    #[test]
    fn several_on_a_sheet() {
        let mut s = Setup::default();
        s.per_sheet = 2;
        let sheet = s.sheet((595.0, 842.0));
        assert_eq!(sheet.size, (842.0, 595.0));
        assert_eq!(s.page_on(&sheet).size, (595.0, 842.0));
        let laid = arrange(&[0, 1, 2], &A4, Some(&sheet), &s, true);
        assert_eq!(pages(&laid), [vec![1, 2], vec![3]]);
        for c in laid.iter().flat_map(|l| &l.cells) {
            assert!(c.scale < 0.72 && !c.turned);
            assert!(c.x >= 14.0 && c.x + 595.0 * c.scale <= 842.0 - 14.0);
            assert!(c.y >= 14.0 && c.y + 842.0 * c.scale <= 595.0 - 14.0);
        }
        s.per_sheet = 4;
        let laid = arrange(&[0, 1, 2, 3, 4], &A4, Some(&s.sheet(A4(0))), &s, true);
        assert_eq!(pages(&laid), [vec![1, 2, 3, 4], vec![5]]);
    }

    #[test]
    fn a_booklet() {
        let s = Setup {
            booklet: true,
            ..Setup::default()
        };
        let sheet = s.sheet(A4(0));
        let laid = arrange(&[0, 1, 2, 3, 4, 5], &A4, Some(&sheet), &s, true);
        // eight places, two of them empty: 8|1, 2|7, 6|3, 4|5
        assert_eq!(pages(&laid), [vec![1], vec![2], vec![6, 3], vec![4, 5]]);
        assert!(laid[0].cells[0].x > 400.0);
        assert!(laid[1].cells[0].x < 100.0);
    }

    #[test]
    fn pages_of_other_sizes() {
        let s = Setup::default();
        // as they are
        let laid = arrange(&[0], &|_| (300.0, 200.0), None, &s, false);
        assert_eq!(laid[0].size, (300.0, 200.0));
        // a wide page is turned on upright paper, and made smaller
        let sheet = s.sheet(A4(0));
        let laid = arrange(&[0], &|_| (1000.0, 500.0), Some(&sheet), &s, false);
        let c = laid[0].cells[0];
        assert!(c.turned && c.scale < 1.0);
        // a small one stays, unless it is to fit
        let small: fn(usize) -> (f32, f32) = |_| (100.0, 150.0);
        let at = |s: &Setup| arrange(&[0], &small, Some(&sheet), s, false)[0].cells[0].scale;
        assert_eq!(at(&s), 1.0);
        let fit = Setup { fit: Fit::Fit, ..s };
        assert!(at(&fit) > 5.0);
    }
}

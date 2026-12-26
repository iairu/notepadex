//! The fonts installed on the computer: their names and kinds (serif,
//! sans serif, monospaced...), and pictures of text drawn in them, for the
//! lists that choose a font ([`crate::font_picker`]).
//!
//! All of it happens on background threads: there can be thousands of
//! fonts, and a list is on the screen at once with what is known so far.
//! Each time a list opens, [`refresh`] looks for fonts installed or removed
//! since. Nothing that waits here blocks a frame.

/// What a font is for, as the filters of the list group them. A
/// monospaced font counts as that only, whatever its serifs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Sans,
    Serif,
    Mono,
    /// Handwriting and script.
    Hand,
    /// Decorative and display.
    Display,
    /// No letters: icons, dingbats, emoji.
    Symbols,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Sans,
        Kind::Serif,
        Kind::Mono,
        Kind::Hand,
        Kind::Display,
        Kind::Symbols,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Sans => "Sans Serif",
            Kind::Serif => "Serif",
            Kind::Mono => "Monospace",
            Kind::Hand => "Handwriting",
            Kind::Display => "Decorative",
            Kind::Symbols => "Symbols",
        }
    }
}

/// An installed font family.
#[derive(Debug, Clone, PartialEq)]
pub struct Family {
    pub name: String,
    /// None while its file has not been read yet, or cannot be (when the
    /// list is [`List::sorted_out`]).
    pub kind: Option<Kind>,
}

/// The families, sorted by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct List {
    pub families: Vec<Family>,
    /// Every family's kind is known, as far as it can be.
    pub sorted_out: bool,
}

impl List {
    pub fn get(&self, name: &str) -> Option<&Family> {
        let key = name.to_lowercase();
        self.families
            .binary_search_by(|f| f.name.to_lowercase().cmp(&key))
            .ok()
            .map(|i| &self.families[i])
    }
}

/// A line of a picture: its text and size, in points of the screen.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Line {
    pub text: String,
    pub size: u32,
}

/// A picture of text in a font, white on nothing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub family: String,
    pub lines: Vec<Line>,
    /// Points of the screen.
    pub width: u32,
    pub height: u32,
    /// Pixels a point, in hundredths.
    pub scale: u32,
}

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{list, picture, refresh};

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::{Family, Kind, List, Wanted};
    use resvg::usvg;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc, Mutex, OnceLock};

    static LIST: Mutex<Option<Arc<List>>> = Mutex::new(None);
    /// The fonts are being looked for.
    static LOOKING: AtomicBool = AtomicBool::new(false);
    /// How often a list with other fonts was found.
    static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// The installed families; None until they are known. The first call
    /// starts looking.
    pub fn list(ctx: Option<&egui::Context>) -> Option<Arc<List>> {
        let known = LIST.lock().unwrap().clone();
        if known.is_none() {
            refresh(ctx);
        }
        known
    }

    /// Looks for the installed fonts again, in the background. What was
    /// known stays until then.
    pub fn refresh(ctx: Option<&egui::Context>) {
        if LOOKING.swap(true, Ordering::AcqRel) {
            return;
        }
        let wake = ctx.map(|c| (c.clone(), c.viewport_id()));
        let started = std::thread::Builder::new()
            .name("fonts".into())
            .spawn(move || {
                nex_core::panics::quietly(|| look(&|| repaint(&wake)));
                LOOKING.store(false, Ordering::Release);
            });
        if started.is_err() {
            LOOKING.store(false, Ordering::Release);
        }
    }

    type Wake = Option<(egui::Context, egui::ViewportId)>;

    fn repaint(wake: &Wake) {
        if let Some((ctx, window)) = wake {
            ctx.request_repaint_of(*window);
            // a dialog in a window of its own is drawn by the main one
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    fn collection() -> fontique::Collection {
        #[cfg(windows)]
        check_for_updates();
        fontique::Collection::new(fontique::CollectionOptions {
            shared: false,
            system_fonts: true,
        })
    }

    /// DirectWrite keeps its list of the system's fonts for the whole
    /// process: has it look for fonts installed since.
    #[cfg(windows)]
    fn check_for_updates() {
        use windows::Win32::Graphics::DirectWrite::{
            DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
        };
        // SAFETY: plain calls; the collection is let go of at once.
        unsafe {
            if let Ok(factory) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) {
                let mut fonts = None;
                let _ = factory.GetSystemFontCollection(&mut fonts, true);
            }
        }
    }

    fn publish(list: List, wake: &dyn Fn()) {
        *LIST.lock().unwrap() = Some(Arc::new(list));
        wake();
    }

    fn look(wake: &dyn Fn()) {
        let mut c = collection();
        let mut names: Vec<String> = c.family_names().map(String::from).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup_by_key(|n| n.to_lowercase());
        let before = LIST.lock().unwrap().clone().unwrap_or_default();
        let mut list = List {
            families: names
                .into_iter()
                .map(|name| Family {
                    kind: before.get(&name).and_then(|f| f.kind),
                    name,
                })
                .collect(),
            sorted_out: false,
        };
        let same = list.families.len() == before.families.len()
            && std::iter::zip(&list.families, &before.families).all(|(a, b)| a.name == b.name);
        if same && before.sorted_out {
            return;
        }
        CHANGES.fetch_add(1, Ordering::Relaxed);
        // the names at once, the kinds as soon as the files are read
        publish(list.clone(), wake);
        for f in list.families.iter_mut().filter(|f| f.kind.is_none()) {
            // (some damaged fonts make the reader fail)
            f.kind = nex_core::panics::quietly(|| kind_of(&mut c, &f.name)).flatten();
        }
        list.sorted_out = true;
        publish(list, wake);
    }

    fn kind_of(c: &mut fontique::Collection, family: &str) -> Option<Kind> {
        let info = c.family_by_name(family)?;
        let font = info.default_font()?;
        let blob = font.load(None)?;
        super::classify(blob.data(), font.index(), family)
    }

    /// What came of a picture.
    type Drawn = (Wanted, Option<egui::ColorImage>);

    struct Painter {
        ask: mpsc::Sender<(Wanted, Wake)>,
        done: Mutex<mpsc::Receiver<Drawn>>,
    }

    fn painter() -> &'static Painter {
        static PAINTER: OnceLock<Painter> = OnceLock::new();
        PAINTER.get_or_init(|| {
            let (ask, asked) = mpsc::channel::<(Wanted, Wake)>();
            let (tell, done) = mpsc::channel();
            let _ = std::thread::Builder::new()
                .name("font pictures".into())
                .spawn(move || paint_all(asked, tell));
            Painter {
                ask,
                done: Mutex::new(done),
            }
        })
    }

    fn paint_all(asked: mpsc::Receiver<(Wanted, Wake)>, tell: mpsc::Sender<Drawn>) {
        let mut fonts: Option<(u64, fontique::Collection)> = None;
        let mut waiting: Vec<(Wanted, Wake)> = Vec::new();
        loop {
            if waiting.is_empty() {
                match asked.recv() {
                    Ok(w) => waiting.push(w),
                    Err(_) => return,
                }
            }
            waiting.extend(asked.try_iter());
            // the last one asked for is on the screen; the first ones may
            // have been scrolled past
            let Some((wanted, wake)) = waiting.pop() else {
                continue;
            };
            let changes = CHANGES.load(Ordering::Relaxed);
            if fonts.as_ref().is_none_or(|(of, _)| *of != changes) {
                fonts = Some((changes, collection()));
            }
            let image = fonts
                .as_mut()
                .and_then(|(_, c)| nex_core::panics::quietly(|| paint(c, &wanted)).flatten());
            if tell.send((wanted, image)).is_err() {
                return;
            }
            repaint(&wake);
        }
    }

    /// The pictures kept: the lists show a few dozen at a time.
    const KEPT: usize = 400;

    #[derive(Clone)]
    enum Picture {
        Asked,
        /// The font has no such letters, or cannot be read.
        None,
        Ready(egui::TextureHandle),
    }

    #[derive(Clone, Default)]
    struct Pictures {
        /// With the pass each was last shown in.
        all: std::collections::HashMap<Wanted, (Picture, u64)>,
        changes: u64,
        seen: crate::textures::Seen,
    }

    /// The picture `wanted`: `Err(true)` while it is being drawn,
    /// `Err(false)` when the font cannot draw it.
    pub fn picture(ctx: &egui::Context, wanted: &Wanted) -> Result<egui::TextureHandle, bool> {
        let id = egui::Id::unique("font-pictures");
        let cache = ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Arc<Mutex<Pictures>>>(id)
                .clone()
        });
        let mut cache = cache.lock().unwrap();
        let changes = CHANGES.load(Ordering::Relaxed);
        if cache.changes != changes {
            // a font that could not be drawn may be there now
            cache.all.retain(|_, (p, _)| !matches!(p, Picture::None));
            cache.changes = changes;
        }
        if cache.seen.lost() {
            // (those on their way are still to come)
            cache
                .all
                .retain(|_, (p, _)| !matches!(p, Picture::Ready(_)));
        }
        let now = ctx.cumulative_pass_nr();
        for (w, image) in painter().done.lock().unwrap().try_iter() {
            let picture = match image {
                Some(image) => Picture::Ready(ctx.load_texture(
                    format!("font {}", w.family),
                    image,
                    egui::TextureOptions::LINEAR,
                )),
                None => Picture::None,
            };
            cache.all.insert(w, (picture, now));
        }
        if let Some((picture, shown)) = cache.all.get_mut(wanted) {
            *shown = now;
            return match picture {
                Picture::Ready(t) => Ok(t.clone()),
                Picture::Asked => Err(true),
                Picture::None => Err(false),
            };
        }
        if cache.all.len() >= KEPT {
            let mut ages: Vec<u64> = cache.all.values().map(|(_, shown)| *shown).collect();
            ages.sort_unstable();
            let old = ages[ages.len() / 2].min(now.saturating_sub(1));
            cache
                .all
                .retain(|_, (p, shown)| *shown > old || matches!(p, Picture::Asked));
        }
        let wake = Some((ctx.clone(), ctx.viewport_id()));
        if painter().ask.send((wanted.clone(), wake)).is_err() {
            return Err(false);
        }
        cache.all.insert(wanted.clone(), (Picture::Asked, now));
        Err(true)
    }

    fn paint(c: &mut fontique::Collection, wanted: &Wanted) -> Option<egui::ColorImage> {
        let info = c.family_by_name(&wanted.family)?;
        let font = info.default_font()?;
        let blob = font.load(None)?;
        {
            let face = ttf_parser::Face::parse(blob.data(), font.index()).ok()?;
            if !super::has_letters(&face, &wanted.lines) {
                return None;
            }
        }
        let mut db = usvg::fontdb::Database::new();
        let ids = db.load_font_source(usvg::fontdb::Source::Binary(Arc::new(blob)));
        let id = ids
            .into_iter()
            .find(|id| db.face(*id).is_some_and(|f| f.index == font.index()))?;
        let svg = super::svg(db.face(id)?, wanted);
        let options = usvg::Options::default();
        let fonts = usvg::FontdbResolver::new(|| db);
        let resolvers = usvg::Resolvers {
            font: &fonts,
            image_href: crate::md_images::no_files(),
        };
        let tree = usvg::Tree::from_str(&svg, &options, &resolvers).ok()?;
        crate::md_images::rasterize_svg(&tree, wanted.scale as f32 / 100.0).ok()
    }

    #[cfg(test)]
    mod tests {
        use super::super::Line;
        use super::*;

        #[test]
        fn a_list_is_found_by_name_whatever_the_case() {
            let family = |n: &str| Family {
                name: n.into(),
                kind: Some(Kind::Sans),
            };
            let l = List {
                families: ["Arial", "arial black", "Verdana"].map(family).to_vec(),
                sorted_out: true,
            };
            assert_eq!(l.get("ARIAL").unwrap().name, "Arial");
            assert_eq!(l.get("Arial Black").unwrap().name, "arial black");
            assert!(l.get("Tahoma").is_none());
        }

        #[test]
        fn a_font_that_is_not_installed_has_no_picture() {
            let mut c = fontique::Collection::new(fontique::CollectionOptions {
                shared: false,
                system_fonts: false,
            });
            let w = Wanted {
                family: "Nowhere".into(),
                lines: vec![Line {
                    text: "a".into(),
                    size: 12,
                }],
                width: 10,
                height: 10,
                scale: 100,
            };
            assert!(paint(&mut c, &w).is_none());
        }
    }
}

/// A browser tells the web app of no fonts.
#[cfg(target_arch = "wasm32")]
pub fn list(_ctx: Option<&egui::Context>) -> Option<std::sync::Arc<List>> {
    Some(Default::default())
}

#[cfg(target_arch = "wasm32")]
pub fn refresh(_ctx: Option<&egui::Context>) {}

#[cfg(target_arch = "wasm32")]
pub fn picture(_ctx: &egui::Context, _wanted: &Wanted) -> Result<egui::TextureHandle, bool> {
    Err(false)
}

/// The text of a picture as an SVG, in the face `face` alone.
#[cfg(not(target_arch = "wasm32"))]
fn svg(face: &resvg::usvg::fontdb::FaceInfo, wanted: &Wanted) -> String {
    use resvg::usvg::fontdb::Style;
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace(|c: char| c.is_control(), " ")
    };
    let family = face.families.first().map_or("", |(n, _)| n.as_str());
    let (w, h) = (wanted.width, wanted.height);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xml:space=\"preserve\" \
         width=\"{w}\" height=\"{h}\" fill=\"#fff\" font-family=\"'{}'\" \
         font-weight=\"{}\" font-style=\"{}\">",
        escape(&family.replace('\'', "\\'")),
        face.weight.0,
        match face.style {
            Style::Normal => "normal",
            Style::Italic => "italic",
            Style::Oblique => "oblique",
        }
    );
    // the lines share the height by their sizes
    let total: f32 = wanted.lines.iter().map(|l| l.size as f32).sum();
    let mut top = 0.0;
    for l in &wanted.lines {
        let room = h as f32 * l.size as f32 / total.max(1.0);
        // the middle of the small letters in the middle of the room
        let y = top + room / 2.0 + l.size as f32 * 0.34;
        out += &format!(
            "<text x=\"1\" y=\"{y:.2}\" font-size=\"{}\">{}</text>",
            l.size,
            escape(&l.text)
        );
        top += room;
    }
    out + "</svg>"
}

/// Whether `face` can draw the letters of `lines`: most of them, as a
/// sign or two may be missing in any font.
#[cfg(not(target_arch = "wasm32"))]
fn has_letters(face: &ttf_parser::Face, lines: &[Line]) -> bool {
    let (mut there, mut missing) = (0, 0);
    for c in lines.iter().flat_map(|l| l.text.chars()) {
        if c.is_alphanumeric() {
            match face.glyph_index(c) {
                Some(g) if g.0 != 0 => there += 1,
                _ => missing += 1,
            }
        }
    }
    there > missing * 4
}

/// The kind of the font in `data`: by what it says of itself (the PANOSE
/// numbers and the family class of its OS/2 table), else by its name, else
/// by the shape of its letters.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn classify(data: &[u8], index: u32, name: &str) -> Option<Kind> {
    let face = ttf_parser::Face::parse(data, index).ok()?;
    let advance = |c: char| {
        let g = face.glyph_index(c).filter(|g| g.0 != 0)?;
        face.glyph_hor_advance(g)
    };
    let letters = ['i', 'l', 'm', 'W', '.'].map(advance);
    let latin = letters.iter().all(|a| a.is_some());
    let os2 = face
        .raw_face()
        .table(ttf_parser::Tag::from_bytes(b"OS/2"))
        .unwrap_or_default();
    let byte = |i: usize| os2.get(i).copied().unwrap_or(0);
    let (class, family, serif) = (byte(30), byte(32), byte(33));
    let words = name.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|w| words.contains(w));
    if family == 5 || class == 12 || has(&["emoji", "symbol", "dingbat", "icons", "wingdings"]) {
        return Some(Kind::Symbols);
    }
    if latin && letters.iter().all(|a| *a == letters[0]) {
        return Some(Kind::Mono);
    }
    if !latin {
        // a script of its own (Arabic, Thai...) or pictures
        let own = "\u{5D0}\u{627}\u{915}\u{E01}\u{4E00}\u{3042}\u{AC00}\u{10D0}\u{531}\u{1200}";
        if !own.chars().any(|c| face.glyph_index(c).is_some()) {
            return Some(Kind::Symbols);
        }
    }
    match (family, serif) {
        (3, _) => return Some(Kind::Hand),
        (4, _) => return Some(Kind::Display),
        (2, 2..=10) => return Some(Kind::Serif),
        (2, 11..=15) => return Some(Kind::Sans),
        _ => {}
    }
    match class {
        1..=5 | 7 => return Some(Kind::Serif),
        8 => return Some(Kind::Sans),
        9 => return Some(Kind::Display),
        10 => return Some(Kind::Hand),
        _ => {}
    }
    if has(&["script", "handwriting", "hand ", "brush"]) {
        return Some(Kind::Hand);
    }
    if has(&["sans", "gothic", "grotesk", "grotesque"]) {
        return Some(Kind::Sans);
    }
    if has(&["serif", "roman", "mincho", "antiqua", "slab"]) {
        return Some(Kind::Serif);
    }
    // the serifs of a capital I make it much wider than its stem
    let i = face
        .glyph_index('I')
        .and_then(|g| face.glyph_bounding_box(g));
    let wide = i.map_or(0.0, |i| {
        f32::from(i.width()) / f32::from(i.height()).max(1.0)
    });
    Some(if wide > 0.3 { Kind::Serif } else { Kind::Sans })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built_in(name: &str) -> Vec<u8> {
        let defs = egui::FontDefinitions::default();
        (*defs.font_data[name].font).as_ref().to_vec()
    }

    #[test]
    fn the_built_in_fonts_are_what_they_are() {
        assert_eq!(classify(&built_in("Hack"), 0, "Hack"), Some(Kind::Mono));
        assert_eq!(
            classify(&built_in("Ubuntu-Light"), 0, "Ubuntu"),
            Some(Kind::Sans)
        );
        let katex = |file: &str| ratex_katex_fonts::ttf_bytes(file).unwrap().into_owned();
        assert_eq!(
            classify(&katex("KaTeX_Main-Regular.ttf"), 0, "KaTeX_Main"),
            Some(Kind::Serif)
        );
        assert_eq!(classify(b"not a font", 0, "x"), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_name_is_drawn_only_in_a_font_with_its_letters() {
        let hack = built_in("Hack");
        let face = ttf_parser::Face::parse(&hack, 0).unwrap();
        let line = |text: &str| {
            vec![Line {
                text: text.into(),
                size: 14,
            }]
        };
        assert!(has_letters(&face, &line("Hack 3")));
        assert!(!has_letters(&face, &line("源ノ角ゴシック")));
        assert!(!has_letters(&face, &line("")));
    }
}

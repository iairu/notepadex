use super::*;

const HACK: &[u8] = epaint_default_fonts::HACK_REGULAR;
const ALL: [Engine; 3] = [Engine::Gdi, Engine::DirectWrite, Engine::DirectWriteDc];

fn blob(bytes: Vec<u8>) -> Blob {
    Arc::new(bytes)
}

fn request(font: &Blob, glyph: u16, size: f32) -> Request<'_> {
    Request {
        font,
        index: 0,
        axes: &[],
        glyph,
        size,
        shift: 0.0,
        look: Look::Natural,
    }
}

/// The glyphs of Hack: its letters stand in the order of ASCII.
fn glyph_of(c: char) -> u16 {
    (0..200)
        .find(|g| hack_name(*g) == Some(c))
        .expect("a glyph of Hack")
}

/// Through the `cmap` of Hack (format 4).
fn hack_name(glyph: u16) -> Option<char> {
    let at = |i: usize| u16::from_be_bytes([HACK[i], HACK[i + 1]]) as usize;
    let long = |i: usize| (at(i) << 16) | at(i + 2);
    let cmap = (0..at(4))
        .map(|i| 12 + 16 * i)
        .find(|r| &HACK[*r..r + 4] == b"cmap")
        .map(|r| long(r + 8))?;
    let sub = (0..at(cmap + 2))
        .map(|i| cmap + long(cmap + 8 + 8 * i))
        .find(|s| at(*s) == 4)?;
    let segs = at(sub + 6) / 2;
    (' '..='~').find(|c| {
        let c = *c as usize;
        let i = (0..segs).find(|i| at(sub + 14 + 2 * i) >= c).unwrap();
        let start = at(sub + 16 + 2 * segs + 2 * i);
        let delta = at(sub + 16 + 4 * segs + 2 * i);
        let range_at = sub + 16 + 6 * segs + 2 * i;
        if start > c {
            return false;
        }
        let g = match at(range_at) {
            0 => (c + delta) & 0xffff,
            r => (at(range_at + r + 2 * (c - start)) + delta) & 0xffff,
        };
        g == glyph as usize
    })
}

fn show(l: &Letter) -> String {
    l.coverage
        .chunks(l.width.max(1))
        .map(|r| {
            r.iter()
                .map(|v| b" .:+#"[*v as usize / 60] as char)
                .collect::<String>()
                + "\n"
        })
        .collect()
}

#[test]
fn every_engine_draws_the_letters() {
    let font = blob(HACK.to_vec());
    for engine in ALL {
        for size in [9.0, 13.3, 16.0, 32.0] {
            let h = draw(engine, &request(&font, glyph_of('H'), size)).expect("H");
            println!("{engine:?} {size}: {},{}\n{}", h.left, h.top, show(&h));
            // it stands on the baseline and is as high as a capital
            assert!((h.top + h.height as i32).abs() <= 1, "{engine:?} {size}");
            let high = h.height as f32 / size;
            assert!((0.6..0.95).contains(&high), "{engine:?} {size}: {high}");
            assert_eq!(h.coverage.len(), h.width * h.height);
            assert!(h.coverage.iter().any(|v| *v > 200), "{engine:?} {size}");
            // both stems, with nothing between them above the bar
            let row = &h.coverage[h.width * (h.height / 4)..][..h.width];
            assert!(row[h.width / 2] < 40, "{engine:?} {size}: {row:?}");
            let g = draw(engine, &request(&font, glyph_of('g'), size)).expect("g");
            assert!(g.top + g.height as i32 >= 1, "g goes below the line");
        }
        let space = draw(engine, &request(&font, glyph_of(' '), 16.0)).expect("a space");
        assert_eq!(space.width * space.height, 0);
    }
    forget();
}

#[test]
fn fitted_letters_are_the_same_everywhere() {
    let font = blob(HACK.to_vec());
    for engine in ALL {
        for look in [Look::Fitted, Look::Mono] {
            for size in [12.0, 13.33, 16.0, 19.0] {
                let mut r = request(&font, glyph_of('H'), size);
                r.look = look;
                let h = draw(engine, &r).expect("H");
                println!("{engine:?} {look:?} {size}\n{}", show(&h));
                // left stem, nothing, right stem. In shades of grey that is
                // up to the instructions of the font.
                let row = &h.coverage[h.width * (h.height / 4)..][..h.width];
                assert!(row.iter().any(|v| *v > 245), "{engine:?} {size}: {row:?}");
                if look == Look::Mono {
                    assert!(row.iter().all(|v| matches!(v, 0 | 255)), "{row:?}");
                }
                // the same wherever it stands
                r.shift = 0.25;
                assert_eq!(draw(engine, &r), Some(h), "{engine:?} {look:?}");
            }
        }
    }
    forget();
}

#[test]
fn without_anti_aliasing_there_is_no_grey() {
    let font = blob(HACK.to_vec());
    for engine in ALL {
        let mut grey = 0;
        for c in "Hagl".chars() {
            for size in [9.0, 13.33, 24.0] {
                let mut r = request(&font, glyph_of(c), size);
                r.look = Look::Mono;
                let l = draw(engine, &r).expect("a letter");
                assert!(l.coverage.iter().all(|v| matches!(v, 0 | 255)), "{c}");
                assert!(l.coverage.contains(&255), "{engine:?} {c} {size}");
                r.look = Look::Fitted;
                let l = draw(engine, &r).expect("a letter");
                grey += l.coverage.iter().filter(|v| (1..255).contains(*v)).count();
            }
        }
        assert!(grey > 0, "{engine:?}: Fitted is with anti-aliasing");
    }
    forget();
}

#[test]
fn fonts_can_be_let_go_of_and_taken_again() {
    let font = blob(HACK.to_vec());
    let a = glyph_of('a');
    for engine in ALL {
        let first = draw(engine, &request(&font, a, 16.0));
        assert!(first.is_some());
        forget();
        let copy = blob(HACK.to_vec());
        assert_eq!(draw(engine, &request(&copy, a, 16.0)), first);
    }
}

#[test]
fn what_is_no_font_is_refused() {
    let broken = [
        blob(Vec::new()),
        blob(b"not a font".to_vec()),
        blob(HACK[..HACK.len() / 3].to_vec()),
        blob(b"ttcf\0\x01\0\0\xff\xff\xff\xff".to_vec()),
    ];
    for engine in ALL {
        for font in &broken {
            assert_eq!(draw(engine, &request(font, 40, 16.0)), None);
        }
        let font = blob(HACK.to_vec());
        for size in [0.0, -3.0, f32::NAN, f32::INFINITY, 1e9] {
            assert_eq!(draw(engine, &request(&font, 40, size)), None, "{size}");
        }
        assert_eq!(draw(engine, &request(&font, u16::MAX, 16.0)), None);
        // a face the file does not have
        let mut other = request(&font, 40, 16.0);
        other.index = 7;
        if engine != Engine::Gdi {
            assert_eq!(draw(engine, &other), None);
        }
    }
}

#[test]
fn directwrite_draws_between_the_pixels() {
    let font = blob(HACK.to_vec());
    let mut r = request(&font, glyph_of('l'), 16.0);
    let at_0 = draw(Engine::DirectWrite, &r).unwrap();
    r.shift = 0.5;
    let between = draw(Engine::DirectWrite, &r).unwrap();
    // Wine's DirectWrite knows whole pixels only
    if !wine() {
        assert_ne!(between, at_0);
    }
}

#[test]
fn a_letter_takes_no_time() {
    let font = blob(HACK.to_vec());
    for engine in ALL {
        draw(engine, &request(&font, 40, 16.0));
        let start = std::time::Instant::now();
        for i in 0..1000u16 {
            draw(
                engine,
                &request(&font, 30 + i % 90, 12.0 + f32::from(i / 90)),
            );
        }
        println!("{engine:?}: {:?} a letter", start.elapsed() / 1000);
    }
}

fn wine() -> bool {
    std::env::var_os("WINEPREFIX").is_some()
}
